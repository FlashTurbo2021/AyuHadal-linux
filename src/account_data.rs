//! TDLib account-management payloads and native QR code matrix. Pinned schema:
//! ba53e6aefe05047ca11c476bfad519c5d580e7d5, td/generate/scheme/td_api.tl.
use serde_json::{json,Value};
#[allow(dead_code,unused_parens,deprecated)]
#[path="../vendor/qrcodegen/src/lib.rs"]
mod qrcodegen;

/// One explicit selection, consumed only on the next WaitPhoneNumber for a
/// newly created profile. Existing sessions keep their own authorization flow.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SignIn { Phone, Qr, Proxy, Bot }

/// Mirror the syntax of the create-only Windows credential store. Checking
/// both fields independently lets the dialog keep a previously valid value.
pub fn valid_api_id(id: &str) -> bool {
    let id = id.trim();
    !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit()) && id.parse::<i32>().is_ok()
}

pub fn valid_api_hash(hash: &str) -> bool {
    let hash = hash.trim();
    hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Local names are for display. Compare a normalized key, keep the user's
/// spelling for the editor and never infer identity from it for requests.
pub fn profile_key(name: &str) -> String {
    let mut key = String::with_capacity(name.len());
    for word in name.split_whitespace() {
        if !key.is_empty() { key.push(' '); }
        key.extend(word.chars().flat_map(char::to_lowercase));
    }
    key
}

pub fn valid_profile_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && name.chars().count() <= 64 &&
        !name.chars().any(|c| c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

#[cfg(test)]
mod sign_in_tests {
    use super::*;
    #[test]
    fn individual_fields_reject_malformed_or_overlong_input() {
        for id in ["", "0", "01", "-1", "+1", "1.2", "1 2", "2147483648", "１２"] {
            assert!(!valid_api_id(id));
        }
        assert!(valid_api_id(" 2147483647 "));
        let value = "aB09".repeat(8);
        assert!(valid_api_hash(&value));
        assert!(!valid_api_hash(&value[..31]));
        assert!(!valid_api_hash(&(value + "0")));
        assert!(!valid_api_hash(&"z".repeat(32)));
    }
    #[test]
    fn profile_key_ignores_case_and_extra_spaces() {
        assert_eq!(profile_key("  ТЕст\u{a0}  ПРОфиль "), profile_key("Тест профиль"));
        assert_ne!(profile_key("Тест"), profile_key("Тест 2"));
        assert!(!valid_profile_name("   "));
        assert!(!valid_profile_name("А\u{202e}Б"));
        assert!(valid_profile_name(&"😀".repeat(64)));
        assert!(!valid_profile_name(&"я".repeat(65)));
    }
}

pub struct QrMatrix { pub size:i32, modules:Vec<bool> }
impl QrMatrix {
    pub fn from_channel_link(link:&str)->Option<Self>{
        let name=link.strip_prefix("https://t.me/")?;
        if name.is_empty()||name.len()>64||!name.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'){return None}
        Self::encode(link)
    }
    fn encode(link:&str)->Option<Self>{
        let qr=qrcodegen::QrCode::encode_text(link,qrcodegen::QrCodeEcc::Medium).ok()?;
        let size=qr.size();let mut modules=Vec::with_capacity((size*size)as usize);
        for y in 0..size{for x in 0..size{modules.push(qr.get_module(x,y));}}
        Some(Self{size,modules})
    }
    pub fn from_login_link(link:&str)->Option<Self>{
        let token=link.strip_prefix("tg://login?token=")?;
        let bare=token.trim_end_matches('=');
        if bare.len()<16||token.len()>512||token.len()-bare.len()>2||!bare.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_'){return None}
        Self::encode(link)
    }
    pub fn dark(&self,x:i32,y:i32)->bool{
        x>=0&&y>=0&&x<self.size&&y<self.size&&self.modules[(y*self.size+x)as usize]
    }
}
impl Drop for QrMatrix { fn drop(&mut self){for p in &mut self.modules{unsafe{std::ptr::write_volatile(p,false);}}} }

pub fn endpoint(server:&str, port:&str)->Option<u16>{
    // Raw IPv4/IPv6 or DNS host, never a URL, userinfo, path or embedded NUL.
    let host=server.trim();let valid_ip=host.parse::<std::net::IpAddr>().is_ok();
    let valid_dns=host.len()<=253&&!host.is_empty()&&host.trim_end_matches('.').split('.').all(|label|
        !label.is_empty()&&label.len()<=63&&!label.starts_with('-')&&!label.ends_with('-')&&label.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'));
    if !(valid_ip||valid_dns){return None}let p=port.trim().parse::<u16>().ok()?;(p!=0).then_some(p)
}
pub fn proxy_kind(v:&Value)->Option<&'static str>{match v["type"]["@type"].as_str()?{
    "proxyTypeSocks5"=>Some("SOCKS5"),"proxyTypeHttp" if v["type"]["http_only"]!=true=>Some("HTTP CONNECT"),"proxyTypeMtproto"=>Some("MTProto"),
    _=>None, // Never implement proxyTypeWeb: WebView is reserved for Mini Apps.
}}
pub fn valid_secret(secret:&str)->bool{
    !secret.is_empty()&&secret.len()<=512&&secret.len()%2==0&&secret.bytes().all(|b|b.is_ascii_hexdigit())&&
        (secret.len()==32 || (secret.len()==34&&secret.starts_with("dd")) || (secret.len()>34&&secret.starts_with("ee")))
}
pub fn proxy_request(server:&str,port:u16,kind:Value)->Option<Value>{
    endpoint(server,&port.to_string())?;
    let mut proxy=json!({"@type":"proxy","server":server.trim(),"port":port});proxy["type"]=kind;proxy_kind(&proxy)?;Some(proxy)
}
pub fn session_id(session:&Value)->Option<String>{
    // int64 is serialized as a decimal string by TDLib. Don't lose precision.
    let id=session["id"].as_i64().or_else(||session["id"].as_str()?.parse::<i64>().ok())?;
    (id!=0).then(||id.to_string())
}
pub fn revoke_request(session:&Value)->Option<Value>{
    if session["is_current"]!=false{return None}
    Some(json!({"@type":"terminateSession","session_id":session_id(session)?}))
}
pub fn is_private_request(v:&Value)->bool{
    matches!(v["@extra"]["op"].as_str(),Some("secret_chat"|"mcp_send"|"miniapp_phone"|"miniapp_download"|"miniapp_custom"))||v["@extra"]=="auth"||v["payload"]["@type"]=="callbackQueryPayloadDataWithPassword"||
        matches!(v["@type"].as_str(),Some("addProxy"|"editProxy"|"pingProxy"|"testProxy"|"sendCallSignalingData"|"joinVideoChat"|"joinLiveStory"|"createGroupCall"|"joinGroupCall"|"getGroupCallParticipants"|"setPassword"|"setRecoveryEmailAddress"|"checkRecoveryEmailAddressCode"|"getRecoveryEmailAddress"|"recoverPassword"|"checkPasswordRecoveryCode"|"recoverAuthenticationPassword"|"checkAuthenticationPasswordRecoveryCode"))
}
pub fn label(v:&Value,max:usize)->String{v.as_str().unwrap_or_default().chars().filter(|c|!c.is_control()).take(max).collect()}
pub fn connection_label(name:&str)->&'static str{match name{
    "connectionStateWaitingForNetwork"=>"Нет сети",
    "connectionStateConnectingToProxy"=>"Прокси…",
    "connectionStateConnecting"=>"Подключение",
    "connectionStateUpdating"=>"Синхр. …",
    "connectionStateReady"=>"В сети",
    _=>"Подключение…",
}}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn qr_only_telegram_login_token(){let q=QrMatrix::from_login_link("tg://login?token=ABCD1234567_abcd-XYZ").unwrap();assert!(q.size>=21&&q.dark(0,0));assert!(!q.dark(-1,0));for s in ["https://example.com","tg://login?token=abc","tg://login?token=ABCD1234567_abcd&x=1","tg://login?token=AAAAAAAAAAAAAAAA==="]{assert!(QrMatrix::from_login_link(s).is_none());}}
    #[test]fn official_proxy_shape_and_bad_hosts(){let p=proxy_request("example.org",1080,json!({"@type":"proxyTypeSocks5","username":"","password":""})).unwrap();assert_eq!(p["port"],1080);assert!(proxy_kind(&p).is_some());assert!(proxy_request("example.org",443,json!({"@type":"proxyTypeWeb","path":"","secret":""})).is_none());for host in ["https://example.org","user@host","host/path","-host","host:88","host..org"]{assert!(endpoint(host,"1080").is_none());}assert!(endpoint("::1","65535").is_some());for p in ["0","65536","-1"]{assert!(endpoint("example.org",p).is_none());}}
    #[test]fn mtproto_secret_rules(){let raw="AB".repeat(16);assert!(valid_secret(&raw));assert!(valid_secret(&format!("dd{raw}")));assert!(valid_secret(&format!("ee{raw}abcdef")));assert!(!valid_secret("token"));}
    #[test]fn selected_noncurrent_session_revoke_only(){let v=json!({"id":"9223372036854775807","is_current":false});assert_eq!(revoke_request(&v).unwrap()["session_id"],"9223372036854775807");assert!(revoke_request(&json!({"id":"1","is_current":true})).is_none());assert!(revoke_request(&json!({"id":"1"})).is_none());}
    #[test]fn conference_invite_and_signaling_request_privacy(){for ty in ["createGroupCall","joinGroupCall","getGroupCallParticipants"]{assert!(is_private_request(&json!({"@type":ty})));}assert!(!is_private_request(&json!({"@type":"getGroupCall"})));}
    #[test]fn proxy_secret_wipe_classification(){for ty in ["addProxy","editProxy","pingProxy","testProxy"]{assert!(is_private_request(&json!({"@type":ty})));}assert!(!is_private_request(&json!({"@type":"getActiveSessions"})));}
}

pub fn email_valid(email:&str)->bool{
    email.len()<=254&&!email.chars().any(|c|c.is_whitespace()||c.is_control())&&email.split_once('@').is_some_and(|(local,host)|!local.is_empty()&&local.len()<=64&&!host.contains('@')&&host.contains('.')&&host.split('.').all(|part|!part.is_empty()&&part.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-')))
}
pub fn password_change(old:&str,new:&str,hint:&str,email:Option<&str>)->Value{
    json!({"@type":"setPassword","old_password":old,"new_password":new,"new_hint":hint,"set_recovery_email_address":email.is_some(),"new_recovery_email_address":email.unwrap_or("")})
}
#[cfg(test)]mod security_tests{
    use super::*;
    #[test]fn password_shape_and_privacy(){let r=password_change("a","b","hint",None);assert_eq!(r["set_recovery_email_address"],false);assert!(is_private_request(&r));let r=password_change("a","b","hint",Some("x@example.org"));assert_eq!(r["set_recovery_email_address"],true);assert!(is_private_request(&r));}
    #[test]fn validates_email(){for good in ["abc@example.org","a+b@sub.example.net"]{assert!(email_valid(good));}for bad in ["a@b","@example.org","a@x..com","a@@x.org"," a@example.org","a@x\n.org"]{assert!(!email_valid(bad));}}
}

#[derive(Debug,Clone,Copy,PartialEq,Eq)]pub enum ProxyRestore{Keep,Add,Edit{i:i32,enable:bool}}
/// During the explicit QR restart reconcile by complete proxy identity,
/// including type and credentials. Do not duplicate existing records or
/// deactivate the currently enabled server by restoring an old disabled row.
pub fn proxy_restore(row:&Value,current:&[Value])->ProxyRestore{
    if let Some(actual)=current.iter().find(|r|r["proxy"]==row["proxy"]){
        if actual["comment"]==row["comment"]&&(row["is_enabled"]!=true||actual["is_enabled"]==true){return ProxyRestore::Keep}
        if let Some(i)=actual["id"].as_i64().or_else(||actual["id"].as_str()?.parse().ok()).and_then(|n|i32::try_from(n).ok()).filter(|n|*n>0){return ProxyRestore::Edit{i,enable:row["is_enabled"]==true||actual["is_enabled"]==true}}
    }ProxyRestore::Add
}
#[cfg(test)]mod restore_tests{use super::*;
#[test]fn restart_proxy_restore_no_duplicates_and_preserves_enabled(){let p=json!({"@type":"proxy","server":"example.org","port":1080,"type":{"@type":"proxyTypeSocks5","username":"u","password":"s"}});let old=json!({"proxy":p,"comment":"old","is_enabled":false});let same=json!({"id":9,"proxy":p,"comment":"old","is_enabled":true});assert_eq!(proxy_restore(&old,&[same.clone()]),ProxyRestore::Keep);let changed=json!({"proxy":p,"comment":"updated","is_enabled":false});assert_eq!(proxy_restore(&changed,&[same]),ProxyRestore::Edit{i:9,enable:true});let active=json!({"proxy":p,"comment":"old","is_enabled":true});let disabled=json!({"id":10,"proxy":p,"comment":"old","is_enabled":false});assert_eq!(proxy_restore(&active,&[disabled]),ProxyRestore::Edit{i:10,enable:true});assert_eq!(proxy_restore(&old,&[]),ProxyRestore::Add);}
}
