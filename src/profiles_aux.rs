//! Streamed DPAPI auxiliary envelope. Every block and the final record are
//! authenticated by DPAPI bound to the existing profile/account context, a
//! random per-write nonce, ordinal and record kind. No plaintext on disk.
//! Previous monolithic DPAPI envelopes remain readable. Replace atomically.
use super::*;
use std::io;
const MAGIC:&[u8;12]=b"HADAL-AUX2\r\n";
const CHUNK:usize=4*1024*1024;
const EXTRA:usize=64*1024;
const MAX_RECORDS:usize=AUX_MAX_BYTES.div_ceil(CHUNK)+1;
const MAX_DISK:usize=AUX_MAX_BYTES+MAX_RECORDS*(EXTRA+5)+MAGIC.len()+16;
fn invalid()->io::Error{io::Error::new(ErrorKind::InvalidData,"Invalid auxiliary DPAPI envelope")}
fn bound()->io::Error{io::Error::new(ErrorKind::InvalidData,"Auxiliary data exceeds its size limit")}
fn context(base:&str,nonce:&[u8;16],ordinal:u64,kind:u8)->String{
    format!("{base}/stream-v2/{:032x}/{ordinal}/{kind}",u128::from_be_bytes(*nonce))
}
struct Encoder<'a,W:Write>{out:W,base:&'a str,nonce:[u8;16],ordinal:u64,written:usize,buf:Vec<u8>}
impl<'a,W:Write> Encoder<'a,W>{
 fn new(mut out:W,base:&'a str)->io::Result<Self>{let mut nonce=[0u8;16];random(&mut nonce).map_err(io::Error::other)?;out.write_all(MAGIC)?;out.write_all(&nonce)?;let mut buf=Vec::new();buf.try_reserve_exact(CHUNK).map_err(io::Error::other)?;Ok(Self{out,base,nonce,ordinal:0,written:0,buf})}
 fn record(&mut self,kind:u8,data:&[u8])->io::Result<()>{let encrypted=dpapi(data,&context(self.base,&self.nonce,self.ordinal,kind),true).map_err(io::Error::other)?;let n=encrypted.bytes().len();if n==0||n>data.len().saturating_add(EXTRA){return Err(invalid())}self.out.write_all(&[kind])?;self.out.write_all(&(n as u32).to_le_bytes())?;self.out.write_all(encrypted.bytes())}
 fn flush_block(&mut self)->io::Result<()>{if self.buf.is_empty(){return Ok(())}let mut b=std::mem::take(&mut self.buf);let n=b.len();let result=self.record(1,&b);wipe(&mut b);b.clear();self.buf=b;result?;self.ordinal+=1;self.written+=n;Ok(())}
 fn finish(mut self)->io::Result<()>{self.flush_block()?;let mut end=[0u8;16];end[..8].copy_from_slice(&self.ordinal.to_le_bytes());end[8..].copy_from_slice(&(self.written as u64).to_le_bytes());self.record(0,&end)?;self.out.flush()}
}
impl<W:Write> Drop for Encoder<'_,W>{fn drop(&mut self){wipe(&mut self.buf);}}
impl<W:Write> Write for Encoder<'_,W>{
 fn write(&mut self,mut data:&[u8])->io::Result<usize>{let n=data.len();if self.written.checked_add(self.buf.len()).and_then(|x|x.checked_add(n)).is_none_or(|x|x>AUX_MAX_BYTES){return Err(bound())}while !data.is_empty(){let take=(CHUNK-self.buf.len()).min(data.len());self.buf.extend_from_slice(&data[..take]);data=&data[take..];if self.buf.len()==CHUNK{self.flush_block()?;}}Ok(n)}
 fn flush(&mut self)->io::Result<()>{self.out.flush()}
}
struct Decoder<R:Read>{input:R,base:String,nonce:[u8;16],ordinal:u64,total:usize,short:bool,done:bool,plain:Option<ProtectedBuffer>,pos:usize,cipher:Vec<u8>}
impl<R:Read> Decoder<R>{
 fn new(mut input:R,base:&str)->io::Result<Self>{let mut nonce=[0u8;16];input.read_exact(&mut nonce)?;Ok(Self{input,base:base.to_owned(),nonce,ordinal:0,total:0,short:false,done:false,plain:None,pos:0,cipher:vec![]})}
 #[cold]
 fn next(&mut self)->io::Result<()>{
    self.plain.take();self.pos=0;let mut h=[0u8;5];self.input.read_exact(&mut h)?;let kind=h[0];let len=u32::from_le_bytes(h[1..].try_into().unwrap())as usize;
    if kind>1||len==0||len>CHUNK+EXTRA||self.ordinal as usize>=MAX_RECORDS{return Err(invalid())}
    if len>self.cipher.capacity(){self.cipher.try_reserve_exact(len-self.cipher.len()).map_err(io::Error::other)?;}self.cipher.resize(len,0);self.input.read_exact(&mut self.cipher)?;let plain=dpapi(&self.cipher,&context(&self.base,&self.nonce,self.ordinal,kind),false).map_err(io::Error::other)?;let n=plain.bytes().len();
    if kind==0{let b=plain.bytes();if n!=16||u64::from_le_bytes(b[..8].try_into().unwrap())!=self.ordinal||u64::from_le_bytes(b[8..].try_into().unwrap())!=self.total as u64{return Err(invalid())}let mut trailing=[0u8;1];if self.input.read(&mut trailing)?!=0{return Err(invalid())}self.done=true;return Ok(())}
    if self.short||n==0||n>CHUNK||self.total.checked_add(n).is_none_or(|v|v>AUX_MAX_BYTES){return Err(invalid())}
    self.short=n<CHUNK;self.total+=n;self.ordinal+=1;self.plain=Some(plain);Ok(())
 }
}
impl<R:Read> Read for Decoder<R>{
 #[inline]
 fn read(&mut self,dst:&mut [u8])->io::Result<usize>{
    if dst.is_empty() || self.done{return Ok(0)}
    if self.plain.as_ref().is_none_or(|b|self.pos==b.bytes().len()){self.next()?;}
    if self.done{return Ok(0)}
    let b=self.plain.as_ref().ok_or_else(invalid)?.bytes();
    // serde_json reads single bytes on the hot path. Keep the existing DPAPI
    // block as the only read buffer and never allocate a second archive.
    if dst.len()==1 {
        dst[0]=b[self.pos];
        self.pos+=1;
        return Ok(1)
    }
    let n=(b.len()-self.pos).min(dst.len());
    dst[..n].copy_from_slice(&b[self.pos..self.pos+n]);
    self.pos+=n;
    Ok(n)
 }
}
pub(super) fn write_file(path:&Path,base:&str,write:impl FnOnce(&mut dyn Write)->io::Result<()>)->Result<()>{publish_with(path,|file|{let mut writer=Encoder::new(file,base)?;write(&mut writer)?;writer.finish()})}
pub(super) fn read_file(path:&Path,base:&str)->Result<Value>{
 let mut file=OpenOptions::new().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).map_err(|_|PROFILE_ERROR)?;let meta=file.metadata().map_err(|_|PROFILE_ERROR)?;
 if !meta.is_file()||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0||meta.len()>MAX_DISK as u64{return Err(PROFILE_ERROR.into())}
 let mut magic=[0u8;MAGIC.len()];file.read_exact(&mut magic).map_err(|_|PROFILE_ERROR)?;
 if &magic==MAGIC{let mut decoder=Decoder::new(file,base).map_err(|_|PROFILE_ERROR)?;let value=serde_json::from_reader(&mut decoder).map_err(|_|PROFILE_ERROR)?;if !decoder.done{return Err(PROFILE_ERROR.into())}return Ok(value)}
 // The old format uses exactly the same profile/account DPAPI context.
 if meta.len()>(AUX_MAX_BYTES+EXTRA)as u64{return Err(PROFILE_ERROR.into())}let mut b=Vec::with_capacity(meta.len()as usize);b.extend_from_slice(&magic);file.take((AUX_MAX_BYTES+EXTRA-magic.len()+1)as u64).read_to_end(&mut b).map_err(|_|PROFILE_ERROR)?;if b.len()>AUX_MAX_BYTES+EXTRA{return Err(PROFILE_ERROR.into())}let d=dpapi(&b,base,false)?;if d.bytes().len()>AUX_MAX_BYTES{return Err(PROFILE_ERROR.into())}serde_json::from_slice(d.bytes()).map_err(|_|PROFILE_ERROR.into())
}
#[cfg(test)]mod tests{
 use super::*;
 fn work()->PathBuf{let dir=std::env::temp_dir().join(format!("Hadal-aux-stream-{}",nonce().unwrap()));fs::create_dir(&dir).unwrap();dir}
 #[test]fn streamed_dpapi_roundtrip_legacy_migration_and_tamper(){
  let dir=work();let p=dir.join("case.aux.dpapi");let base="Hadal/test/aux-stream/v1";let v=json!({"payload":"xyz".repeat(CHUNK)});let old=serde_json::to_vec(&v).unwrap();let encrypted=dpapi(&old,base,true).unwrap();publish(&p,encrypted.bytes()).unwrap();assert_eq!(read_file(&p,base).unwrap(),v);
  write_file(&p,base,|w|serde_json::to_writer(w,&v).map_err(io::Error::other)).unwrap();assert_eq!(read_file(&p,base).unwrap(),v);assert!(read_file(&p,"other-account").is_err());let good=fs::read(&p).unwrap();assert!(good.starts_with(MAGIC));
  // Corruption, replacement of block, truncation and trailing bytes are all rejected.
  for mut bad in [good[..good.len()-1].to_vec(),{let mut b=good.clone();b.push(8);b},{let mut b=good.clone();b[MAGIC.len()+16+5+50]^=1;b},{let mut b=good.clone();b[MAGIC.len()]^=1;b}]{fs::write(&p,&bad).unwrap();assert!(read_file(&p,base).is_err());bad.clear();}
  fs::write(&p,&good).unwrap();let pre=fs::read(&p).unwrap();assert!(write_file(&p,base,|w|{w.write_all(b"{broken")?;Err(io::Error::other("injected write failure"))}).is_err());assert_eq!(fs::read(&p).unwrap(),pre);assert_eq!(read_file(&p,base).unwrap(),v);
  fs::remove_dir_all(dir).unwrap();
 }
 #[test]fn streaming_encoder_buffer_bounded_and_footer_exact(){let dir=work();let path=dir.join("raw.aux.dpapi");let ctx="Hadal/test/chunk-bound";let n=CHUNK*3+17;let mut data=vec![b'x';n];data[0]=b'[';write_file(&path,ctx,|w|w.write_all(&data)).unwrap();let mut file=File::open(&path).unwrap();let mut magic=[0u8;MAGIC.len()];file.read_exact(&mut magic).unwrap();assert_eq!(&magic,MAGIC);let mut d=Decoder::new(file,ctx).unwrap();let mut buf=[0u8;8192];let mut bytes=0;loop{let k=d.read(&mut buf).unwrap();if k==0{break}assert_eq!(&buf[..k],&data[bytes..bytes+k]);bytes+=k;assert!(d.cipher.capacity()<=CHUNK+EXTRA);assert!(d.plain.as_ref().unwrap().bytes().len()<=CHUNK);}assert!(d.done);assert_eq!(bytes,n);fs::remove_dir_all(dir).unwrap();}
 fn workload(w:&mut impl Write)->io::Result<()> {let block=[b'x';65536];w.write_all(b"{\"payload\":\"")?;for _ in 0..(42*1024*1024/block.len()){w.write_all(&block)?;}w.write_all(b"\"}")}
 fn memory_checkpoint(legacy:bool){let dir=work();let path=dir.join("measurement.aux.dpapi");let base="Hadal/test/aux-memory";let start=crate::model::memory_test_snapshot();let timer=std::time::Instant::now();let inside;
  if legacy{let mut b=Vec::with_capacity(42*1024*1024+64);workload(&mut b).unwrap();let enc=dpapi(&b,base,true).unwrap();inside=crate::model::memory_test_snapshot();publish(&path,enc.bytes()).unwrap();std::thread::sleep(std::time::Duration::from_millis(150));wipe(&mut b);drop(enc);}
  else{write_file(&path,base,|out|workload(&mut &mut *out)).unwrap();inside=crate::model::memory_test_snapshot();std::thread::sleep(std::time::Duration::from_millis(150));}
  let end=crate::model::memory_test_snapshot();let file_bytes=fs::metadata(&path).unwrap().len();eprintln!("aux_checkpoint legacy={legacy} file_bytes={file_bytes} base_private={} active_private={} after_private={} peak_commit={} ws={} elapsed_ms={}",start.1,inside.1,end.1,end.2,end.0,timer.elapsed().as_millis());assert!(file_bytes>42*1024*1024);fs::remove_dir_all(dir).unwrap();
 }
 #[test]fn aux_memory_monolithic_reference(){memory_checkpoint(true)}
 #[test]fn aux_memory_streamed(){memory_checkpoint(false)}

 #[test]fn versioned_migration_keeps_original_if_old_client_writes_again(){
  let root=work();let status=std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact","profiles::aux_stream::tests::versioned_migration_child","--nocapture"]).env("LOCALAPPDATA",&root).env("HADAL_TEST_AUX_VERSION_ROOT",&root).status().unwrap();assert!(status.success());assert!(root.join("Hadal").exists());fs::remove_dir_all(root).unwrap();
 }
 #[test]fn versioned_migration_child(){
  let Some(root)=std::env::var_os("HADAL_TEST_AUX_VERSION_ROOT")else{return};let root=PathBuf::from(root);assert_eq!(std::env::var_os("LOCALAPPDATA"),Some(root.clone().into_os_string()));assert!(root.parent()==Some(std::env::temp_dir().as_path())&&root.file_name().and_then(|n|n.to_str()).is_some_and(|n|n.starts_with("Hadal-aux-stream-")));
  let p=create("Synthetic aux version",false).unwrap();let me=42;let data=json!({"dev_archive":{"scope":"all_ordinary","deleted":true,"rows":[{"chat":5,"id":7,"kind":"delete","date":100,"previous":"before","media":{"preview":crate::calls_data::b64_encode(include_bytes!("../fixtures/archive-original.png"))}}]},"file_tools":{}});
  resume_section(&p,me,"aux",AUX_MAX_BYTES,Some(&data)).unwrap();let before=aux_location(&p,me).unwrap();assert!(before.legacy_exists&&!before.current_exists);assert_eq!(resume_aux(&p,me,None).unwrap(),data);
  assert!(resume_aux_stream(&p,me,|w|{w.write_all(b"{broken")?;Err(io::Error::other("injected migration failure"))}).is_err());let migrated=aux_location(&p,me).unwrap();assert!(migrated.current_exists&&!migrated.legacy_exists);assert_eq!(resume_aux(&p,me,None).unwrap(),data);
  resume_aux(&p,me,Some(&data)).unwrap();assert_eq!(resume_aux(&p,me,None).unwrap(),data);let good=fs::read(&migrated.current).unwrap();assert!(good.starts_with(MAGIC));
  // Simulate the old reader's fail-closed rewrite, at the exact legacy pathname.
  resume_section(&p,me,"aux",AUX_MAX_BYTES,Some(&json!({"dev_archive":{"rows":[]}}))).unwrap();let old=fs::read(&migrated.legacy).unwrap();assert_eq!(resume_aux(&p,me,None).unwrap_err(),AUX_VERSION_CONFLICT);assert_eq!(resume_aux(&p,me,Some(&json!({}))).unwrap_err(),AUX_VERSION_CONFLICT);assert_eq!(fs::read(&migrated.current).unwrap(),good);assert_eq!(fs::read(&migrated.legacy).unwrap(),old);
 }
 fn cold_fixture()->Value{let image=crate::calls_data::b64_encode(include_bytes!("../fixtures/archive-original.png"));let rows=(1..=112).map(|id|json!({"kind":"delete","chat":7,"id":id,"date":1700000000+id,"topic":{"forum_topic_id":3},"previous":format!("message {id}"),"media":{"kind":"photo","preview":image,"preview_rank":2,"width":384,"height":256}})).collect::<Vec<_>>();json!({"dev_archive":{"scope":"all_ordinary","deleted":true,"edited":false,"rows":rows,"candidates":[]},"file_tools":{}})}
 #[test]fn archive_cold_load_both_envelopes_in_fresh_processes(){
  let root=work();let base="Hadal/test/cold-load";let legacy=root.join("legacy.dpapi");let streamed=root.join("streamed.dpapi");let fixture=cold_fixture();let mut b=serde_json::to_vec(&fixture).unwrap();assert!((41*1024*1024..44*1024*1024).contains(&b.len()));let enc=dpapi(&b,base,true).unwrap();publish(&legacy,enc.bytes()).unwrap();wipe(&mut b);drop(b);drop(enc);write_file(&streamed,base,|out|serde_json::to_writer(out,&fixture).map_err(io::Error::other)).unwrap();drop(fixture);
  for name in ["legacy.dpapi","streamed.dpapi"]{let child=std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact","profiles::aux_stream::tests::archive_cold_load_child","--nocapture"]).env("HADAL_TEST_AUX_COLD_ROOT",&root).env("HADAL_TEST_AUX_COLD_NAME",name).output().unwrap();eprintln!("{}",String::from_utf8_lossy(&child.stderr));assert!(child.status.success(),"{}",String::from_utf8_lossy(&child.stdout));}fs::remove_dir_all(root).unwrap();
 }
 #[test]fn archive_cold_load_child(){
  let Some(root)=std::env::var_os("HADAL_TEST_AUX_COLD_ROOT")else{return};let root=PathBuf::from(root);assert!(root.parent()==Some(std::env::temp_dir().as_path())&&root.file_name().and_then(|n|n.to_str()).is_some_and(|n|n.starts_with("Hadal-aux-stream-")));let name=std::env::var("HADAL_TEST_AUX_COLD_NAME").unwrap();assert!(matches!(name.as_str(),"legacy.dpapi"|"streamed.dpapi"));let start=crate::model::memory_test_snapshot();let timer=std::time::Instant::now();let mut v=read_file(&root.join(&name),"Hadal/test/cold-load").unwrap();let decoded=crate::model::memory_test_snapshot();let decode_ms=timer.elapsed().as_millis();let archive=crate::dev_archive::State::load_owned(std::mem::take(&mut v["dev_archive"]));drop(v);let packed=crate::model::memory_test_snapshot();eprintln!("cold_load {name}: baseline_private={} parsed_private={} parsed_peak={} settled_private={} final_peak={} decode_ms={} materialize_ms={}",start.1,decoded.1,decoded.2,packed.1,packed.2,decode_ms,timer.elapsed().as_millis().saturating_sub(decode_ms));
  // Check byte-exact image data and the original message IDs, dates, topic and order after measuring.
  let expected=cold_fixture();assert_eq!(archive.packet(),expected["dev_archive"]);
 }
}
