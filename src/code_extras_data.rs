//! Pure local transformations. Never interpret code or expand placeholders.
use serde_json::{json,Value};
use std::ops::Range;
pub fn normalize(s:&str)->String{s.replace("\r\n","\n").replace('\r',"\n")}
pub fn bytes(text:&str,a:usize,b:usize)->Option<Range<usize>>{
    let mut off=0;let mut left=None;let mut right=None;
    for (i,c) in text.char_indices().chain([(text.len(),'\0')]){if off==a{left=Some(i)}if off==b{right=Some(i);break}off+=c.len_utf16();}
    Some(left?..right?)
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Block{pub start:usize,pub end:usize,pub long:bool}
fn range(e:&Value)->Option<(usize,usize)>{let a=usize::try_from(e["offset"].as_i64()?).ok()?;let b=a.checked_add(usize::try_from(e["length"].as_i64()?).ok()?)?;(b>a).then_some((a,b))}
pub fn blocks(fmt:&Value)->Vec<Block>{
    let Some(t)=fmt["text"].as_str()else{return vec![]};let Some(es)=fmt["entities"].as_array()else{return vec![]};
    let mut out=vec![];
    for e in es{
        if !matches!(e["type"]["@type"].as_str(),Some("textEntityTypePre"|"textEntityTypePreCode"|"textEntityTypeCode")){continue}
        let Some((a,b))=range(e)else{continue};let Some(r)=bytes(t,a,b)else{continue};
        // No projection across a nested/partially overlapping entity: may hide sensitive disclosure.
        if es.iter().any(|other|!std::ptr::eq(e,other)&&range(other).is_none_or(|(x,y)|x<b&&y>a)){continue}
        let long=t[r].lines().count()>9||b-a>600;
        out.push(Block{start:a,end:b,long});
    }
    out.sort_by_key(|v|v.start);out
}
pub fn block_text(fmt:&Value,index:usize)->Option<&str>{let b=blocks(fmt).get(index)?.clone();let t=fmt["text"].as_str()?;t.get(bytes(t,b.start,b.end)?)}
pub fn collapse(fmt:&Value)->Option<Value>{
    if fmt["entities"].as_array()?.iter().any(|e|matches!(e["type"]["@type"].as_str(),Some("textEntityTypeSpoiler"|"textEntityTypeExpandableBlockQuote"|"textEntityTypeDateTime"))){return None}

    let blocks=blocks(fmt);let mut out=fmt.clone();let mut text=String::new();let raw=fmt["text"].as_str()?;
    let mut at=0;let mut pos=0i64;let mut deltas=vec![];let mut new_es=vec![];
    for (i,b) in blocks.iter().enumerate().filter(|(_,b)|b.long){
        let r=bytes(raw,b.start,b.end)?;
        let body=&raw[r.clone()];let prefix=body.lines().take(4).collect::<Vec<_>>().join("\n").chars().take(240).collect::<String>();
        let preview=format!("{prefix}\n… Блок {} свёрнут · ПКМ → Развернуть код",i+1);
        text.push_str(&raw[at..r.start]);text.push_str(&preview);
        let n=preview.encode_utf16().count() as i64;
        new_es.push(json!({"@type":"textEntity","offset":b.start as i64+pos,"length":n,"type":{"@type":"textEntityTypePre"}}));
        let delta=n-(b.end-b.start) as i64;pos+=delta;deltas.push((b.start,b.end,delta));at=r.end;
    }
    if deltas.is_empty(){return None}
    text.push_str(&raw[at..]);
    for e in fmt["entities"].as_array()?{
        let (a,b)=range(e)?;
        if deltas.iter().any(|(x,y,_)|*x<b&&*y>a){continue}
        let shift=deltas.iter().filter(|(_,y,_)|*y<=a).map(|(_,_,d)|d).sum::<i64>();
        let mut e=e.clone();e["offset"]=json!(a as i64+shift);new_es.push(e);
    }
    new_es.sort_by_key(|e|e["offset"].as_i64().unwrap_or(0));
    out["text"]=json!(text);out["entities"]=json!(new_es);Some(out)
}
/// Conservative explicit patterns only; preserve all other text byte-for-byte.
pub fn mask(s:&str)->(String,usize){
    let mut result=String::new();let mut count=0;let mut pem=false;
    for line in s.split_inclusive('\n'){
        let lower=line.to_ascii_lowercase();
        if lower.contains("-----begin ")&&lower.contains("private key-----"){pem=true}
        if pem{
            result.push_str("[СКРЫТО]");if line.ends_with('\n'){result.push('\n')}count+=1;
            if lower.contains("-----end ")&&lower.contains("private key-----"){pem=false}
            continue
        }
        let key_names=["password","passwd","api_key","apikey","access_token","auth_token","token","client_secret","secret_key","authorization","private_key","bot_token"];
        let key=lower.match_indices(['=',':']).find(|(at,_)|{
            let left=lower[..*at].trim_end().trim_end_matches(['"','\'']);
            let last=left.rsplit(|c:char|!c.is_ascii_alphanumeric()&&c!='_').next().unwrap_or_default();
            key_names.iter().any(|name|last==*name||last.ends_with(&format!("_{name}")))
        }).map(|(p,_)|p);
        if let Some(p)=key{
            result.push_str(&line[..=p]);result.push_str(" [СКРЫТО]");if line.ends_with('\n'){result.push('\n')}count+=1;continue
        }
        let mut p=0;
        // Recognize explicit prefixes; replace the whole adjacent token.
        while p<line.len(){
            let rest=&line[p..];
            if let Some(prefix)=["ghp_","github_pat_","xoxb-","xoxp-","sk-live-","sk_live_","sk-proj-","sk-","AIza","AKIA","Bearer "].iter().find(|x|rest.starts_with(**x)){
                let n=rest[prefix.len()..].chars().take_while(|c|c.is_ascii_alphanumeric()||matches!(c,'_'|'-'|'.'|'/'|'+'|'=')).map(char::len_utf8).sum::<usize>();
                if n>=if *prefix=="sk-"{16}else{8}{result.push_str("[СКРЫТО]");count+=1;p+=prefix.len()+n;continue}
            }
            if p==0||!line.as_bytes()[p-1].is_ascii_digit(){
                let digits=rest.bytes().take_while(u8::is_ascii_digit).count();
                if (6..=16).contains(&digits)&&rest.as_bytes().get(digits)==Some(&b':'){
                    let n=rest[digits+1..].bytes().take_while(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'-')).count();
                    if n>=30{result.push_str("[СКРЫТО]");count+=1;p+=digits+1+n;continue}
                }
            }
            let c=rest.chars().next().unwrap();result.push(c);p+=c.len_utf8();
        }
    }
    (result,count)
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Snippet{pub name:String,pub body:String}
pub fn decode(v:&Value)->Option<Vec<Snippet>>{let list=v.as_array()?.iter().map(|x|Some(Snippet{name:x["name"].as_str()?.to_owned(),body:x["body"].as_str()?.to_owned()})).collect::<Option<Vec<_>>>()?;valid(&list).then_some(list)}
pub fn encode(list:&[Snippet])->Value{Value::Array(list.iter().map(|s|json!({"name":s.name,"body":s.body})).collect())}
pub fn valid(list:&[Snippet])->bool{
    list.len()<=64&&list.iter().enumerate().all(|(i,s)|!s.name.trim().is_empty()&&s.name.encode_utf16().count()<=64&&!s.name.chars().any(char::is_control)&&!s.body.trim().is_empty()&&!s.body.contains('\0')&&s.body.encode_utf16().count()<=8192&&!list[..i].iter().any(|x|x.name.eq_ignore_ascii_case(&s.name)))
}
pub fn placeholder(body:&str)->Option<Range<usize>>{
    let p=body.find("{{")?;let q=p+2+body[p+2..].find("}}")?+2;
    (q>p+4).then(||body[..p].encode_utf16().count()..body[..q].encode_utf16().count())
}
pub fn find(text:&str,query:&str)->String {
    let mut n=0;let mut matches=vec![];for (i,line) in text.split('\n').enumerate(){let c=line.matches(query).count();if c>0{n+=c;if matches.len()<100{matches.push(format!("{}: {}",i+1,line));}}}
    format!("Совпадений: {n} (показано до 100 строк)\n\n{}",matches.join("\n"))
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn explicit_mask(){let raw="let x=42;\nTOKEN=abc\nurl=ghp_123456789012\n-----BEGIN PRIVATE KEY-----\nABC\n-----END PRIVATE KEY-----\n";let(r,n)=mask(raw);assert_eq!(n,5);assert!(r.starts_with("let x=42;"));assert!(!r.contains("abc"));assert!(!r.contains("123456789012"));assert!(!r.contains("ABC"));}
 #[test]fn common_json_and_bot_token(){let t="{\"api_key\": \"test\"}\n123456789:ABCDEFGHIJKLMNOPQRSTUVWXYZabcdef";let(s,n)=mask(t);assert_eq!(n,2);assert!(!s.contains("test"));assert!(!s.contains("ABCDEFGHIJKLMNOPQRSTUVWXYZ"));}
 #[test]fn blocks_preserve_full_text_and_other_entities(){let code="😀 abc\n".repeat(12);let n=code.encode_utf16().count();let f=json!({"text":format!("{code}end"),"entities":[{"offset":0,"length":n,"type":{"@type":"textEntityTypePre"}},{"offset":n,"length":3,"type":{"@type":"textEntityTypeBold"}}]});assert_eq!(block_text(&f,0),Some(code.as_str()));let c=collapse(&f).unwrap();assert!(c["text"].as_str().unwrap().ends_with("end"));assert_eq!(c["entities"][1]["offset"],json!(c["text"].as_str().unwrap().encode_utf16().count()-3));}
 #[test]fn hidden_overlap_rejected(){let f=json!({"text":"x".repeat(700),"entities":[{"offset":0,"length":700,"type":{"@type":"textEntityTypePre"}},{"offset":10,"length":12,"type":{"@type":"textEntityTypeSpoiler"}}]});assert!(blocks(&f).is_empty());assert!(collapse(&f).is_none());}
 #[test]fn short_block_unmodified(){let f=json!({"text":"abc","entities":[{"offset":0,"length":3,"type":{"@type":"textEntityTypeCode"}}]});assert!(collapse(&f).is_none());assert_eq!(block_text(&f,0),Some("abc"));}
 #[test]fn snippet_codec_and_validation(){let list=vec![Snippet{name:"name".into(),body:"😀 {{field}}\nline".into()}];assert_eq!(decode(&encode(&list)),Some(list.clone()));assert!(decode(&json!([{"name":"name","body":"one"},{"name":"NAME","body":"two"}])).is_none());assert!(decode(&json!([{"name":0,"body":"one"}])).is_none());}
 #[test]fn snippet_check(){assert_eq!(placeholder("😀 {{name}}"),Some(3..11));assert!(valid(&[Snippet{name:"foo".into(),body:"a\nb".into()}]));assert!(find("one\ntwo one","one").contains("Совпадений: 2"));}
}
