//! Native Windows notification center, independent of the client HWND.
//! A system toast is silent: the existing server-authorized audio path owns
//! the sound. XML is constructed solely from escaped display text.
use windows::{core::HSTRING,Data::Xml::Dom::XmlDocument,UI::Notifications::{ToastNotification,ToastNotificationManager,NotificationSetting}};
use crate::toast_shell::{APP_ID,URI_PREFIX};
pub const GROUP:&str="Hadal";
#[derive(Clone,Copy,Debug,Eq,PartialEq)]pub enum ResultKind{Shown,Disabled,Unavailable}
fn escape(s:&str)->String{let mut out=String::with_capacity(s.len());for c in s.chars(){match c{'&'=>out.push_str("&amp;"),'<'=>out.push_str("&lt;"),'>'=>out.push_str("&gt;"),'"'=>out.push_str("&quot;"),'\''=>out.push_str("&apos;"),c if !c.is_control()=>out.push(c),_=>{}}}out}
fn xml(token:&str,title:&str,body:&str,reply:bool)->String{
 let actions=if reply{format!("<actions><action content=\"Ответить\" activationType=\"protocol\" arguments=\"hadal-notice://reply/{token}\"/></actions>")}else{String::new()};
 format!("<toast activationType=\"protocol\" launch=\"{URI_PREFIX}{token}\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual>{actions}<audio silent=\"true\"/></toast>",escape(title),escape(body))
}
pub fn show(token:&str,title:&str,body:&str,suppress_popup:bool,reply:bool)->ResultKind{
 if crate::toast_shell::token(&format!("{URI_PREFIX}{token}")).is_none(){return ResultKind::Unavailable}
 let Ok(notifier)=ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))else{return ResultKind::Unavailable};
 match notifier.Setting(){Ok(NotificationSetting::Enabled)=>{},Ok(_)=>return ResultKind::Disabled,Err(_)=>return ResultKind::Unavailable}
 let result=(||->windows::core::Result<()>{
    let doc=XmlDocument::new()?;doc.LoadXml(&HSTRING::from(xml(token,title,body,reply)))?;
    let toast=ToastNotification::CreateToastNotification(&doc)?;
    toast.SetTag(&HSTRING::from(&token[..16]))?;toast.SetGroup(&HSTRING::from(GROUP))?;
    toast.SetSuppressPopup(suppress_popup)?;
    notifier.Show(&toast)
 })();if result.is_ok(){ResultKind::Shown}else{ResultKind::Unavailable}
}
pub fn remove(token:&str){if token.len()!=32{return}if let Ok(history)=ToastNotificationManager::History(){let _=history.RemoveGroupedTagWithId(&HSTRING::from(&token[..16]),&HSTRING::from(GROUP),&HSTRING::from(APP_ID));}}
/// Actual Windows Action Center tags (no XML or contents are read).
pub(crate) fn history_tags()->Option<std::collections::BTreeSet<String>>{
    let history=ToastNotificationManager::History().ok()?.GetHistoryWithId(&HSTRING::from(APP_ID)).ok()?;
    let count=history.Size().ok()?.min(1024);
    let mut tags=std::collections::BTreeSet::new();
    for i in 0..count{let row=history.GetAt(i).ok()?;if row.Group().ok()?.to_string_lossy()==GROUP{let tag=row.Tag().ok()?.to_string_lossy();if tag.len()==16&&tag.bytes().all(|b|b.is_ascii_hexdigit()){tags.insert(tag);}}}
    Some(tags)
}
pub fn clear(){if let Ok(history)=ToastNotificationManager::History(){let _=history.ClearWithId(&HSTRING::from(APP_ID));}}
#[test]fn xml_only_escaped_text_and_opaque_launch(){let s=xml("0123456789abcdef0123456789abcdef","<&","\"<action/>",false);assert!(s.contains("&lt;&amp;"));assert!(s.contains("&quot;&lt;action/&gt;"));assert!(!s.contains("<action/>"));assert!(s.contains("activationType=\"protocol\""));}
