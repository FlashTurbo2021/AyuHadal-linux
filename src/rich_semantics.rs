//! Pure UTF-16 entity handling, also tested outside Windows.
use serde_json::{json,Value};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
#[derive(Clone, Debug)]
pub struct Entity {
    pub range: Range<usize>,
    pub kind: String,
    pub url: Option<String>,
    pub custom: Option<i64>,
    pub user:Option<i64>,
    pub date: Option<crate::date_data::DateEntity>,
    // Native article-only geometry; never emitted to Telegram.
    pub article_icon:Option<(i64,i32,i32)>,
}
fn number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}
pub fn entities(fmt: &Value, len: usize) -> Vec<Entity> {
    fmt["entities"].as_array().into_iter().flatten().filter_map(|v| {
        let start=number(&v["offset"])?;
        let end=start.checked_add(number(&v["length"])?)?;
        let kind=v["type"]["@type"].as_str()?.to_owned();
        if start<0 || end<=start || start as usize>=len { return None }
        Some(Entity {
            range:start as usize..(end as usize).min(len),
            kind,
            url:v["type"]["url"].as_str().map(str::to_owned),
            custom:number(&v["type"]["custom_emoji_id"]),
            user:number(&v["type"]["user_id"]),
            date:crate::date_data::DateEntity::parse(&v["type"]),
            article_icon:if v["type"]["@type"]=="hadalArticleInlineIcon"{number(&v["type"]["id"]).filter(|id|*id>0).map(|id|(id,number(&v["type"]["width"]).unwrap_or(16).clamp(4,64) as i32,number(&v["type"]["height"]).unwrap_or(16).clamp(4,64)as i32))}else{None},
        })
    }).collect()
}
pub fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}
pub fn fingerprint(fmt:&Value)->u64 {
    use std::hash::{Hash,Hasher};
    let mut h=std::collections::hash_map::DefaultHasher::new();
    fmt["text"].hash(&mut h);fmt["entities"].hash(&mut h);h.finish()
}
pub fn has_spoiler(fmt:&Value)->bool {
    fmt["entities"].as_array().is_some_and(|v|v.iter().any(|e|e["type"]["@type"]=="textEntityTypeSpoiler"))
}
pub fn spoiler_ranges(text: &str, fmt: &Value) -> Vec<Range<usize>> {
    if !has_spoiler(fmt) { return Vec::new() }
    let len = text.encode_utf16().count();
    // Never apply offsets from a different/trimmed label to raw text. In that
    // case hide all, rather than accidentally showing a private segment.
    if fmt["text"].as_str().is_some_and(|s|s != text) {
        return vec![0..len]
    }
    let raw: Vec<_> = entities(fmt,len).into_iter().filter(|e|e.kind=="textEntityTypeSpoiler").map(|e|e.range).collect();
    let total=fmt["entities"].as_array().into_iter().flatten().filter(|v|v["type"]["@type"]=="textEntityTypeSpoiler").count();
    if raw.len()!=total {return vec![0..len]}
    let mut at=0;
    let mut out:Vec<Range<usize>>=Vec::new();
    for cluster in text.graphemes(true) {
        let end=at+cluster.encode_utf16().count();
        let range=at..end;
        if raw.iter().any(|r|overlaps(r,&range)) {
            if let Some(last)=out.last_mut().filter(|r|r.end==at) {last.end=end;} else {out.push(range);}
        }
        at=end;
    }
    out
}
pub fn masked(text:&str,fmt:&Value)->String {
    String::from_utf16_lossy(&masked_words(text,&spoiler_ranges(text,fmt)))
}
pub fn masked_words(text:&str, ranges:&[Range<usize>])->Vec<u16>{
    text.encode_utf16().enumerate().map(|(i,c)| {
        if ranges.iter().any(|r|r.contains(&i)) && !matches!(c,10|13) { 0x2022 } else { c }
    }).collect()
}

/// (start UTF-16, end UTF-16, expandable quote rather than spoiler).
pub type Disclosure = (usize,usize,bool);
pub struct DisplayText {
    pub words:Vec<u16>,
    pub entities:Vec<Entity>,
    pub concealed:Vec<(Range<usize>,Disclosure)>,
}
#[cfg(test)]
pub fn display(text:&str,fmt:&Value,revealed:&std::collections::BTreeSet<Disclosure>,blocked:bool)->DisplayText{
    display_with_dates(text,fmt,revealed,blocked,|_|None)
}
pub fn display_with_dates(text:&str,fmt:&Value,revealed:&std::collections::BTreeSet<Disclosure>,blocked:bool,date_label:impl Fn(crate::date_data::DateEntity)->Option<String>)->DisplayText{
    let len=text.encode_utf16().count();
    let mut stop=0;let mut limit=0;
    for (byte,cluster) in text.grapheme_indices(true) {
        let n=cluster.encode_utf16().count();
        if limit+n>8300{break}
        limit+=n;stop=byte+cluster.len();
    }
    let raw_entities=if fmt["text"].as_str().is_none_or(|s|s==text){entities(fmt,len)}else{Vec::new()};
    let raw_spoilers:Vec<_>=spoiler_ranges(text,fmt).into_iter().filter(|r|r.start<limit)
        .filter(|r| blocked||!revealed.contains(&(r.start,r.end,false))).collect();
    let masked=masked_words(&text[..stop],&raw_spoilers);
    let mut collapsed:Vec<_>=raw_entities.iter().filter(|e|e.kind=="textEntityTypeExpandableBlockQuote")
        .map(|e|e.range.clone()).filter(|r|r.start<limit&&r.end<=limit&&(blocked||!revealed.contains(&(r.start,r.end,true)))).collect();
    // Reject malformed quote offsets; otherwise the splice would split a pair.
    let boundary=|i:usize| i==limit||i==0||!(0xdc00..=0xdfff).contains(&masked[i]);
    collapsed.retain(|r|boundary(r.start)&&boundary(r.end));
    collapsed.sort_by_key(|r|r.start);
    let mut disjoint=Vec::<Range<usize>>::new();
    for r in collapsed {
        if let Some(last)=disjoint.last_mut().filter(|last|last.end>=r.start){last.end=last.end.max(r.end);}
        else{disjoint.push(r);}
    }
    #[derive(Clone)]
    enum Replacement { Quote, Date(Entity,String) }
    // Date strings are generated only for visible/non-spoiler date entities.
    // Replace entire scalar-aligned spans, never the serialized original text.
    let mut replacements:Vec<(Range<usize>,Replacement)>=disjoint.into_iter().map(|r|(r,Replacement::Quote)).collect();
    for e in &raw_entities {
        let Some(date)=e.date else{continue};
        if e.range.end>limit || !boundary(e.range.start) || !boundary(e.range.end) ||
            raw_spoilers.iter().any(|r|overlaps(r,&e.range)) ||
            replacements.iter().any(|(r,_)|overlaps(r,&e.range)) {continue}
        if let Some(label)=date_label(date).filter(|s|!s.is_empty()&&s.encode_utf16().count()<=96){
            replacements.push((e.range.clone(),Replacement::Date(e.clone(),label)));
        }
    }
    replacements.sort_by_key(|(r,_)|r.start);
    let mut words=Vec::new();let mut concealed=Vec::new();
    // Map each unchanged raw interval to its display offset. A collapsed
    // quote skips its interior entities; spoilers overlapping it retain hits
    // only on any visible pieces.
    let mut segments=Vec::<(Range<usize>,usize)>::new();
    let mut replaced_dates=Vec::<(Range<usize>,Entity)>::new();
    let mut at=0;
    for (r,kind) in &replacements {
        segments.push((at..r.start,words.len()));
        words.extend_from_slice(&masked[at..r.start]);
        let start=words.len();
        match kind {
            Replacement::Quote=>{
                words.extend("▸ Цитата (раскрыть)".encode_utf16());
                concealed.push((start..words.len(),(r.start,r.end,true)));
            },
            Replacement::Date(entity,label)=>{
                words.extend(label.encode_utf16());
                let mut e=entity.clone();e.range=start..words.len();
                replaced_dates.push((r.clone(),e));
            }
        }
        at=r.end;
    }
    segments.push((at..limit,words.len()));
    words.extend_from_slice(&masked[at..limit]);
    let map=|r:&Range<usize>|->Vec<Range<usize>>{
        segments.iter().filter_map(|(s,display)|{
            let a=r.start.max(s.start);let b=r.end.min(s.end);
            (a<b).then(||display+(a-s.start)..display+(b-s.start))
        }).collect()
    };
    for r in raw_spoilers {
        let key=(r.start,r.end,false);
        for span in map(&r){concealed.push((span,key));}
    }
    let mut mapped=replaced_dates.iter().map(|(_,e)|e.clone()).collect::<Vec<_>>();
    for e in raw_entities {
        if e.date.is_some() && replaced_dates.iter().any(|(r,_)|r==&e.range){continue}
        let mut ranges=map(&e.range);
        // Keep semantic styles across a collapsed quote, but never turn
        // a clipped link/custom emoji into an accidental actionable object.
        let actionable=matches!(e.kind.as_str(),"textEntityTypeTextUrl"|"textEntityTypeUrl"|"textEntityTypeMention"|"textEntityTypeMentionName"|"textEntityTypeCustomEmoji"|"textEntityTypeDateTime"|"hadalArticleInlineIcon");
        if !actionable {
            for (raw,replaced) in &replaced_dates{
                if e.range.start<=raw.start && e.range.end>=raw.end {ranges.push(replaced.range.clone());}
            }
        }
        if actionable && (ranges.len()!=1||ranges[0].len()!=e.range.len()){continue}
        for range in ranges {
            let mut item=e.clone();item.range=range;mapped.push(item);
        }
    }
    DisplayText{words,entities:mapped,concealed}
}
fn number_default(v:&Value)->i64 {number(v).unwrap_or_default()}
// Telegram counts UTF-16 units. Find the changed byte span first, then
// round outwards to whole Unicode scalars. UTF-16 scans cover each unchanged
// range once; the inserted range is read once rather than re-encoding both
// complete strings. No selection, IME or undo assumption is needed.
fn units(s:&str)->i64{if s.is_ascii(){s.len()as i64}else{s.encode_utf16().count()as i64}}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub(crate) struct Splice{pub(crate) left:i64,pub(crate) right:i64,pub(crate) end:i64,pub(crate) total:i64}
fn splice(old:&str,text:&str)->Splice{
    let mut prefix=old.as_bytes().iter().zip(text.as_bytes()).take_while(|(a,b)|a==b).count();
    while !old.is_char_boundary(prefix)||!text.is_char_boundary(prefix){prefix-=1;}
    let mut suffix=old.as_bytes()[prefix..].iter().rev().zip(text.as_bytes()[prefix..].iter().rev()).take_while(|(a,b)|a==b).count();
    while !old.is_char_boundary(old.len()-suffix)||!text.is_char_boundary(text.len()-suffix){suffix-=1;}
    let old_end=old.len()-suffix;let new_end=text.len()-suffix;
    let left=units(&old[..prefix]);let right=left+units(&old[prefix..old_end]);let end=left+units(&text[prefix..new_end]);
    Splice{left,right,end,total:end+units(&text[new_end..])}
}
// The editor owns its formattedText. Keep untouched entities and metadata in
// place; only offsets/lengths actually affected by the scalar splice change.
// Other callers can still use the copying API with one clone, not two.
pub(crate) fn adjust_in_place(source:&mut Value,text:&str){adjust_in_place_verified(source,text,None)}
/// The optional span comes only from comparison of both complete native
/// prefix/suffix regions and exact UTF-16 boundaries (editor snapshot).
pub(crate) fn adjust_in_place_verified(source:&mut Value,text:&str,verified:Option<Splice>){
    if !source.is_object(){*source=json!({});}
    let old=source["text"].as_str().unwrap_or_default();
    let Splice{left,right,end,total}=verified.unwrap_or_else(||splice(old,text));
    if let Some(entities)=source["entities"].as_array_mut(){
        entities.retain_mut(|entity|{
            let start=number_default(&entity["offset"]);let stop=start.saturating_add(number_default(&entity["length"]));
            let (a,b)=if stop<=left{(start,stop)}else if start>=right{(start.saturating_add(end-right),stop.saturating_add(end-right))}else{
                if matches!(entity["type"]["@type"].as_str(),Some("textEntityTypeCustomEmoji"|"textEntityTypeMentionName")){return false;}
                (start.min(left),end.saturating_add(stop.saturating_sub(right).max(0)))
            };
            if b<=a||a<0||b>total{return false}
            // Most entities preceding an edit are already exact integer TDLib
            // values. No replacement/allocation occurs for them.
            if entity["offset"].as_i64()!=Some(a){entity["offset"]=json!(a);}
            if entity["length"].as_i64()!=Some(b-a){entity["length"]=json!(b-a);}
            true
        });
    }else{source["entities"]=json!([]);}
    if source["text"].as_str()!=Some(text){source["text"]=json!(text);}
}
pub fn adjust(source:&Value,text:&str)->Value{
    let mut out=if source.is_object(){source.clone()}else{json!({})};
    adjust_in_place(&mut out,text);out
}
#[cfg(test)]
// Telegram counts UTF-16 units. Compute both splice boundaries on whole scalars.
fn adjust_reference(source: &Value, text: &str) -> Value {
    let old = source["text"].as_str().unwrap_or_default();
    let mut out = if source.is_object() {
        source.clone()
    } else {
        json!({})
    };
    let prefix = old
        .chars()
        .zip(text.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let left = old[..prefix].encode_utf16().count() as i64;
    let suffix = old[prefix..]
        .chars()
        .rev()
        .zip(text[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf16())
        .sum::<usize>() as i64;
    let right = old.encode_utf16().count() as i64 - suffix;
    let end = text.encode_utf16().count() as i64 - suffix;
    let mut entities = Vec::new();
    for entity in source["entities"].as_array().into_iter().flatten() {
        let start = number_default(&entity["offset"]);
        let stop = start + number_default(&entity["length"]);
        let (a, b) = if stop <= left {
            (start, stop)
        } else if start >= right {
            (start + end - right, stop + end - right)
        } else {
            if matches!(
                entity["type"]["@type"].as_str(),
                Some("textEntityTypeCustomEmoji" | "textEntityTypeMentionName")
            ) {
                continue;
            }
            (start.min(left), end + (stop - right).max(0))
        };
        if b > a && a >= 0 && b <= end + suffix {
            let mut item = entity.clone();
            item["offset"] = json!(a);
            item["length"] = json!(b - a);
            entities.push(item);
        }
    }
    out["text"] = json!(text);
    out["entities"] = json!(entities);
    out
}
// Apply toggles to whole ranges, merging equal adjacent/overlapping entities
// and splitting the old entity when the selection is already formatted.
/// Date is a pre entity in pinned TDLib, which cannot overlap normal
/// formatting, links or spoilers. A containing blockquote is the exception.
#[derive(Default,Debug,PartialEq,Eq)]
pub struct DateConflicts{pub spoiler:bool,pub quote_boundary:bool,pub other:bool}
pub fn date_conflicts(fmt:&Value,start:usize,end:usize)->DateConflicts{
    let mut found=DateConflicts::default();
    for e in fmt["entities"].as_array().into_iter().flatten(){
        let a=number_default(&e["offset"]).max(0)as usize;
        let b=a.saturating_add(number_default(&e["length"]).max(0)as usize);
        if a>=end||b<=start{continue}
        match e["type"]["@type"].as_str(){
            Some("textEntityTypeDateTime")=>{},
            Some("textEntityTypeSpoiler")=>found.spoiler=true,
            Some("textEntityTypeBlockQuote"|"textEntityTypeExpandableBlockQuote")=>{
                if a>start||b<end{found.quote_boundary=true;}
            },
            _=>found.other=true,
        }
    }
    found
}
pub fn overlaps_date(fmt:&Value,start:usize,end:usize,containing_quote:bool)->bool{
    fmt["entities"].as_array().into_iter().flatten().any(|e|{
        if e["type"]["@type"]!="textEntityTypeDateTime"{return false}
        let a=number_default(&e["offset"]).max(0)as usize;
        let b=a.saturating_add(number_default(&e["length"]).max(0)as usize);
        a<end&&b>start&&!(containing_quote&&start<=a&&end>=b)
    })
}
/// A date selection has exactly one date entity. Editing through the date
/// chooser replaces previous date metadata instead of overlapping entities.
/// Caller has already confirmed replacement of incompatible formats.
pub fn replace_date(fmt:&mut Value,start:usize,end:usize,date:Option<crate::date_data::DateEntity>){
    let conflicts=date_conflicts(fmt,start,end);
    // Never strip a spoiler as a side effect of assigning a date.
    if date.is_some()&&(conflicts.spoiler||conflicts.quote_boundary){return}
    let list=fmt["entities"].as_array_mut().expect("formattedText");
    let mut next=Vec::new();
    for e in list.drain(..){
        let a=number_default(&e["offset"]).max(0)as usize;
        let b=a.saturating_add(number_default(&e["length"]).max(0)as usize);
        let kind=e["type"]["@type"].as_str().unwrap_or("");
        if a>=end||b<=start{next.push(e);continue}
        if kind=="textEntityTypeDateTime"{continue}
        if date.is_none()||matches!(kind,"textEntityTypeBlockQuote"|"textEntityTypeExpandableBlockQuote"){
            next.push(e);continue
        }
        // Keep any unaffected portion of splittable styles. Other entities
        // (URL, custom emoji, code etc.) can't safely be split.
        if matches!(kind,"textEntityTypeBold"|"textEntityTypeItalic"|"textEntityTypeUnderline"|"textEntityTypeStrikethrough"){
            for (p,q) in [(a,b.min(start)),(a.max(end),b)]{
                if p<q{let mut part=e.clone();part["offset"]=json!(p);part["length"]=json!(q-p);next.push(part);}
            }
        }
    }
    if let Some(date)=date{
        next.push(json!({"@type":"textEntity","offset":start,"length":end-start,"type":date.json()}));
    }
    next.sort_by_key(|v|(number_default(&v["offset"]),-number_default(&v["length"])));
    *list=next;
}
pub fn toggle_entity(fmt:&mut Value,start:usize,end:usize,ty:Value) {
    let list=fmt["entities"].as_array_mut().expect("formattedText");
    let mut covered=vec![false;end-start];
    for e in list.iter().filter(|e|e["type"]==ty) {
        let a=number_default(&e["offset"]).max(0)as usize;
        let b=a.saturating_add(number_default(&e["length"]).max(0)as usize);
        for at in a.max(start)..b.min(end){covered[at-start]=true;}
    }
    let remove=covered.iter().all(|v|*v);
    let mut next=Vec::new();let (mut left,mut right)=(start,end);
    for e in list.drain(..) {
        let a=number_default(&e["offset"]).max(0)as usize;let b=a.saturating_add(number_default(&e["length"]).max(0)as usize);
        if e["type"]!=ty {next.push(e);continue}
        if remove {
            if a>=end||b<=start{next.push(e);continue}
            for (p,q) in [(a,b.min(start)),(a.max(end),b)]{
                if p<q{let mut part=e.clone();part["offset"]=json!(p);part["length"]=json!(q-p);next.push(part);}
            }
        }else if a<=right&&b>=left {left=left.min(a);right=right.max(b);}
        else{next.push(e);}
    }
    if !remove{next.push(json!({"@type":"textEntity","offset":left,"length":right-left,"type":ty}));}
    next.sort_by_key(|v|(number_default(&v["offset"]),-number_default(&v["length"])));
    *list=next;
}
#[cfg(test)]
mod tests{
    use super::*;
    use serde_json::json;
    #[test]fn mask_utf16_and_graphemes(){
        let text="a👩🏿‍💻 secret b";
        let fmt=json!({"text":text,"entities":[{"offset":2,"length":1,"type":{"@type":"textEntityTypeSpoiler"}},{"offset":9,"length":6,"type":{"@type":"textEntityTypeSpoiler"}}]});
        let m=masked(text,&fmt);
        assert!(m.starts_with("a•••••••"));
        assert!(!m.contains("secret"));
        assert_eq!(text.encode_utf16().count(),m.encode_utf16().count());
    }
    #[test]fn malformed_mismatch_never_leaks(){
        let fmt=json!({"text":"foo","entities":[{"offset":0,"length":3,"type":{"@type":"textEntityTypeSpoiler"}}]});
        assert_eq!(masked("label foo",&fmt),"•••••••••");
    }
    #[test]
    fn unicode_edit_keeps_entities_and_line_breaks() {
        let fmt = json!({"text":"🌊 мир\nсайт","entities":[{"offset":3,"length":3,"type":{"@type":"textEntityTypeBold"}},{"offset":7,"length":4,"type":{"@type":"textEntityTypeTextUrl","url":"https://example.org/"}}]});
        let out = adjust(&fmt, "🌊 привет\nсайт");
        assert_eq!(out["entities"][0]["offset"], 3);
        assert_eq!(out["entities"][0]["length"], 6);
        assert_eq!(out["entities"][1]["offset"], 10);
        assert_eq!(out["entities"][1]["type"], fmt["entities"][1]["type"]);
        assert_eq!(out["text"], "🌊 привет\nсайт");
    }

    #[test] fn toggle_splits_middle_and_merges_again() {
        let ty=json!({"@type":"textEntityTypeBold"});
        let mut fmt=json!({"text":"abcd","entities":[{"offset":0,"length":4,"type":ty}]});
        toggle_entity(&mut fmt,1,3,ty.clone());
        assert_eq!(fmt["entities"][0]["offset"],0);
        assert_eq!(fmt["entities"][0]["length"],1);
        assert_eq!(fmt["entities"][1]["offset"],3);
        toggle_entity(&mut fmt,1,3,ty);
        assert_eq!(fmt["entities"].as_array().unwrap().len(),1);
        assert_eq!(fmt["entities"][0]["length"],4);
    }
    #[test]fn separate_spoilers_and_collapsed_quotes(){
        let text="a secret b hide c quoted d";
        let fmt=json!({"text":text,"entities":[
            {"offset":2,"length":6,"type":{"@type":"textEntityTypeSpoiler"}},
            {"offset":11,"length":4,"type":{"@type":"textEntityTypeSpoiler"}},
            {"offset":18,"length":6,"type":{"@type":"textEntityTypeExpandableBlockQuote"}}]});
        let mut reveal=std::collections::BTreeSet::new();
        let d=display(text,&fmt,&reveal,false);
        assert_eq!(d.concealed.len(),3);
        assert!(!String::from_utf16_lossy(&d.words).contains("secret"));
        assert!(!String::from_utf16_lossy(&d.words).contains("quoted"));
        reveal.insert((2,8,false));
        let d=display(text,&fmt,&reveal,false);
        let s=String::from_utf16_lossy(&d.words);
        assert!(s.contains("secret"));assert!(!s.contains("hide"));
        reveal.insert((18,24,true));
        let d=display(text,&fmt,&reveal,false);
        assert!(String::from_utf16_lossy(&d.words).contains("quoted"));
        let d=display(text,&fmt,&reveal,true);
        assert!(!String::from_utf16_lossy(&d.words).contains("secret"));
    }
    #[test] fn date_display_keeps_utf16_original_and_maps_next_entity(){
        use crate::date_data::{DateEntity,Style};
        let text="😀 дата, ссылка";
        let d=DateEntity{unix_time:123,style:Style::Relative};
        let fmt=json!({"text":text,"entities":[
            {"offset":3,"length":4,"type":d.json()},
            {"offset":9,"length":6,"type":{"@type":"textEntityTypeBold"}}]});
        let shown=display_with_dates(text,&fmt,&Default::default(),false,|_|Some("через 12 секунд".into()));
        assert_eq!(fmt["text"],text);
        assert_eq!(String::from_utf16_lossy(&shown.words),"😀 через 12 секунд, ссылка");
        let bold=shown.entities.iter().find(|e|e.kind=="textEntityTypeBold").unwrap();
        assert_eq!(String::from_utf16_lossy(&shown.words[bold.range.clone()]),"ссылка");
        let date=shown.entities.iter().find(|e|e.date.is_some()).unwrap();
        assert_eq!(String::from_utf16_lossy(&shown.words[date.range.clone()]),"через 12 секунд");
        let mut hidden=fmt.clone();
        hidden["entities"].as_array_mut().unwrap().push(json!({"offset":3,"length":4,"type":{"@type":"textEntityTypeSpoiler"}}));
        let shown=display_with_dates(text,&hidden,&Default::default(),false,|_|Some("PRIVATE TIME".into()));
        assert!(!String::from_utf16_lossy(&shown.words).contains("PRIVATE"));
        assert!(!String::from_utf16_lossy(&shown.words).contains("дата"));
        assert_eq!(shown.concealed.len(),1);
    }
    #[test]fn date_replacement_does_not_duplicate_entities(){
        use crate::date_data::{DateEntity,Style};
        let a=DateEntity{unix_time:1,style:Style::Original};let b=DateEntity{unix_time:2,style:Style::Relative};
        let mut f=json!({"text":"date","entities":[]});
        replace_date(&mut f,0,4,Some(a));replace_date(&mut f,0,4,Some(b));
        assert_eq!(f["entities"].as_array().unwrap().len(),1);
        assert_eq!(f["entities"][0]["type"],b.json());
        replace_date(&mut f,0,4,None);
        assert!(f["entities"].as_array().unwrap().is_empty());
    }
    #[test]fn date_cannot_be_nested_in_spoiler_or_other_pre_entity(){
        use crate::date_data::{DateEntity,Style};
        let d=DateEntity{unix_time:1,style:Style::Original};
        let mut f=json!({"text":"abcd","entities":[{"offset":0,"length":4,"type":{"@type":"textEntityTypeSpoiler"}}]});
        assert!(date_conflicts(&f,1,3).spoiler);
        let orig=f.clone();replace_date(&mut f,1,3,Some(d));assert_eq!(f,orig);
        f["entities"][0]["type"]["@type"]=json!("textEntityTypeBold");
        assert!(date_conflicts(&f,1,3).other);
        replace_date(&mut f,1,3,Some(d));
        let list=f["entities"].as_array().unwrap();assert_eq!(list.len(),3);
        assert_eq!(list[0]["length"],1);assert_eq!(list[2]["offset"],3);
        assert!(overlaps_date(&f,0,4,false));
        assert!(!overlaps_date(&f,0,4,true));
    }
}

/// Applied style state of a normalized UTF-16 selection. A block with a language
/// and a plain preformatted block share the same menu item.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum StyleState { Off, On, Mixed }
pub fn style_kind(choice:usize,kind:&str)->bool {
    match choice {
        1=>kind=="textEntityTypeBold", 2=>kind=="textEntityTypeItalic",
        3=>kind=="textEntityTypeUnderline", 4=>kind=="textEntityTypeSpoiler",
        5=>kind=="textEntityTypeStrikethrough", 6=>kind=="textEntityTypeCode",
        7=>matches!(kind,"textEntityTypePre"|"textEntityTypePreCode"),
        8=>kind=="textEntityTypeBlockQuote", 9=>kind=="textEntityTypeTextUrl",
        10=>kind=="textEntityTypeExpandableBlockQuote",11=>kind=="textEntityTypeDateTime",
        _=>false
    }
}
pub fn selection_range(text:&str,mut start:usize,mut end:usize)->Range<usize>{
    let mut at=0;
    for cluster in text.graphemes(true){
        let next=at+cluster.encode_utf16().count();
        if start>at&&start<next{start=at}
        if end>at&&end<next{end=next}
        at=next;
    }
    start.min(at)..end.min(at)
}
pub fn style_state(fmt:&Value,range:Range<usize>,choice:usize)->StyleState{
    if range.is_empty(){return StyleState::Off}
    let mut ranges:Vec<_>=entities(fmt,range.end).into_iter()
        .filter(|e|style_kind(choice,&e.kind)&&overlaps(&e.range,&range))
        .map(|e|e.range.start.max(range.start)..e.range.end).collect();
    ranges.sort_by_key(|r|r.start);
    if ranges.is_empty(){return StyleState::Off}
    let mut cursor=range.start;
    for r in ranges {
        if r.start>cursor{return StyleState::Mixed}
        cursor=cursor.max(r.end);
    }
    if cursor==range.end{StyleState::On}else{StyleState::Mixed}
}
/// Clear explicitly applied styles, preserving unrelated Telegram entities
/// (e.g. custom emoji, mentions, automatic URL recognition). Atomic date
/// entities are removed whole when intersected; splitting one would produce
/// two independent timestamps. Continuous character styles are split.
pub fn clear_styles(fmt:&mut Value,range:Range<usize>,choice:Option<usize>){
    if range.is_empty(){return}
    let Some(list)=fmt["entities"].as_array_mut()else{return};
    let mut next=Vec::new();
    for e in list.drain(..){
        let a=number_default(&e["offset"]).max(0) as usize;
        let b=a.saturating_add(number_default(&e["length"]).max(0) as usize);
        let kind=e["type"]["@type"].as_str().unwrap_or("");
        let matches=choice.map_or_else(||(1..=11).any(|n|style_kind(n,kind)),|n|style_kind(n,kind));
        if !matches||!overlaps(&(a..b),&range){next.push(e);continue}
        if kind=="textEntityTypeDateTime"{continue}
        for (p,q) in [(a,b.min(range.start)),(a.max(range.end),b)]{
            if p<q{let mut e=e.clone();e["offset"]=json!(p);e["length"]=json!(q-p);next.push(e);}
        }
    }
    next.sort_by_key(|v|(number_default(&v["offset"]),-number_default(&v["length"])));
    *list=next;
}

#[cfg(test)]
mod format_selection_tests {
    use super::*;
    #[test] fn mixed_and_active_cover_union_not_overlap(){
        let f=json!({"text":"abcde","entities":[
            {"offset":0,"length":2,"type":{"@type":"textEntityTypeBold"}},
            {"offset":2,"length":2,"type":{"@type":"textEntityTypeBold"}}]});
        assert_eq!(style_state(&f,0..4,1),StyleState::On);
        assert_eq!(style_state(&f,1..5,1),StyleState::Mixed);
        assert_eq!(style_state(&f,4..5,1),StyleState::Off);
    }
    #[test] fn metadata_style_groups_and_atomic_dates(){
        let mut f=json!({"text":"abcd\nefgh","entities":[
            {"offset":0,"length":2,"type":{"@type":"textEntityTypePre"}},
            {"offset":2,"length":2,"type":{"@type":"textEntityTypePreCode","language":"rust"}},
            {"offset":5,"length":4,"type":{"@type":"textEntityTypeDateTime"}},
            {"offset":0,"length":9,"type":{"@type":"textEntityTypeItalic"}}]});
        assert_eq!(style_state(&f,0..4,7),StyleState::On);
        assert_eq!(style_state(&f,2..5,7),StyleState::Mixed);
        clear_styles(&mut f,6..7,None);
        assert_eq!(f["text"],"abcd\nefgh");
        assert_eq!(style_state(&f,5..9,11),StyleState::Off);
        assert_eq!(style_state(&f,0..6,2),StyleState::On);
        assert_eq!(style_state(&f,6..7,2),StyleState::Off);
        assert_eq!(style_state(&f,7..9,2),StyleState::On);
        clear_styles(&mut f,1..3,Some(7));
        assert_eq!(style_state(&f,0..1,7),StyleState::On);
        assert_eq!(style_state(&f,1..3,7),StyleState::Off);
        assert_eq!(style_state(&f,3..4,7),StyleState::On);
        assert!(f["entities"].as_array().unwrap().iter().any(|e|e["offset"]==3&&e["type"]["language"]=="rust"));

    }
    #[test] fn clear_preserves_unicode_and_semantic_custom_emoji(){
        let text="a👩🏿‍💻\nb";
        let n=text.encode_utf16().count();
        let range=selection_range(text,2,n-1);
        assert_eq!(range,1..n-1);
        let mut f=json!({"text":text,"entities":[
            {"offset":0,"length":n,"type":{"@type":"textEntityTypeSpoiler"}},
            {"offset":1,"length":7,"type":{"@type":"textEntityTypeCustomEmoji","custom_emoji_id":42}},
            {"offset":0,"length":1,"type":{"@type":"textEntityTypeDateTime"}}]});
        clear_styles(&mut f,range,None);
        assert_eq!(f["text"],text);
        let e=f["entities"].as_array().unwrap();
        assert_eq!(e.len(),4);
        assert_eq!(style_state(&f,1..n-1,4),StyleState::Off);
        assert!(e.iter().any(|e|e["type"]["custom_emoji_id"]==42));
        clear_styles(&mut f,0..1,None);
        assert!(!f["entities"].as_array().unwrap().iter().any(|e|e["type"]["@type"]=="textEntityTypeDateTime"));
    }
}

#[cfg(test)]
mod composer_splice_perf{
    use super::*;
    use std::{hint::black_box,time::{Duration,Instant}};
    fn mixed(target:usize)->Value{
        let row="Жирный 😀 сайт https://t.me/demo · скрыто 👩‍💻\n";
        let length=row.encode_utf16().count();
        let mut text=String::new();let mut entities=Vec::new();
        for pos in (0..target).step_by(length){
            text.push_str(row);
            for (offset,n,kind) in [(0,6,"textEntityTypeBold"),(10,4,"textEntityTypeItalic"),(15,17,"textEntityTypeTextUrl"),(35,5,"textEntityTypeSpoiler")]{
                let ty=if kind=="textEntityTypeTextUrl"{json!({"@type":kind,"url":"https://t.me/demo"})}else{json!({"@type":kind})};
                entities.push(json!({"@type":"textEntity","offset":pos+offset,"length":n,"type":ty}));
            }
        }
        json!({"@type":"formattedText","text":text,"entities":entities,"preview":{"isDisabled":true}})
    }
    fn pct(mut values:Vec<Duration>,p:usize)->u128{values.sort();values[(values.len()*p/100).min(values.len()-1)].as_nanos()}
    #[test]fn scalar_splices_match_reference_for_insert_delete_paste_and_undo(){
        for old in ["a😀b","🧑‍💻 abc \n🇷🇺","aaééé","한글 문자","á👍🏽x","😀😀😀",""]{
            let len=old.encode_utf16().count();let fmt=json!({"text":old,"entities":[{"offset":0,"length":len,"type":{"@type":"textEntityTypeBold"}},{"offset":1,"length":2,"type":{"@type":"textEntityTypeCustomEmoji"}}],"preview":{"x":1}});
            for (i,_) in old.char_indices().chain(std::iter::once((old.len(),'\0'))){
                for insert in ["","漢","🚀","abc\n🇯🇵"]{
                    let mut new=old.to_owned();new.insert_str(i,insert);
                    assert_eq!(adjust(&fmt,&new),adjust_reference(&fmt,&new),"{old:?}/{i}/{insert}");
                    let mut out=fmt.clone();adjust_in_place(&mut out,&new);assert_eq!(out,adjust_reference(&fmt,&new));
                    let reference=adjust_reference(&out,old);adjust_in_place(&mut out,old);assert_eq!(out,reference);
                }
                if let Some(ch)=old[i..].chars().next(){let new=format!("{}{}",&old[..i],&old[i+ch.len_utf8()..]);assert_eq!(adjust(&fmt,&new),adjust_reference(&fmt,&new));}
            }
        }
    }
    #[test]fn benchmark_mixed_3k_10k_utf16_splice_p95_p99(){
        for target in [3072,10240]{
            let fmt=mixed(target);let old=fmt["text"].as_str().unwrap();
            let positions=old.char_indices().map(|(i,_)|i).collect::<Vec<_>>();let center=positions[positions.len()/2];
            let mut inserted=old.to_owned();inserted.insert_str(center,"Ж🙂");
            let mut old_times=vec![];let mut new_times=vec![];
            for _ in 0..250{
                let mut candidate=fmt.clone();
                let t=Instant::now();let reference=black_box(adjust_reference(black_box(&fmt),black_box(&inserted)));old_times.push(t.elapsed());
                let t=Instant::now();adjust_in_place(black_box(&mut candidate),black_box(&inserted));new_times.push(t.elapsed());
                assert_eq!(candidate,reference);
            }
            eprintln!("formatted {} UTF-16, {} entities: reference p95/p99 {} / {} ns; in-place {} / {} ns",old.encode_utf16().count(),fmt["entities"].as_array().unwrap().len(),pct(old_times.clone(),95),pct(old_times,99),pct(new_times.clone(),95),pct(new_times,99));
        }
    }
}
