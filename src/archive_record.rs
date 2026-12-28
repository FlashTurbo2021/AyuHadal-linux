//! Compact archive row: one JSON metadata allocation, decoded immutable image
//! bytes shared by the archive, ghost layout and bounded preview decoder.
//! Disk schema remains the original JSON; payloads are encoded directly to the
//! streaming writer in bounded pieces, never copied into a whole image string.
use super::*;
use std::io::{self,Write};
use crate::profiles::aux_pages::{IMAGE_FIELDS as FIELDS, IMAGE_THRESHOLD};
#[derive(Clone)]enum Image{Bytes(Arc<[u8]>),Text(Arc<str>)}
impl Image{
 fn new(s:String)->Self{if let Some(b)=crate::calls_data::b64_decode(&s,archive_data::MAX_IMAGE_BYTES){Self::Bytes(Arc::from(b))}else{Self::Text(Arc::from(s))}}
 fn string(&self)->String{match self{Self::Bytes(b)=>crate::calls_data::b64_encode(b),Self::Text(s)=>s.to_string()}}
 fn bytes(&self)->Arc<[u8]>{match self{Self::Bytes(b) if archive_data::image_bytes_valid(b)=>b.clone(),_=>Default::default()}}
 fn write_json(&self,out:&mut impl Write)->io::Result<()>{match self{Self::Bytes(b)=>{out.write_all(b"\"")?;for block in b.chunks(3*4096){out.write_all(crate::calls_data::b64_encode(block).as_bytes())?;}out.write_all(b"\"")},Self::Text(s)=>serde_json::to_writer(out,s.as_ref()).map_err(io::Error::other)}}
 #[cfg(test)]fn storage_bytes(&self)->usize{match self{Self::Bytes(b)=>b.len(),Self::Text(s)=>s.len()}}
}
pub(super) struct Record{raw:Box<[u8]>,images:[Option<Image>;4],pub key:Key,pub delete:bool,pub edit:bool,pub date:i64,pub retained_at:i64,pub event_at:i64,pub topic:Value,pub reply:Option<Key>,pub reply_neutral:bool,pub bytes:usize,pub rank:u8,pub files:Box<[i64]>,spoiler:bool}
impl Record{
 pub(super) fn page_images(&self) -> [Option<&[u8]>;4] {
    self.images.each_ref().map(|img|match img {
        Some(Image::Bytes(b)) if b.len()>=IMAGE_THRESHOLD=>Some(b.as_ref()),
        _=>None,
    })
 }
 pub(super) fn page_weight(&self)->usize{
    self.page_images().into_iter().flatten().fold(self.bytes,|n,b|n.saturating_sub(b.len().div_ceil(3)*4))
 }
 pub(super) fn write_page_json(&self,out:&mut Vec<u8>)->io::Result<()>{
    let images=self.page_images();
    if images.iter().all(Option::is_none){return self.write_json(out)}
    let mut face=self.face();
    let mut mask=0u8;
    for (i,(field,name)) in FIELDS.into_iter().enumerate(){
        if images[i].is_some(){mask|=1<<i}
        else if let Some(img)=&self.images[i]{face[field][name]=Value::String(img.string());}
    }
    // Archive records are objects. Only the on-disk representation may
    // wrap one in an array, so user-provided JSON cannot forge a reference.
    serde_json::to_writer(out,&(mask,face)).map_err(io::Error::other)
 }
 pub fn new(mut v:Value,key:Key)->Self{
  let bytes=size(&v);let rank=archive_data::row_image_rank(&v).min(2);let files=image_refs(&v).into_iter().collect::<Vec<_>>().into_boxed_slice();let reply=reply_source(&v,key.0);let reply_neutral=v["reply"]["label"]=="Исходное сообщение недоступно";let delete=v["kind"]=="delete";let edit=v["kind"]=="edit";let date=live::number(&v["date"]);let topic=v["topic"].clone();let spoiler=v["media"]["spoiler"]==true;
  let observed = live::number(&v["observed"]);
  let edited = live::number(&v["edit_date"]);
  let captured = live::number(&v["captured_at"]);
  let event_at = if edit && edited > 0 { edited } else if observed > 0 { observed } else { date };
  let retained_at = if (delete || edit) && observed > 0 { observed }
    else if captured > 0 { captured } else { event_at };
  let mut images:[Option<Image>;4]=Default::default();for(i,(field,name))in FIELDS.into_iter().enumerate(){if let Some(o)=v.as_object_mut().and_then(|o|o.get_mut(field)).and_then(Value::as_object_mut){if o.get(name).is_some_and(Value::is_string){if let Some(Value::String(s))=o.remove(name){images[i]=Some(Image::new(s));}}}}
  let raw=serde_json::to_vec(&v).expect("valid JSON archive row").into_boxed_slice();Self{raw,images,key,delete,edit,date,retained_at,event_at,topic,reply,reply_neutral,bytes,rank,files,spoiler}
 }
 pub fn face(&self)->Value{serde_json::from_slice(&self.raw).expect("immutable archive JSON")}
 pub fn value(&self)->Value{let mut v=self.face();for(i,(field,name))in FIELDS.into_iter().enumerate(){if let Some(img)=&self.images[i]{v[field][name]=json!(img.string());}}v}
 pub fn repeats(&self,v:&Value)->bool{let face=self.face();if archive_data::repeats_uncaptured_snapshot(&face,v){return true}if self.images.iter().all(Option::is_none){return face==*v}false}
 pub fn same_value(&self,v:&Value)->bool{self.value()==*v}
 pub fn preview_refs(&self)->(Arc<[u8]>,Arc<[u8]>,Arc<[u8]>){let get=|i:usize|self.images[i].as_ref().map_or_else(Default::default,Image::bytes);(if self.spoiler{Default::default()}else{get(0)},get(2),if self.spoiler{Default::default()}else{get(1)})}
 pub fn write_json(&self,out:&mut impl Write)->io::Result<()>{if self.images.iter().all(Option::is_none){return out.write_all(&self.raw)}let face=self.face();let map=face.as_object().ok_or_else(||io::Error::other("Invalid packed archive row"))?;out.write_all(b"{")?;for(i,(k,v))in map.iter().enumerate(){if i>0{out.write_all(b",")?;}serde_json::to_writer(&mut *out,k).map_err(io::Error::other)?;out.write_all(b":")?;let slots=if k=="media"{Some([0,1])}else if k=="article"{Some([2,3])}else{None};if let Some(slots)=slots.filter(|a|a.iter().any(|i|self.images[*i].is_some())){let map=v.as_object().ok_or_else(||io::Error::other("Invalid packed image metadata"))?;out.write_all(b"{")?;let mut first=true;for(n,x)in map{if !first{out.write_all(b",")?;}first=false;serde_json::to_writer(&mut *out,n).map_err(io::Error::other)?;out.write_all(b":")?;serde_json::to_writer(&mut *out,x).map_err(io::Error::other)?;}for j in slots{if let Some(img)=&self.images[j]{if !first{out.write_all(b",")?;}first=false;serde_json::to_writer(&mut *out,FIELDS[j].1).map_err(io::Error::other)?;out.write_all(b":")?;img.write_json(out)?;}}out.write_all(b"}")?;}else{serde_json::to_writer(&mut *out,v).map_err(io::Error::other)?;}}out.write_all(b"}")}
 #[cfg(test)]fn storage_bytes(&self)->usize{self.raw.len()+self.images.iter().flatten().map(Image::storage_bytes).sum::<usize>()}
}
#[cfg(test)]mod tests{use super::*;#[test]fn packed_archive_exact_payload_shared_and_smaller(){let raw=include_bytes!("../fixtures/archive-original.png");let original=crate::calls_data::b64_encode(raw);let v=json!({"kind":"delete","chat":7,"id":9,"date":10,"media":{"kind":"photo","preview":original,"preview_rank":2,"fallback":"AAAA"},"article":{"preview":"!malformed"},"previous":"example"});let p=Record::new(v.clone(),(7,9));assert_eq!(p.value(),v);let mut bytes=Vec::new();p.write_json(&mut bytes).unwrap();assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(),v);assert!(p.storage_bytes()<bytes.len()*9/10);let a=p.preview_refs();let b=p.preview_refs();assert!(Arc::ptr_eq(&a.0,&b.0));assert_eq!(a.0.as_ref(),raw);assert!(a.1.is_empty());}}

#[cfg(test)]mod storage_bench{
 use super::*;
 fn fixture(i:i64)->Value{let text=format!("message {i} {}","Тест abc ".repeat(12));let mut v=json!({"kind":"delete","chat":7,"id":i,"sender":123,"sender_is_chat":false,"sender_is_user":true,"channel":0,"channel_post":false,"signature":"","sender_tag":"","out":false,"topic":{"forum_topic_id":0},"date":1700000000+i,"edited":false,"pinned":false,"views":0,"album":0,"plain":true,"card":null,"article":null,"special":null,"forwarded":null,"reactions":[],"reply":null,"previous":text,"summary":text,"format":{"text":text,"entities":[]},"styles":[],"media":null});if i%32==0{let raw=include_bytes!("../fixtures/archive-original.png");v["media"]=json!({"id":i,"kind":"photo","preview":crate::calls_data::b64_encode(raw),"preview_rank":2,"width":384,"height":256});}v}
 fn run(packed:bool){let start=crate::model::memory_test_snapshot();let timer=std::time::Instant::now();let mut total=0usize;if packed{let mut rows=Vec::new();for i in 1..=4096{let v=fixture(i);total+=size(&v);rows.push(Arc::new(Record::new(v,(7,i))));}let end=crate::model::memory_test_snapshot();let stored=rows.iter().map(|r|r.storage_bytes()).sum::<usize>();eprintln!("archive_storage packed=true logical={} compact={} base_private={} private={} peak_commit={} ws={} elapsed_ms={}",total,stored,start.1,end.1,end.2,end.0,timer.elapsed().as_millis());assert!(stored<total);std::hint::black_box(&rows);std::thread::sleep(std::time::Duration::from_millis(150));}else{let mut rows=Vec::new();for i in 1..=4096{let v=fixture(i);total+=size(&v);rows.push(Arc::new(v));}let end=crate::model::memory_test_snapshot();eprintln!("archive_storage packed=false logical={} base_private={} private={} peak_commit={} ws={} elapsed_ms={}",total,start.1,end.1,end.2,end.0,timer.elapsed().as_millis());std::hint::black_box(&rows);std::thread::sleep(std::time::Duration::from_millis(150));}}
 #[test]fn archive_memory_dom_reference(){run(false)}
 #[test]fn archive_memory_packed(){run(true)}
}
