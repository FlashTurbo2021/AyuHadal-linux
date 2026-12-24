//! Portable regression rules shared by the Windows integration.
pub fn normalize_editor(s:&str)->String{s.replace("\r\n","\n").replace('\r',"\n")}
pub fn mini_origin(url:&str)->Option<String>{
    let host=url.strip_prefix("https://")?.split(['/','?','#']).next()?;
    if url.len()>8192||url.chars().any(|c|c.is_control()||c.is_whitespace()||c=='\\')||host.is_empty()||host.len()>255||!host.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'.'|b'-'|b':')){return None}
    let (domain,port)=match host.rsplit_once(':'){Some((h,p))=>(h,Some(p.parse::<u16>().ok()?)),None=>(host,None)};
    if domain.is_empty()||domain.contains(':')||domain.split('.').any(|p|p.is_empty()||p.starts_with('-')||p.ends_with('-')){return None}
    Some(format!("https://{}{}",domain.to_ascii_lowercase(),port.filter(|&p|p!=443).map(|p|format!(":{p}")).unwrap_or_default()))
}
pub fn retry_seconds(attempt:u8)->u64{(2u64<<attempt.min(5)).min(60)}
pub fn archive_event(deleted:bool,edited:bool,typ:&str,permanent:bool,cache:bool)->bool{match typ{"updateMessageContent"=>edited,"updateDeleteMessages"=>deleted&&permanent&&!cache,_=>false}}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn multiline_round_trip(){assert_eq!(normalize_editor("a\r\nб\r👩‍💻\n"),"a\nб\n👩‍💻\n");}
    #[test]fn webview_origin_strict(){assert_eq!(mini_origin("https://MINI.EXAMPLE:443/app#tgWebAppData=x").as_deref(),Some("https://mini.example"));assert_ne!(mini_origin("https://mini.example.evil/app"),mini_origin("https://mini.example"));for bad in ["http://mini.example","https://mini.example@evil.test/","https://mini.example\\@evil.test/","https://mini.example:bad/","file:///x"]{assert!(mini_origin(bad).is_none());}}
    #[test]fn bounded_backoff(){assert_eq!(retry_seconds(1),4);assert_eq!(retry_seconds(2),8);assert_eq!(retry_seconds(255),60);}
    #[test]fn archive_flags_independent(){assert!(!archive_event(false,true,"updateDeleteMessages",true,false));assert!(archive_event(true,false,"updateDeleteMessages",true,false));assert!(!archive_event(true,true,"updateDeleteMessages",true,true));assert!(!archive_event(true,true,"updateDeleteMessages",false,false));assert!(archive_event(false,true,"updateMessageContent",false,false));}
}
