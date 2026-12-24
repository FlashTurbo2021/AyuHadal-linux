//! Pinned TDLib shared-folder API validation, independent of Win32.
use serde_json::{Value,json};
use std::collections::BTreeSet;
fn number(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
pub fn invite_url(input:&str)->Option<String>{
    let s=input.trim();let slug=s.strip_prefix("https://t.me/addlist/").or_else(||s.strip_prefix("https://telegram.me/addlist/")).or_else(||s.strip_prefix("t.me/addlist/")).or_else(||s.strip_prefix("tg://addlist?slug="))?;
    if slug.is_empty()||slug.len()>256||!slug.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'-')){return None}
    Some(format!("https://t.me/addlist/{slug}"))
}
pub fn candidates(v:&Value)->Option<Vec<i64>>{
    let a=v.as_array()?;if a.len()>1000{return None}let mut seen=BTreeSet::new();let mut out=Vec::with_capacity(a.len());
    for id in a{let id=number(id);if id==0||id.unsigned_abs()>9_007_199_254_740_991||!seen.insert(id){return None}out.push(id)}Some(out)
}
pub fn permitted(selected:&[i64],allowed:&[i64])->bool{!selected.is_empty()&&selected.len()<=allowed.len()&&selected.iter().all(|id|allowed.contains(id))&&selected.iter().collect::<BTreeSet<_>>().len()==selected.len()}
pub fn shareable(folder:&Value)->bool{
    if folder["@type"]!="chatFolder"{return false}
    let explicit=candidates(&folder["pinned_chat_ids"]).is_some_and(|a|!a.is_empty())||candidates(&folder["included_chat_ids"]).is_some_and(|a|!a.is_empty());
    explicit&&candidates(&folder["excluded_chat_ids"]).is_some_and(|v|v.is_empty())&&["exclude_muted","exclude_read","exclude_archived","include_contacts","include_non_contacts","include_bots","include_groups","include_channels"].iter().all(|key|folder[*key]==false)
}
pub fn create(folder:i32,name:&str,selected:&[i64],allowed:&[i64],edit:Option<&str>)->Option<Value>{
    if folder<=0||name.chars().count()>32||name.chars().any(|c|c.is_control())||!permitted(selected,allowed){return None}
    let mut q=json!({"@type":if edit.is_some(){"editChatFolderInviteLink"}else{"createChatFolderInviteLink"},"chat_folder_id":folder,"name":name,"chat_ids":selected});
    if let Some(link)=edit{q["invite_link"]=json!(invite_url(link)?);}Some(q)
}
pub fn join(link:&str,selected:&[i64],missing:&[i64])->Option<Value>{
    if !permitted(selected,missing){return None}Some(json!({"@type":"addChatFolderByInviteLink","invite_link":invite_url(link)?,"chat_ids":selected}))
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn strict_invites_and_subset(){let link="https://t.me/addlist/abc-123";assert_eq!(invite_url("tg://addlist?slug=abc-123").as_deref(),Some(link));for bad in ["https://evil.example/addlist/abc","https://t.me.evil.example/addlist/abc","tg://addlist?slug=a&x=1","https://t.me/addlist/a/b"]{assert!(invite_url(bad).is_none());}
        let eligible=candidates(&json!([11,-20,30])).unwrap();assert!(create(7,"test",&[-20,11],&eligible,None).is_some());assert!(create(7,"test",&[-20,40],&eligible,None).is_none());assert!(join(link,&[11,11],&eligible).is_none());assert_eq!(join(link,&[-20,11],&eligible).unwrap()["chat_ids"],json!([-20,11]));assert!(candidates(&json!([1,1])).is_none());}
}
