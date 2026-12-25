//! Canonical signed release data. GitHub digest is transport integrity only.
use crate::update_data::{Version,Release,FILES,parse_digest,MAX_PACKAGE};
use std::collections::BTreeMap;
pub const MANIFEST:&str="Hadal-update-Windows-x64.manifest";
pub const SIGNATURE:&str="Hadal-update-Windows-x64.sig";
pub const MAX_MANIFEST:u64=8192;
pub const SIG_BYTES:u64=384;
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Manifest{pub release:Release,pub commit:String,pub installer_size:u64,pub installer_digest:[u8;32],pub files:BTreeMap<&'static str,[u8;32]>,pub sizes:BTreeMap<&'static str,u64>}
fn bounded(s:&str)->Option<u64>{let n=s.parse::<u64>().ok()?;(n>0&&n<=MAX_PACKAGE&&s==n.to_string()).then_some(n)}
impl Manifest{
 pub fn matches_member(&self,name:&str,size:u64,digest:[u8;32])->bool{
  self.sizes.get(name)==Some(&size)&&self.files.get(name)==Some(&digest)
 }
 pub fn parse(bytes:&[u8])->Option<Self>{
  if bytes.len()as u64>MAX_MANIFEST{return None}
  let mut l=std::str::from_utf8(bytes).ok()?.strip_suffix('\n')?.split('\n');
  if l.next()? != "Hadal release manifest v1"||l.next()? != "repository=kpaakeh/Hadal"||l.next()? != "target=windows-x86_64"{return None}
  let version=Version::parse_tag(l.next()?.strip_prefix("version=")?)?;
  let commit=l.next()?.strip_prefix("commit=")?.to_owned();
  if commit.len()!=40||!commit.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)){return None}
  let size=bounded(l.next()?.strip_prefix("size=")?)?;
  let digest=parse_digest(l.next()?.strip_prefix("package=")?)?;
  let (n,d)=l.next()?.strip_prefix("installer=")?.split_once(',')?;let installer_size=bounded(n)?;let installer_digest=parse_digest(d)?;
  let mut files=BTreeMap::new();let mut sizes=BTreeMap::new();
  for name in FILES{let (n,h)=l.next()?.split_once('=')?;if n!=name{return None}let (length,d)=h.split_once(',')?;sizes.insert(name,bounded(length)?);files.insert(name,parse_digest(d)?);}
  if l.next().is_some()||sizes.values().sum::<u64>()>size{return None}
  Some(Self{release:Release{version,digest,size},commit,installer_size,installer_digest,files,sizes})
 }
}
#[cfg(test)]mod tests{
 use super::*;fn fixture()->String{let h=format!("sha256:{}","ab".repeat(32));let mut s=format!("Hadal release manifest v1\nrepository=kpaakeh/Hadal\ntarget=windows-x86_64\nversion=v0.0.1-build.19\ncommit={}\nsize=123\npackage={h}\ninstaller=123,{h}\n","12".repeat(20));for n in FILES{s+=&format!("{n}=10,{h}\n")}s}
 #[test]fn reuse_requires_signed_name_size_and_sha(){let m=Manifest::parse(fixture().as_bytes()).unwrap();assert!(m.matches_member("tdjson.dll",10,[0xab;32]));assert!(!m.matches_member("tdjson.dll",11,[0xab;32]));assert!(!m.matches_member("tdjson.dll",10,[0xac;32]));assert!(!m.matches_member("other.dll",10,[0xab;32]));}
 #[test]fn exact_canonical_manifest(){let s=fixture();assert_eq!(Manifest::parse(s.as_bytes()).unwrap().files.len(),8);for bad in [s.replace("size=123","size=0123"),s.replace("windows-x86_64","linux-x86_64"),s.replace("tdjson.dll","unknown.dll"),s.replace("\n","\r\n"),s.clone()+"extra\n"]{assert!(Manifest::parse(bad.as_bytes()).is_none());}}
}
