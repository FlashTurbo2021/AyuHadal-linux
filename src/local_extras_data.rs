//! Bounded account-local metadata and deterministic user-requested ZIP format.
use serde_json::{json,Value};
use std::{collections::BTreeMap,io::{self,Read,Write,Seek,SeekFrom}};
pub const MAX_ROWS:usize=512;
pub const MAX_NOTE:usize=1024;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum Label{Waiting,Project,Later}
impl Label{pub const ALL:[Self;3]=[Self::Waiting,Self::Project,Self::Later];pub fn title(self)->&'static str{match self{Self::Waiting=>"Жду ответа",Self::Project=>"Проект",Self::Later=>"На потом"}}fn key(self)->&'static str{match self{Self::Waiting=>"waiting",Self::Project=>"project",Self::Later=>"later"}}fn decode(v:&Value)->Option<Self>{Self::ALL.into_iter().find(|l|v.as_str()==Some(l.key()))}}
#[derive(Clone,Debug,Default,Eq,PartialEq)]pub struct Row{pub label:Option<Label>,pub note:String}
#[derive(Clone,Debug,Default,Eq,PartialEq)]pub struct Data{pub rows:BTreeMap<i64,Row>}
fn valid_chat(chat:i64)->bool{chat!=0&&!crate::secret_data::is_secret(chat)}
pub fn valid_note(s:&str)->bool{s.encode_utf16().count()<=MAX_NOTE&&!s.chars().any(|c|c.is_control()&&!matches!(c,'\r'|'\n'|'\t'))}
impl Data{
 pub fn decode(v:&Value,profile:&str,me:i64)->Option<Self>{if v.is_null(){return Some(Self::default())}if v["version"]!=1||v["profile"].as_str()!=Some(profile)||v["account"].as_i64()!=Some(me){return None}let rows=v["rows"].as_array()?;if rows.len()>MAX_ROWS{return None}let mut out=Self::default();for row in rows{let chat=row["chat"].as_i64().filter(|n|valid_chat(*n))?;let note=row["note"].as_str()?;if !valid_note(note){return None}let label=if row["label"].is_null(){None}else{Some(Label::decode(&row["label"])?)};if label.is_none()&&note.is_empty()||out.rows.insert(chat,Row{label,note:note.into()}).is_some(){return None}}Some(out)}
 pub fn packet(&self,profile:&str,me:i64)->Value{json!({"version":1,"profile":profile,"account":me,"rows":self.rows.iter().map(|(chat,row)|json!({"chat":chat,"label":row.label.map(Label::key),"note":row.note})).collect::<Vec<_>>()})}
 pub fn set(&mut self,chat:i64,row:Row)->bool{if !valid_chat(chat)||!valid_note(&row.note){return false}if row.label.is_none()&&row.note.is_empty(){self.rows.remove(&chat);return true}if !self.rows.contains_key(&chat)&&self.rows.len()>=MAX_ROWS{return false}self.rows.insert(chat,row);true}
}
pub fn zip_name(id:i64,name:&str)->String{let safe=name.chars().map(|c|if c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'/'|'\\'|':'|'?'|'*'|'<'|'>'|'|'|'"'){'_'}else{c}).take(90).collect::<String>();let safe=safe.trim_matches(['.',' ']);format!("attachments/{id}-{}",if safe.is_empty(){"file"}else{safe})}
const fn crc_table()->[u32;256]{let mut t=[0;256];let mut i=0;while i<256{let mut x=i as u32;let mut j=0;while j<8{x=(x>>1)^(0xedb88320&0u32.wrapping_sub(x&1));j+=1;}t[i]=x;i+=1;}t}
const CRC:[u32;256]=crc_table();
fn crc_step(mut crc:u32,bytes:&[u8])->u32{for &b in bytes{crc=(crc>>8)^CRC[((crc^u32::from(b))&255)as usize];}crc}
#[cfg(test)]fn crc32(bytes:&[u8])->u32{!crc_step(!0,bytes)}
fn u16w(w:&mut impl Write,v:u16)->io::Result<()>{w.write_all(&v.to_le_bytes())}
fn u32w(w:&mut impl Write,v:u32)->io::Result<()>{w.write_all(&v.to_le_bytes())}
fn u64w(w:&mut impl Write,v:u64)->io::Result<()>{w.write_all(&v.to_le_bytes())}
struct Entry{name:String,crc:u32,size:u64,offset:u64}
pub struct Zip<W>{w:W,entries:Vec<Entry>}
impl<W:Write+Seek> Zip<W>{
 pub fn new(w:W)->Self{Self{w,entries:vec![]}}
 pub fn add(&mut self,name:&str,bytes:&[u8])->io::Result<()>{self.add_reader(name,bytes.len()as u64,&mut &bytes[..])}
 /// STORE streaming. ZIP64 sizes/offsets only when required, no in-memory
 /// attachment buffer and no arbitrary Telegram-size restriction.
 pub fn add_reader(&mut self,name:&str,size:u64,r:&mut impl Read)->io::Result<()> {
  if name.is_empty()||name.len()>u16::MAX as usize||name.contains('\\')||name.split('/').any(|s|s.is_empty()||s=="."||s=="..")||self.entries.len()>=102||self.entries.iter().any(|e|e.name==name){return Err(io::Error::other("invalid archive entry"))}
  let offset=self.w.stream_position()?;let large=size>=u32::MAX as u64;let version=if large{45}else{20};let sz=if large{u32::MAX}else{size as u32};let w=&mut self.w;u32w(w,0x04034b50)?;u16w(w,version)?;u16w(w,0x800)?;u16w(w,0)?;u16w(w,0)?;u16w(w,33)?;let crc_at=w.stream_position()?;u32w(w,0)?;u32w(w,sz)?;u32w(w,sz)?;u16w(w,name.len()as u16)?;u16w(w,if large{20}else{0})?;w.write_all(name.as_bytes())?;if large{u16w(w,1)?;u16w(w,16)?;u64w(w,size)?;u64w(w,size)?;}
  let mut crc=!0u32;let mut left=size;let mut buf=vec![0u8;128*1024];while left>0{let n=r.read(&mut buf[..left.min(128*1024)as usize])?;if n==0{return Err(io::Error::new(io::ErrorKind::UnexpectedEof,"attachment changed"))}crc=crc_step(crc,&buf[..n]);w.write_all(&buf[..n])?;left-=n as u64;}if r.read(&mut buf[..1])?!=0{return Err(io::Error::other("attachment changed"))}crc=!crc;let end=w.stream_position()?;w.seek(SeekFrom::Start(crc_at))?;u32w(w,crc)?;w.seek(SeekFrom::Start(end))?;self.entries.push(Entry{name:name.into(),crc,size,offset});Ok(())
 }
 pub fn finish(mut self)->io::Result<W>{let w=&mut self.w;let start=w.stream_position()?;let mut zip64=false;for e in &self.entries{let large=e.size>=u32::MAX as u64;let far=e.offset>=u32::MAX as u64;let extra=(if large{16}else{0})+(if far{8}else{0});let z=extra>0;zip64|=z;let size=if large{u32::MAX}else{e.size as u32};let offset=if far{u32::MAX}else{e.offset as u32};u32w(w,0x02014b50)?;u16w(w,if z{45}else{20})?;u16w(w,if z{45}else{20})?;u16w(w,0x800)?;u16w(w,0)?;u16w(w,0)?;u16w(w,33)?;u32w(w,e.crc)?;u32w(w,size)?;u32w(w,size)?;u16w(w,e.name.len()as u16)?;u16w(w,if z{extra+4}else{0})?;for _ in 0..3{u16w(w,0)?;}u32w(w,0)?;u32w(w,offset)?;w.write_all(e.name.as_bytes())?;if z{u16w(w,1)?;u16w(w,extra)?;if large{u64w(w,e.size)?;u64w(w,e.size)?;}if far{u64w(w,e.offset)?;}}}
 let end=w.stream_position()?;let size=end-start;zip64|=start>=u32::MAX as u64||size>=u32::MAX as u64;let n=self.entries.len()as u64;
 if zip64{u32w(w,0x06064b50)?;u64w(w,44)?;u16w(w,45)?;u16w(w,45)?;u32w(w,0)?;u32w(w,0)?;u64w(w,n)?;u64w(w,n)?;u64w(w,size)?;u64w(w,start)?;u32w(w,0x07064b50)?;u32w(w,0)?;u64w(w,end)?;u32w(w,1)?;}
 u32w(w,0x06054b50)?;u16w(w,0)?;u16w(w,0)?;u16w(w,if zip64{u16::MAX}else{n as u16})?;u16w(w,if zip64{u16::MAX}else{n as u16})?;u32w(w,if zip64{u32::MAX}else{size as u32})?;u32w(w,if zip64{u32::MAX}else{start as u32})?;u16w(w,0)?;w.flush()?;Ok(self.w)}
}
#[cfg(test)]mod tests{use super::*;
 #[test]fn bound_profile_and_account_and_single_label(){let mut d=Data::default();assert!(d.set(1,Row{label:Some(Label::Waiting),note:"local".into()}));assert!(d.set(1,Row{label:Some(Label::Project),note:"local".into()}));let v=d.packet("p",9);assert_eq!(Data::decode(&v,"p",9),Some(d.clone()));assert!(Data::decode(&v,"q",9).is_none());assert!(Data::decode(&v,"p",8).is_none());assert!(!d.set(2,Row{label:None,note:"a".repeat(MAX_NOTE+1)}));assert!(!d.set(crate::secret_data::chat_id(1).unwrap(),Row{label:Some(Label::Later),note:String::new()}));assert!(d.set(1,Row::default()));assert!(d.rows.is_empty())}
 #[test]fn zip_has_utf8_crc_central_directory_and_safe_names(){assert_eq!(crc32(b"123456789"),0xcbf43926);let mut z=Zip::new(io::Cursor::new(vec![]));assert!(z.add("../bad",b"bad").is_err());let n=zip_name(123,"../x:фото.jpg");assert_eq!(n,"attachments/123-_x_фото.jpg");z.add("messages.json",b"{}").unwrap();z.add(&n,b"123456789").unwrap();assert!(z.add(&n,b"dup").is_err());let b=z.finish().unwrap().into_inner();assert_eq!(&b[..4],b"PK\x03\x04");assert_eq!(&b[b.len()-22..b.len()-18],b"PK\x05\x06");assert!(b.windows(4).any(|x|x==b"PK\x01\x02"));if let Some(path)=std::env::var_os("HADAL_TEST_ZIP"){std::fs::write(path,b).unwrap();}}
}

/// The export is a fresh server response, never an archive row or local
/// placeholder; explicit bounds and unknown retention/protection fail closed.
pub fn export_eligible(v:&Value,chat:i64,id:i64)->bool{
 v["@type"]=="message"&&crate::archive_data::message_allowed(v)&&crate::archive_data::key(v)==(chat,id)
 &&crate::archive_data::key(v).1>0&&v["date"].as_i64().is_some_and(|n|n>0)
 &&["auto_delete_in","self_destruct_in"].into_iter().all(|k|v[k].is_null()||v[k].as_f64().is_some_and(|n|n.is_finite()&&n<=0.0))
 &&v["has_protected_content"]!=true&&v["is_content_secret"]!=true&&v["is_view_once"]!=true&&v["content"]["is_view_once"]!=true&&v["content"]["view_once"]!=true
 &&!matches!(v["content"]["@type"].as_str(),Some("messagePaidMedia"|"messageLiveLocation"))
}
pub fn export_chat(v:&Value,id:i64)->Option<Option<(bool,i64)>>{
 if !valid_chat(id)||v["@type"]!="chat"||v["id"].as_i64()!=Some(id)||v["has_protected_content"]!=false||v["message_auto_delete_time"].as_i64()!=Some(0){return None}
 match v["type"]["@type"].as_str()?{"chatTypePrivate"=>Some(None),"chatTypeBasicGroup"=>Some(Some((false,v["type"]["basic_group_id"].as_i64().filter(|n|*n>0)?))),"chatTypeSupergroup"=>Some(Some((true,v["type"]["supergroup_id"].as_i64().filter(|n|*n>0)?))),_=>None}
}
pub fn export_group(v:&Value,group:(bool,i64))->bool{
 let(large,id)=group;if v["@type"]!=if large{"supergroup"}else{"basicGroup"}||v["id"].as_i64()!=Some(id)||!large&&v["is_active"]!=true{return false}
 match v["status"]["@type"].as_str(){Some("chatMemberStatusMember"|"chatMemberStatusAdministrator")=>true,Some("chatMemberStatusRestricted"|"chatMemberStatusCreator")=>v["status"]["is_member"]==true,_=>false}
}
#[cfg(test)]mod export_tests{use super::*;#[test]fn fresh_export_expiry_and_revocation_are_fail_closed(){let v=json!({"@type":"message","id":4,"chat_id":5,"date":9,"can_be_saved":true,"content":{"@type":"messageText"}});assert!(export_eligible(&v,5,4));for (k,x) in [("can_be_saved",json!(false)),("self_destruct_type",json!({"@type":"messageSelfDestructTypeImmediately"})),("auto_delete_in",json!(2.0)),("ephemeral_content",json!({})),("chat_id",json!(6))]{let mut denied=v.clone();denied[k]=x;assert!(!export_eligible(&denied,5,4));}let mut chat=json!({"@type":"chat","id":5,"has_protected_content":false,"message_auto_delete_time":0,"type":{"@type":"chatTypeSupergroup","supergroup_id":12}});assert_eq!(export_chat(&chat,5),Some(Some((true,12))));chat["has_protected_content"]=json!(true);assert!(export_chat(&chat,5).is_none());let mut group=json!({"@type":"supergroup","id":12,"status":{"@type":"chatMemberStatusMember"}});assert!(export_group(&group,(true,12)));group["status"]["@type"]=json!("chatMemberStatusLeft");assert!(!export_group(&group,(true,12)));}}

#[cfg(test)]mod zip64_tests{use super::*;
 #[derive(Default)]struct Sparse{at:u64,bytes:Vec<(u64,Vec<u8>)>}
 impl Write for Sparse{fn write(&mut self,b:&[u8])->io::Result<usize>{self.bytes.push((self.at,b.to_vec()));self.at+=b.len()as u64;Ok(b.len())}fn flush(&mut self)->io::Result<()>{Ok(())}}
 impl Seek for Sparse{fn seek(&mut self,p:SeekFrom)->io::Result<u64>{self.at=match p{SeekFrom::Start(n)=>n,SeekFrom::Current(n)=>self.at.checked_add_signed(n).ok_or_else(||io::Error::other("offset"))?,SeekFrom::End(_)=>return Err(io::Error::other("end"))};Ok(self.at)}}
 #[test]fn zip64_large_offset_is_not_truncated(){let mut w=Sparse::default();w.seek(SeekFrom::Start(u64::from(u32::MAX)+7)).unwrap();let mut z=Zip::new(w);z.add("messages.json",b"{}").unwrap();let w=z.finish().unwrap();assert!(w.bytes.iter().any(|(_,b)|b==b"PK\x06\x06"));assert!(w.bytes.iter().any(|(_,b)|b==b"PK\x06\x07"));assert!(w.bytes.iter().any(|(_,b)|b==&(u64::from(u32::MAX)+7).to_le_bytes()));}
 #[test]fn truncated_attachment_does_not_finish_entry(){let mut z=Zip::new(io::Cursor::new(vec![]));assert!(z.add_reader("file",4,&mut &b"ab"[..]).is_err());}
}
