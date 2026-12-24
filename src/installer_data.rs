//! Portable lexical guards and transaction-journal validation for the native
//! fresh installer. Release/ZIP validation remains in shared update_data.
use crate::update_data::{self,FILES,Version};
use serde_json::{json,Value};
use std::collections::BTreeMap;
pub const PREFIX:&str=".hadal-installer-";
pub const JOURNAL:&str=".hadal-installer-transaction.json";
pub fn lexical(input:&str)->Option<String>{
    let s=input.replace('/',"\\");let b=s.as_bytes();
    if !(4..=8192).contains(&b.len())||!b[0].is_ascii_alphabetic()||b.get(1..3)!=Some(b":\\"){return None}
    let mut output=format!("{}:\\",(b[0]as char).to_ascii_uppercase());
    for (i,p) in s.get(3..)?.split('\\').enumerate(){
        if p.is_empty()||p=="."||p==".."||p.ends_with(['.',' '])||p.chars().count()>255||p.chars().any(|c|c.is_control()||matches!(c,'<'|'>'|':'|'"'|'|'|'?'|'*'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')){return None}
        let base=p.split('.').next()?.trim().to_ascii_uppercase();
        if matches!(base.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$")||((base.starts_with("COM")||base.starts_with("LPT"))&&matches!(&base[3..],"0"|"1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"|"¹"|"²"|"³")){return None}
        if i>0{output.push('\\')}output.push_str(p);
    }
    Some(output)
}
pub fn inside(path:&str,root:&str)->bool{
    let p=path.to_lowercase();let r=root.trim_end_matches('\\').to_lowercase();p==r||p.strip_prefix(&r).is_some_and(|s|s.starts_with('\\'))
}
pub fn stage_name(name:&str)->bool{
    let Some(s)=name.strip_prefix(PREFIX)else{return false};let Some((pid,stamp))=s.split_once('-')else{return false};
    (1..=10).contains(&pid.len())&&(1..=24).contains(&stamp.len())&&pid.bytes().all(|b|b.is_ascii_digit())&&stamp.bytes().all(|b|b.is_ascii_digit())
}
pub fn update_stage_name(name:&str)->bool{let Some(s)=name.strip_prefix(".hadal-update-")else{return false};let Some((pid,stamp))=s.split_once('-')else{return false};(1..=10).contains(&pid.len())&&(1..=24).contains(&stamp.len())&&pid.bytes().all(|b|b.is_ascii_digit())&&stamp.bytes().all(|b|b.is_ascii_digit())}
pub fn digest_text(d:&[u8;32])->String{format!("sha256:{}",d.iter().map(|b|format!("{b:02x}")).collect::<String>())}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Journal{pub stage:String,pub version:Version,pub before:BTreeMap<&'static str,Option<[u8;32]>>,pub after:BTreeMap<&'static str,[u8;32]>}
impl Journal{
    pub fn encode(&self)->Vec<u8>{ serde_json::to_vec(&json!({"kind":"hadal-installer-transaction-v1","stage":self.stage,"version":self.version.tag(),"before":self.before.iter().map(|(k,v)|(*k,v.as_ref().map(digest_text))).collect::<BTreeMap<_,_>>(),"after":self.after.iter().map(|(k,v)|(*k,digest_text(v))).collect::<BTreeMap<_,_>>() })).unwrap_or_default() }
    pub fn parse(bytes:&[u8])->Option<Self>{
        if bytes.len()>16384{return None}let v:Value=serde_json::from_slice(bytes).ok()?;
        let o=v.as_object()?;if o.len()!=5||v["kind"]!="hadal-installer-transaction-v1"{return None}
        let stage=v["stage"].as_str()?.to_owned();if !stage_name(&stage)&&!update_stage_name(&stage){return None}let version=Version::parse_tag(v["version"].as_str()?)?;
        let a=v["before"].as_object()?;let b=v["after"].as_object()?;
        if a.len()!=FILES.len()||b.len()!=FILES.len(){return None}
        let mut before=BTreeMap::new();let mut after=BTreeMap::new();
        for name in FILES{let val=a.get(name)?;let previous=if val.is_null(){None}else{Some(update_data::parse_digest(val.as_str()?)?)};before.insert(name,previous);after.insert(name,update_data::parse_digest(b.get(name)?.as_str()?)?);}
        Some(Self{stage,version,before,after})
    }
}
/// A recovery only touches exact allowlisted files if the current bytes are
/// still either the original or the installed bytes from this transaction.
pub fn recoverable(before:Option<[u8;32]>,after:[u8;32],current:Option<[u8;32]>)->bool{current==before||current==Some(after)||current.is_none()}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn safe_local_paths(){assert_eq!(lexical(r"c:/Users/Example/AppData/Local/Programs/Hadal").unwrap(),r"C:\Users\Example\AppData\Local\Programs\Hadal");assert!(lexical(r"D:\Игры\Hadal").is_some());for bad in [r"C:\",r"C:Hadal",r"\\server\share\Hadal",r"\\?\C:\Hadal",r"C:\x\..\Hadal",r"C:\x\.\Hadal",r"C:\x\\Hadal",r"C:\x\Hadal ",r"C:\x\Hadal.",r"C:\x\NUL.exe",r"C:\x\COM1",r"C:\x\file:evil"]{assert!(lexical(bad).is_none(),"{bad}")};assert!(inside(r"c:\User\Hadal\profile",r"C:\User\Hadal"));assert!(!inside(r"C:\User\HadalBackup",r"C:\User\Hadal"));}
    fn fixture()->Journal{Journal{stage:".hadal-installer-12-123456".into(),version:Version([0,0,1,16]),before:FILES.into_iter().map(|n|(n,if n=="Hadal.exe"{Some([1;32])}else{None})).collect(),after:FILES.into_iter().map(|n|(n,[2;32])).collect()}}
    #[test]fn journal_exact_members_and_digests(){let j=fixture();assert_eq!(Journal::parse(&j.encode()),Some(j.clone()));let mut bad:Value=serde_json::from_slice(&j.encode()).unwrap();bad["stage"]=json!("../evil");assert!(Journal::parse(&serde_json::to_vec(&bad).unwrap()).is_none());let mut bad:Value=serde_json::from_slice(&j.encode()).unwrap();bad["before"]["../profile"]=Value::Null;assert!(Journal::parse(&serde_json::to_vec(&bad).unwrap()).is_none());let mut bad:Value=serde_json::from_slice(&j.encode()).unwrap();bad["after"]["Hadal.exe"]=json!("bad");assert!(Journal::parse(&serde_json::to_vec(&bad).unwrap()).is_none());}
    #[test]fn updater_journal_is_exact_and_recoverable_per_member(){let mut j=fixture();j.stage=".hadal-update-22-333".into();assert_eq!(Journal::parse(&j.encode()),Some(j.clone()));assert!(!update_stage_name(".hadal-update-1-abc"));assert!(!update_stage_name(".hadal-update-1-2-extra"));for n in FILES{assert!(recoverable(j.before[n],j.after[n],Some(j.after[n])));assert!(!recoverable(j.before[n],j.after[n],Some([99;32])));}}
    #[test]fn recovery_refuses_foreign_replacements(){assert!(recoverable(Some([1;32]),[2;32],Some([1;32])));assert!(recoverable(None,[2;32],Some([2;32])));assert!(!recoverable(None,[2;32],Some([3;32])));assert!(!recoverable(Some([1;32]),[2;32],Some([3;32])));}
}
