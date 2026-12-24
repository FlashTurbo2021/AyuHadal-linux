//! Compact, readonly art index. Payload: dimensions + premultiplied BGRA palette
//! followed by palette-index RLE. No image codec/decompression library required.
use std::{collections::HashMap, sync::OnceLock};

static BYTES: &[u8] = include_bytes!("../assets/emoji-art.bin");
static INDEX: &str = include_str!("../assets/emoji-art-index.tsv");
static MAP: OnceLock<HashMap<&'static str, Asset>> = OnceLock::new();
pub const MAX_SIDE: usize = 56;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Asset {
    offset: usize,
    len: usize,
}
fn index() -> &'static HashMap<&'static str, Asset> {
    MAP.get_or_init(|| INDEX.lines().filter_map(|line| {
        let mut fields = line.split('\t');
        let key = fields.next()?;
        let offset:usize = fields.next()?.parse().ok()?;
        let len:usize = fields.next()?.parse().ok()?;
        BYTES.get(offset..offset.checked_add(len)?)?;
        Some((key,Asset{offset,len}))
    }).collect())
}
pub fn lookup(cluster: &str) -> Option<Asset> {
    // FE0E explicitly requests text presentation, not an image.
    if cluster.is_empty() || cluster.contains('\u{fe0e}') || cluster.len()>128 {
        return None;
    }
    let map=index();
    if let Some(asset)=map.get(cluster) {return Some(*asset);}
    if cluster.contains('\u{fe0f}') {
        let normalized: String=cluster.chars().filter(|c|*c!='\u{fe0f}').collect();
        return map.get(normalized.as_str()).copied();
    }
    None
}
impl Asset {
    pub fn decode(self, out:&mut [u32], stride:usize)->Option<usize> {
        let bytes=BYTES.get(self.offset..self.offset.checked_add(self.len)?)?;
        let n=usize::from(*bytes.first()?);
        let count=usize::from(*bytes.get(1)?);
        if n==0 || n>MAX_SIDE || count>192 || stride<n || out.len()<stride.checked_mul(n)? {return None;}
        let palette=bytes.get(2..2+4*count)?;
        let mut at=2+4*count;
        let mut pos=0;
        // Encoding uses either palette indices or raw premultiplied BGRA
        // for full-color shaded faces. Both are bounded by n*n output.
        let mut push=|pixel:u32| -> Option<()> {
            if pos>=n*n{return None}
            out[(pos/n)*stride+pos%n]=pixel;
            pos+=1;
            Some(())
        };
        let pixel=|at:&mut usize| -> Option<u32>{
            if count==0 {
                let px=u32::from_le_bytes(bytes.get(*at..at.checked_add(4)?)?.try_into().ok()?);
                *at+=4;Some(px)
            } else {
                let ix=usize::from(*bytes.get(*at)?); *at+=1;
                if ix>=count{return None}
                Some(u32::from_le_bytes(palette.get(ix*4..ix*4+4)?.try_into().ok()?))
            }
        };
        while at<bytes.len(){
            let code=*bytes.get(at)?;at+=1;
            let run=usize::from(code&0x7f)+1;
            if code&0x80!=0{
                let px=pixel(&mut at)?;
                for _ in 0..run {push(px)?;}
            }else{
                for _ in 0..run {push(pixel(&mut at)?)?;}
            }
        }
        if pos==n*n {Some(n)} else {None}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_unicode_and_variation_presentation() {
        assert!(lookup("😀").is_some());
        assert_eq!(lookup("❤️"),lookup("❤"));
        assert!(lookup("❤\u{fe0e}").is_none());
        assert!(lookup("a").is_none());
        assert_ne!(lookup("👍"),lookup("👍🏿"));
        assert!(lookup("👩‍💻").is_some());
    }
    #[test]
    fn every_asset_decodes_inside_scratch_with_premultiplied_alpha() {
        let mut pixels=[0u32;MAX_SIDE*MAX_SIDE];
        assert!(index().len()>1000);
        for (&key,&asset) in index(){
            let n=asset.decode(&mut pixels,MAX_SIDE).unwrap_or_else(||panic!("bad tile: {key:?}"));
            assert!(n<=MAX_SIDE);
            for row in pixels.chunks_exact(MAX_SIDE).take(n){
                for px in row.iter().take(n){
                    let [b,g,r,a]=px.to_le_bytes();
                    assert!(r<=a&&g<=a&&b<=a,"not premultiplied: {key:?}");
                }
            }
        }
    }
}
