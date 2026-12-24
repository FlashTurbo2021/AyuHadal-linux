//! Local Hadal policy. Unknown, offline and over-limit networks fail closed.
use serde_json::{json,Value};
use std::collections::BTreeSet;
pub const MAX:u64=100*1024*1024;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Kind{Avatar,Preview,Sticker,Photo,Voice,Audio,Video,Document}
impl Kind{
    pub const ALL:[Self;8]=[Self::Avatar,Self::Preview,Self::Sticker,Self::Photo,Self::Voice,Self::Audio,Self::Video,Self::Document];
    pub fn idx(self)->usize{match self{Self::Avatar=>0,Self::Preview=>1,Self::Sticker=>2,Self::Photo=>3,Self::Voice=>4,Self::Audio=>5,Self::Video=>6,Self::Document=>7}}
    pub fn configurable_cap(self)->u64{if matches!(self,Self::Avatar|Self::Preview|Self::Sticker){2*1024*1024}else{MAX}}
    pub fn label(self)->&'static str{match self{Self::Avatar=>"Аватарки",Self::Preview=>"Миниатюры",Self::Sticker=>"Стикеры / custom emoji",Self::Photo=>"Фото",Self::Voice=>"Голосовые",Self::Audio=>"Аудио",Self::Video=>"Видео / GIF / кружки",Self::Document=>"Документы"}}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Category{Unmetered,Metered,Roaming}
impl Category{pub const ALL:[Self;3]=[Self::Unmetered,Self::Metered,Self::Roaming];pub fn idx(self)->usize{match self{Self::Unmetered=>0,Self::Metered=>1,Self::Roaming=>2}}pub fn label(self)->&'static str{match self{Self::Unmetered=>"Безлимитная Wi-Fi / Ethernet",Self::Metered=>"Мобильная / лимитная сеть",Self::Roaming=>"Роуминг"}}}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum Network{#[default] Unknown,Offline,Wifi,Other,WifiMetered,Mobile,Metered,Roaming,OverLimit}
impl Network{
    pub fn category(self)->Option<Category>{Some(match self{Self::Wifi|Self::Other=>Category::Unmetered,Self::WifiMetered|Self::Mobile|Self::Metered=>Category::Metered,Self::Roaming=>Category::Roaming,_=>return None})}
    pub fn label(self)->&'static str{match self{Self::Unknown=>"Тип сети неизвестен",Self::Offline=>"Нет интернет-соединения",Self::Wifi=>"Wi-Fi без ограничений",Self::Other=>"Безлимитная Ethernet / другая сеть",Self::WifiMetered=>"Лимитная Wi-Fi",Self::Mobile=>"Мобильная сеть",Self::Metered=>"Лимитная / неопределённая стоимость",Self::Roaming=>"Мобильный роуминг",Self::OverLimit=>"Ограничение трафика Windows"}}
    pub fn td(self)->Option<&'static str>{Some(match self{Self::Unknown|Self::OverLimit=>return None,Self::Offline=>"networkTypeNone",Self::Wifi|Self::WifiMetered=>"networkTypeWiFi",Self::Mobile=>"networkTypeMobile",Self::Roaming=>"networkTypeMobileRoaming",_=>"networkTypeOther"})}
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Policy{pub limits:[[u64;8];3],blocked:BTreeSet<(String,i64)>}
impl Default for Policy{
    fn default()->Self{Self{limits:[[256*1024,2*1024*1024,512*1024,8*1024*1024,0,0,0,0],[128*1024,128*1024,256*1024,0,0,0,0,0],[0;8]],blocked:BTreeSet::new()}}
}
impl Policy{
    pub fn limit(&self,net:Network,kind:Kind,profile:&str,chat:i64)->u64{
        if kind!=Kind::Avatar&&chat!=0&&self.blocked.contains(&(profile.to_owned(),chat)){return 0}
        net.category().map_or(0,|c|self.limits[c.idx()][kind.idx()])
    }
    pub fn blocked(&self,profile:&str,chat:i64)->bool{self.blocked.contains(&(profile.to_owned(),chat))}
    pub fn block(&mut self,profile:&str,chat:i64,value:bool)->bool{
        if profile.len()!=32||!profile.bytes().all(|b|b.is_ascii_hexdigit())||chat==0{return false}
        let k=(profile.to_owned(),chat);
        if value{if self.blocked.len()>=512&&!self.blocked.contains(&k){return false}self.blocked.insert(k);}else{self.blocked.remove(&k);}
        true
    }
    pub fn json(&self)->Value{json!({"version":1,"limits":self.limits,"blocked":self.blocked.iter().map(|(p,c)|json!([p,c])).collect::<Vec<_>>()})}
    pub fn parse(v:&Value)->Option<Self>{
        if v["version"]!=1{return None}
        let mut p=Self{limits:[[0;8];3],blocked:BTreeSet::new()};
        let rows=v["limits"].as_array()?;if rows.len()!=3{return None}
        for (i,r)in rows.iter().enumerate(){let cols=r.as_array()?;if cols.len()!=8{return None}for(j,c)in cols.iter().enumerate(){p.limits[i][j]=c.as_u64()?.min(Kind::ALL[j].configurable_cap());}}
        let blocked=v["blocked"].as_array()?;if blocked.len()>512{return None}
        for b in blocked{p.block(b[0].as_str()?,b[1].as_i64()?,true);}
        Some(p)
    }
}
pub fn eligible(size:i64,limit:u64)->bool{limit>0&&size>0&&size as u64<=limit}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn costs_limits_exceptions(){let mut p=Policy::default();let profile="0123456789abcdef0123456789abcdef";assert_eq!(p.limit(Network::Unknown,Kind::Sticker,profile,3),0);assert_eq!(p.limit(Network::Roaming,Kind::Photo,profile,3),0);assert!(!eligible(0,p.limit(Network::Wifi,Kind::Sticker,profile,3)));assert!(eligible(200_000,p.limit(Network::Wifi,Kind::Sticker,profile,3)));assert!(p.block(profile,3,true));assert_eq!(p.limit(Network::Wifi,Kind::Photo,profile,3),0);assert!(p.limit(Network::Wifi,Kind::Photo,profile,4)>0);assert_eq!(Policy::parse(&p.json()),Some(p));}
}
