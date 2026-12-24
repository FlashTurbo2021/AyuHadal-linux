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

pub fn mini_external_url(url:&str)->Option<(String,String)>{
 if url.len()>8192||url.chars().any(|c|c.is_control()||c.is_whitespace()||c=='\\'){return None}
 let https=url.starts_with("https://");let rest=url.strip_prefix("https://").or_else(||url.strip_prefix("http://"))?;
 let host=rest.split(['/','?','#']).next()?;if host.is_empty()||!host.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'|b':')){return None}
 let mut data=url.as_bytes().to_vec();for _ in 0..3{let mut out=Vec::new();let mut i=0;while i<data.len(){if data[i]==b'%'&&i+2<data.len(){if let Ok(v)=std::str::from_utf8(&data[i+1..i+3]){if let Ok(b)=u8::from_str_radix(v,16){out.push(b);i+=3;continue}}}out.push(data[i]);i+=1;}if out==data{break}data=out;}let lower=String::from_utf8_lossy(&data).to_ascii_lowercase();if lower.contains("tgwebappdata")||lower.contains("initdata="){return None}Some((url.to_owned(),format!("{}://{}",if https{"https"}else{"http"},host)))
}
#[cfg(test)]mod external_mini_tests{use super::*;#[test]fn external_url_scope(){assert!(mini_external_url("https://example.org/docs").is_some());for bad in ["javascript:alert(1)","https://user@evil.test","file:///C:/x","https://evil.test/?%74gWebAppData=raw"]{assert!(mini_external_url(bad).is_none());}}}
