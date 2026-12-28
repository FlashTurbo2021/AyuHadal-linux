//! Portable strict ownership metadata and owned-name allowlists.
use crate::update_data::{FILES,Version,parse_digest};
use std::collections::BTreeMap;
pub const NAME:&str=".hadal-runtime-v1.json";
pub type Hashes=BTreeMap<&'static str,[u8;32]>;
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Ownership{pub version:Version,pub hashes:Hashes}
impl Ownership{
 pub fn encode(&self)->Vec<u8>{let map=self.hashes.iter().map(|(n,h)|(*n,format!("sha256:{}",h.iter().map(|b|format!("{b:02x}")).collect::<String>()))).collect::<BTreeMap<_,_>>();
  serde_json::to_vec(&serde_json::json!({"kind":"hadal-runtime-v1","version":self.version.tag(),"files":map})).unwrap_or_default()
 }
 pub fn decode(bytes:&[u8])->Option<Self>{if bytes.len()>8192{return None}let v:serde_json::Value=serde_json::from_slice(bytes).ok()?;
  if v.as_object()?.len()!=3||v["kind"]!="hadal-runtime-v1"{return None}let version=Version::parse_tag(v["version"].as_str()?)?;let m=v["files"].as_object()?;if m.len()!=FILES.len(){return None}
  let hashes=FILES.into_iter().map(|n|Some((n,parse_digest(m.get(n)?.as_str()?)?))).collect::<Option<Hashes>>()?;Some(Self{version,hashes})
 }
}

pub fn profile_id(s:&str)->bool{s.len()==32&&s.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase())}
pub fn target_record(s:&str)->bool{let Some((id,suffix))=s.split_once('.')else{return false};profile_id(id)&&matches!(suffix,"targets.dpapi"|"targets.resume.dpapi"|"targets.bot-history.dpapi"|"targets.mcp.dpapi"|"targets.snippets.dpapi"|"targets.local-extras.dpapi"|"targets.archive.dpapi"|"targets.file-tools.dpapi"|"targets.aux.dpapi"|"targets.aux-v2.dpapi"|"targets.aux-v3.dpapi"|"targets.aux-fence.dpapi"|"targets.unique-local.dpapi"|"targets.notice-center.dpapi")}
pub fn profile_record(s:&str)->bool{let Some((id,suffix))=s.split_once('.')else{return false};profile_id(id)&&matches!(suffix,"qr-proxy-restore.dpapi"|"background-notice.dpapi"|"live-cleanup.dpapi"|"secret-media-cleanup.dpapi"|"reader-cleanup-notice.dpapi")}
pub fn draft_dir(s:&str)->bool{s.strip_suffix(".targets.draft-blobs").is_some_and(profile_id)}
pub fn page_dir(s:&str)->bool{s.strip_suffix(".targets.aux-pages").is_some_and(profile_id)}
pub fn page_file(s:&str)->bool{s.strip_suffix(".page.dpapi").is_some_and(profile_id)}
pub fn draft_blob(s:&str)->bool{s.strip_suffix(".snapshot.dpapi").is_some_and(|h|h.len()==64&&h.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()))}
#[cfg(test)]mod tests{
 use super::*;
 fn example()->Ownership{Ownership{version:Version([0,0,1,18]),hashes:FILES.into_iter().enumerate().map(|(i,n)|(n,[i as u8;32])).collect()}}
 #[test]fn ownership_exact_version_and_members(){let r=example();assert_eq!(Ownership::decode(&r.encode()),Some(r.clone()));
  let mut v:serde_json::Value=serde_json::from_slice(&r.encode()).unwrap();v["files"]["foreign.exe"]=v["files"]["Hadal.exe"].take();
  assert!(Ownership::decode(&serde_json::to_vec(&v).unwrap()).is_none());
  let mut v:serde_json::Value=serde_json::from_slice(&r.encode()).unwrap();v["version"]=serde_json::json!("v0.0.1-build.18-rc");assert!(Ownership::decode(&serde_json::to_vec(&v).unwrap()).is_none());
  let mut v:serde_json::Value=serde_json::from_slice(&r.encode()).unwrap();v["files"]["tdjson.dll"]=serde_json::json!("sha256:invalid");assert!(Ownership::decode(&serde_json::to_vec(&v).unwrap()).is_none());
 }
 #[test]fn unknown_profile_and_target_names_are_not_deleted(){let id="0123456789abcdef0123456789abcdef";assert!(profile_id(id));for bad in ["../profile","0123456789ABCDEF0123456789abcdef","other",""]{assert!(!profile_id(bad))}
 assert!(target_record(&format!("{id}.targets.resume.dpapi")));assert!(target_record(&format!("{id}.targets.mcp.dpapi")));for suffix in ["snippets","local-extras","archive","file-tools","aux","aux-v2","aux-v3","aux-fence"]{assert!(target_record(&format!("{id}.targets.{suffix}.dpapi")))}assert!(profile_record(&format!("{id}.reader-cleanup-notice.dpapi")));assert!(profile_record(&format!("{id}.background-notice.dpapi")));assert!(draft_dir(&format!("{id}.targets.draft-blobs")));assert!(draft_blob(&format!("{}.snapshot.dpapi","ab".repeat(32))));assert!(!draft_blob("personal.snapshot.dpapi"));assert!(!target_record(&format!("{id}.other.dpapi")));assert!(!target_record(&format!("{id}.targets.dpapi.bak")));}
}
