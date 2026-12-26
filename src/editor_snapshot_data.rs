//! Platform-independent UTF-16 to viewport grapheme index.
use std::{cell::RefCell,rc::Rc};
use unicode_segmentation::{GraphemeCursor,UnicodeSegmentation};
use crate::emoji_art_data as emoji_art;
type Sprite=(usize,usize,emoji_art::Asset);
type CachedSprites=((usize,usize),Rc<Vec<Sprite>>);
const CHECKPOINT:usize=128;
#[derive(Clone,Copy,Debug)]pub(crate) enum EditKind{Replace,BackwardDelete,ForwardDelete}
pub struct Snapshot{
    pub text:String,pub units:usize,pub link:bool,pub bidi:bool,pub blank:bool,
    // (UTF-16 units, UTF-8 bytes), always on scalar boundaries.
    checkpoints:Vec<(usize,usize)>,ascii:bool,sprites:RefCell<Option<CachedSprites>>
}
impl Snapshot{
    pub(crate) fn new(text:String)->Self{
        let ascii=text.is_ascii();let mut checkpoints=vec![(0,0)];let(mut units,mut bidi)=(0usize,false);
        if ascii{units=text.len();}else{
            for (byte,c) in text.char_indices(){
                if units-checkpoints.last().unwrap().0>=CHECKPOINT{checkpoints.push((units,byte));}
                units+=c.len_utf16();bidi|=matches!(c as u32,0x0590..=0x08ff|0x200e..=0x200f|0x202a..=0x202e|0x2066..=0x2069|0xfb1d..=0xfdff|0xfe70..=0xfeff);
            }
        }
        let link=text.contains("://")||text.contains("www.")||text.contains("t.me/");
        let blank = text.trim_start().is_empty();
        Self{text,units,link,bidi,blank,checkpoints,ascii,sprites:Default::default()}
    }
    fn byte_floor(&self,unit:usize)->(usize,usize){
        let unit=unit.min(self.units);
        if self.ascii{return(unit,unit)}
        if unit==self.units{return(self.text.len(),unit)}
        let i=self.checkpoints.partition_point(|(u,_)|*u<=unit).saturating_sub(1);
        let(mut at,base)=self.checkpoints[i];
        for(byte,c)in self.text[base..].char_indices(){
            let next=at+c.len_utf16();if next>unit{return(base+byte,at)}at=next;
        }
        (self.text.len(),self.units)
    }
    fn byte_exact(&self,unit:usize)->Option<usize>{let (byte,u)=self.byte_floor(unit);(u==unit).then_some(byte)}
    /// Resolve the true edit position when identical surrounding text would
    /// make a maximal prefix/suffix diff ambiguous. A stale selection or an
    /// unsupported native modification is never trusted: compare the full,
    /// unchanged prefix/suffix bytes on both exact UTF-16 scalar boundaries.
    pub(crate) fn verified_span(&self,next:&Snapshot,a:usize,b:usize,kind:EditKind)->Option<crate::rich_semantics::Splice>{
        let(mut left,mut right)=(a.min(b),a.max(b));if right>self.units{return None}
        if left==right{
            match kind{
                EditKind::Replace=>{},
                EditKind::BackwardDelete=>{let removed=self.units.checked_sub(next.units)?;if removed==0{return None}left=left.checked_sub(removed)?;}
                EditKind::ForwardDelete=>{let removed=self.units.checked_sub(next.units)?;if removed==0{return None}right=right.checked_add(removed)?;}
            }
        }
        let removed=right.checked_sub(left)?;let inserted=next.units.checked_add(removed)?.checked_sub(self.units)?;let end=left.checked_add(inserted)?;
        let old_left=self.byte_exact(left)?;let old_right=self.byte_exact(right)?;let new_left=next.byte_exact(left)?;let new_right=next.byte_exact(end)?;
        if self.text[..old_left]!=next.text[..new_left]||self.text[old_right..]!=next.text[new_right..]{return None}
        Some(crate::rich_semantics::Splice{left:left.try_into().ok()?,right:right.try_into().ok()?,end:end.try_into().ok()?,total:next.units.try_into().ok()?})
    }
    fn unit_at(&self,byte:usize)->usize{
        if self.ascii{return byte}
        let i=self.checkpoints.partition_point(|(_,b)|*b<=byte).saturating_sub(1);
        let(units,base)=self.checkpoints[i];units+self.text[base..byte].encode_utf16().count()
    }
    fn boundary(&self,byte:usize,up:bool)->Option<usize>{
        let mut cursor=GraphemeCursor::new(byte,self.text.len(),true);
        if cursor.is_boundary(&self.text,0).ok()?{return Some(byte)}
        if up{cursor.next_boundary(&self.text,0).ok().flatten()}else{cursor.prev_boundary(&self.text,0).ok().flatten()}
    }
    fn collect(&self,start:usize,end:usize)->Vec<Sprite>{
        if self.ascii||self.text.is_empty()||start>=end{return vec![]}
        let (left,_)=self.byte_floor(start);let (mut right,u)=self.byte_floor(end);
        if u<end{right+=self.text[right..].chars().next().map_or(0,char::len_utf8);}
        // Native line boundaries can fall inside a scalar or extended
        // grapheme (surrogates, ZWJ, flags, combining marks). Expand to the
        // exact segmentation boundaries against the full authoritative text.
        let Some(left)=self.boundary(left,false)else{return vec![]};
        let Some(right)=self.boundary(right,true)else{return vec![]};
        let mut i=self.unit_at(left);
        self.text[left..right].graphemes(true).filter_map(|g|{let start=i;i+=g.encode_utf16().count();emoji_art::lookup(g).map(|asset|(start,i,asset))}).collect()
    }
    pub fn sprites_in(&self,start:usize,end:usize)->Rc<Vec<Sprite>>{
        let key=(start.min(self.units),end.min(self.units));if let Some((cached,rows))=self.sprites.borrow().as_ref(){if *cached==key{return rows.clone()}}
        let rows=Rc::new(self.collect(key.0,key.1));self.sprites.replace(Some((key,rows.clone())));rows
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::{hint::black_box,time::{Instant,Duration}};
    fn reference(text:&str,start:usize,end:usize)->Vec<Sprite>{
        let mut i=0;text.graphemes(true).filter_map(|g|{let a=i;i+=g.encode_utf16().count();if i>start&&a<end{emoji_art::lookup(g).map(|asset|(a,i,asset))}else{None}}).collect()
    }
    fn pct(mut v:Vec<Duration>,p:usize)->u128{v.sort();v[(v.len()*p/100).min(v.len()-1)].as_nanos()}
    #[test]fn viewport_offsets_match_full_graphemes_even_inside_zwj_flags_and_surrogates(){
        let text="a😀b🧑‍💻👍🏽🇷🇺á\n🏳️‍🌈1️⃣2️⃣😀".repeat(12);
        let snap=Snapshot::new(text.clone());
        assert_eq!(snap.units,text.encode_utf16().count());
        for start in 0..snap.units{let end=(start+19).min(snap.units);assert_eq!(&*snap.sprites_in(start,end),&reference(&text,start,end),"range {start}..{end}");}
        let a=snap.sprites_in(5,70);let b=snap.sprites_in(5,70);assert!(Rc::ptr_eq(&a,&b));
        assert!(Snapshot::new("ascii #12".into()).sprites_in(0,8).is_empty());
    }
    #[test]fn benchmark_visible_graphemes_p95_p99(){
        for target in [3072usize,10240]{
            let row="Жирный 😀 сайт https://t.me/demo · скрыто 👩‍💻\n";
            let text=row.repeat(target.div_ceil(row.encode_utf16().count()));let units=text.encode_utf16().count();let(start,end)=(units/2,units/2+96);
            let mut full_times=vec![];let mut local_times=vec![];
            let expected=reference(&text,start,end);assert!(!expected.is_empty());
            for _ in 0..250{
                let t=Instant::now();let full=black_box(reference(&text,start,end));full_times.push(t.elapsed());
                let snap=Snapshot::new(text.clone());let t=Instant::now();let local=black_box(snap.sprites_in(start,end));local_times.push(t.elapsed());assert_eq!(&*local,&full);
            }
            eprintln!("viewport {} / {} UTF-16: full grapheme index p95/p99 {} / {} ns; sparse-visible {} / {} ns",end-start,units,pct(full_times.clone(),95),pct(full_times,99),pct(local_times.clone(),95),pct(local_times,99));
        }
    }
}

#[test]fn verified_native_edit_range_preserves_repeated_text_styles(){
    use crate::rich_semantics::{adjust,adjust_in_place_verified};
    use serde_json::json;
    let old=Snapshot::new("aaaa".into());let next=Snapshot::new("aaaaa".into());
    let mut fmt=json!({"text":"aaaa","entities":[{"offset":0,"length":1,"type":{"@type":"textEntityTypeBold"}}]});
    let canonical=adjust(&fmt,&next.text);
    let span=old.verified_span(&next,0,0,EditKind::Replace);assert!(span.is_some());
    adjust_in_place_verified(&mut fmt,&next.text,span);assert_eq!(fmt["entities"][0]["offset"],1);assert_eq!(canonical["entities"][0]["offset"],0);
    let a=Snapshot::new("aaa".into());let span=old.verified_span(&a,2,2,EditKind::BackwardDelete).unwrap();assert_eq!((span.left,span.right,span.end),(1,2,1));
    let span=old.verified_span(&a,1,1,EditKind::ForwardDelete).unwrap();assert_eq!((span.left,span.right,span.end),(1,2,1));
    let uneven=Snapshot::new("abca".into());assert!(old.verified_span(&uneven,0,1,EditKind::Replace).is_none());
    let surrogate=Snapshot::new("x😀z".into());let changed=Snapshot::new("x😀az".into());
    assert!(surrogate.verified_span(&changed,2,2,EditKind::Replace).is_none());assert!(surrogate.verified_span(&changed,3,3,EditKind::Replace).is_some());
}
