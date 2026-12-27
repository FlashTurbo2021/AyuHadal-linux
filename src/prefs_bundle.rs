//! Portable preference packet: explicit field allowlist, never a serialized
//! profile, session or account. Import validation is all-or-nothing.
use serde_json::{json,Value};
use crate::hotkey_data::Bindings;
pub const MAX_BYTES:usize=16*1024;
// Stable file IDs, independent of the order of the appearance cards.
pub const WALLPAPER_DEPTH: u8 = 3;
pub const MAX_WALLPAPER: u8 = WALLPAPER_DEPTH;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct View{pub wallpaper:u8,pub theme:u8,pub wide_channel:bool,pub minimize_to_tray:bool,pub close_to_tray:bool,pub text_scale:Option<u16>,pub sidebar_width:Option<u16>,pub compact_density:Option<bool>,pub center_chats:Option<bool>}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Resource{pub avatars:bool,pub thumbnails:bool,pub motion:bool,pub profile:Option<u8>}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Keyboard{pub ctrl_enter:bool,pub hotkeys:Bindings}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Bundle{pub view:View,pub resource:Resource,pub keyboard:Keyboard}
// serde_json's Value parser accepts duplicate object members. The portable
// allowlist requires exactly one meaning for each field, including nested
// shortcut keys. Run this bounded lexical walk only after JSON syntax is
// validated; it rejects duplicate decoded names (including escaped names).
fn unique_keys(bytes:&[u8])->Result<(),String>{
    use std::collections::BTreeSet;
    let mut stack:Vec<Option<BTreeSet<String>>>=vec![];
    let mut i=0;
    while i<bytes.len(){
        match bytes[i]{
            b'{' => stack.push(Some(BTreeSet::new())),
            b'[' => stack.push(None),
            b'}'|b']'=>{stack.pop();}
            b'"'=>{
                let begin=i;i+=1;
                while i<bytes.len()&&bytes[i]!=b'"'{if bytes[i]==b'\\'{i+=1;}i+=1;}
                if i==bytes.len(){return Err("Незакрытая строка в JSON.".into())}
                let mut k=i+1;while k<bytes.len()&&bytes[k].is_ascii_whitespace(){k+=1}
                if bytes.get(k)==Some(&b':'){
                    let name:String=serde_json::from_slice(&bytes[begin..=i]).map_err(|_|"Некорректный ключ.")?;
                    let set=stack.last_mut().and_then(Option::as_mut).ok_or("Некорректная структура JSON.")?;
                    if !set.insert(name){return Err("Повторяющееся поле в пакете JSON.".into())}
                }
            }
            _=>{}
        }
        i+=1;
    }
    Ok(())
}
#[derive(Clone,Copy)]
pub struct Selection{pub view:[bool;9],pub resource:[bool;4],pub keyboard:bool}
impl Default for Selection{fn default()->Self{Self{view:[true;9],resource:[true;4],keyboard:true}}}
impl Selection{
    pub fn any(&self)->bool{self.view.iter().any(|v|*v)||self.resource.iter().any(|v|*v)||self.keyboard}
    pub fn selected(&self,group:usize,field:usize)->bool{match group{0=>self.view[field],1=>self.resource[field],_=>self.keyboard}}
    pub fn group_mark(&self,group:usize)->&'static str{
        let (yes,total)=match group{0=>(self.view.iter().filter(|v|**v).count(),9),1=>(self.resource.iter().filter(|v|**v).count(),4),_=>(usize::from(self.keyboard),1)};
        if yes==total{"✓"}else if yes==0{"○"}else{"◐"}
    }
    pub fn toggle_group(&mut self,group:usize){let value=self.group_mark(group)!="✓";match group{0=>self.view.fill(value),1=>self.resource.fill(value),_=>self.keyboard=value}}
    pub fn toggle_field(&mut self,group:usize,field:usize){match group{0=>self.view[field]=!self.view[field],1=>self.resource[field]=!self.resource[field],_=>{}}}
}

fn exact(v:&Value,keys:&[&str])->Result<(),String>{
    let m=v.as_object().ok_or("Нужен объект JSON.")?;
    if m.len()!=keys.len()||keys.iter().any(|k|!m.contains_key(*k)){return Err("Пакет содержит неизвестные или отсутствующие поля.".into())}
    Ok(())
}
fn opt(v:&Value,k:&str)->Result<bool,String>{v[k].as_bool().ok_or_else(||format!("Некорректный параметр {k}."))}
fn enum8(v:&Value,k:&str,max:u8)->Result<u8,String>{v[k].as_u64().filter(|&n|n<=max as u64).map(|n|n as u8).ok_or_else(||format!("Некорректный параметр {k}."))}
impl Bundle{
    pub fn select(mut self,incoming:Self,selection:Selection)->Self{
        if selection.view[0]{self.view.wallpaper=incoming.view.wallpaper;}
        if selection.view[1]{self.view.theme=incoming.view.theme;}
        if selection.view[2]{self.view.wide_channel=incoming.view.wide_channel;}
        if selection.view[3]{self.view.minimize_to_tray=incoming.view.minimize_to_tray;}
        if selection.view[4]{self.view.close_to_tray=incoming.view.close_to_tray;}
        if selection.view[5]&&incoming.view.text_scale.is_some(){self.view.text_scale=incoming.view.text_scale;}
        if selection.view[6]&&incoming.view.sidebar_width.is_some(){self.view.sidebar_width=incoming.view.sidebar_width;}
        if selection.view[7]&&incoming.view.compact_density.is_some(){self.view.compact_density=incoming.view.compact_density;}
        if selection.view[8]&&incoming.view.center_chats.is_some(){self.view.center_chats=incoming.view.center_chats;}
        if selection.resource[0]{self.resource.avatars=incoming.resource.avatars;}
        if selection.resource[1]{self.resource.thumbnails=incoming.resource.thumbnails;}
        if selection.resource[2]{self.resource.motion=incoming.resource.motion;}
        if selection.resource[3]&&incoming.resource.profile.is_some(){self.resource.profile=incoming.resource.profile;}
        // Send-mode and complete keyboard map are one validated group,
        // preventing partial imports from creating a hidden local conflict.
        if selection.keyboard{self.keyboard=incoming.keyboard;}
        self
    }
    pub fn value(&self)->Value{
        let mut v=json!({"format":"hadal-ui-preferences","version":1,
            "view":{"wallpaper":self.view.wallpaper,"theme":self.view.theme,"wide_channel":self.view.wide_channel,"minimize_to_tray":self.view.minimize_to_tray,"close_to_tray":self.view.close_to_tray},
            "resource":{"avatars":self.resource.avatars,"thumbnails":self.resource.thumbnails,"motion":self.resource.motion},
            "keyboard":{"ctrl_enter":self.keyboard.ctrl_enter,"hotkeys":self.keyboard.hotkeys.json()}});
        if let (Some(scale),Some(width),Some(profile))=(self.view.text_scale,self.view.sidebar_width,self.resource.profile){v["version"]=json!(2);v["view"]["text_scale"]=json!(scale);v["view"]["sidebar_width"]=json!(width);v["resource"]["profile"]=json!(profile);if let Some(density)=self.view.compact_density{v["version"]=json!(3);v["view"]["compact_density"]=json!(density);if let Some(center)=self.view.center_chats{v["version"]=json!(4);v["view"]["center_chats"]=json!(center);}}}v
    }
    pub fn bytes(&self)->Result<Vec<u8>,String>{self.keyboard.hotkeys.validate(self.keyboard.ctrl_enter)?;let result=serde_json::to_vec_pretty(&self.value()).map_err(|_|"Не удалось создать пакет.")?;if result.len()>MAX_BYTES{return Err("Пакет слишком большой.".into())}Ok(result)}
    pub fn parse(bytes:&[u8])->Result<Self,String>{
        if bytes.is_empty()||bytes.len()>MAX_BYTES{return Err("Пакет слишком большой или пуст.".into())}
        let v:Value=serde_json::from_slice(bytes).map_err(|_|"Файл — не корректный JSON.")?;
        unique_keys(bytes)?;
        exact(&v,&["format","version","view","resource","keyboard"])?;
        if v["format"]!="hadal-ui-preferences"||!matches!(v["version"].as_u64(),Some(1|2|3|4)){return Err("Неизвестная версия пакета Hadal.".into())}
        let w=&v["view"];let r=&v["resource"];let k=&v["keyboard"];
        let center_version=v["version"]==4;
        let density_version=v["version"]==3||center_version;
        let modern=v["version"]==2||density_version;
        if modern{
            if center_version{exact(w,&["wallpaper","theme","wide_channel","minimize_to_tray","close_to_tray","text_scale","sidebar_width","compact_density","center_chats"])?;}else if density_version{exact(w,&["wallpaper","theme","wide_channel","minimize_to_tray","close_to_tray","text_scale","sidebar_width","compact_density"])?;}
            else{exact(w,&["wallpaper","theme","wide_channel","minimize_to_tray","close_to_tray","text_scale","sidebar_width"])?;}
            exact(r,&["avatars","thumbnails","motion","profile"])?;
        }else{exact(w,&["wallpaper","theme","wide_channel","minimize_to_tray","close_to_tray"])?;exact(r,&["avatars","thumbnails","motion"])?;}
        let compact_density=if density_version{Some(opt(w,"compact_density")?)}else{None};
        let center_chats=if center_version{Some(opt(w,"center_chats")?)}else{None};
        let text_scale=if modern{Some(w["text_scale"].as_u64().filter(|n|matches!(*n,90|100|110|125|130)).ok_or("Неверный масштаб.")?as u16)}else{None};
        let sidebar_width=if modern{Some(w["sidebar_width"].as_u64().filter(|n|*n==0||(180..=600).contains(n)).ok_or("Неверная ширина списка.")?as u16)}else{None};
        let profile=if modern{Some(enum8(r,"profile",3)?)}else{None};
        exact(k,&["ctrl_enter","hotkeys"])?;
        let ctrl_enter=opt(k,"ctrl_enter")?;
        Ok(Self{view:View{wallpaper:enum8(w,"wallpaper",MAX_WALLPAPER)?,theme:enum8(w,"theme",2)?,wide_channel:opt(w,"wide_channel")?,minimize_to_tray:opt(w,"minimize_to_tray")?,close_to_tray:opt(w,"close_to_tray")?,text_scale,sidebar_width,compact_density,center_chats},
            resource:Resource{avatars:opt(r,"avatars")?,thumbnails:opt(r,"thumbnails")?,motion:opt(r,"motion")?,profile},
            keyboard:Keyboard{ctrl_enter,hotkeys:Bindings::parse(&k["hotkeys"],ctrl_enter)?}})
    }
}
#[cfg(test)]mod tests{
    use super::*;
    fn fixture()->Bundle{Bundle{view:View{wallpaper:2,theme:1,wide_channel:true,minimize_to_tray:false,close_to_tray:true,text_scale:Some(110),sidebar_width:Some(420),compact_density:None,center_chats:None},resource:Resource{avatars:false,thumbnails:false,motion:false,profile:Some(3)},keyboard:Keyboard{ctrl_enter:true,hotkeys:Bindings::default()}}}
    #[test]fn selected_fields_do_not_touch_other_groups(){
        let old=fixture();let mut new=old;new.view.theme=2;new.view.wallpaper=1;new.resource.motion=true;new.keyboard.ctrl_enter=false;
        let mut selection=Selection{view:[false;9],resource:[false;4],keyboard:false};
        selection.toggle_field(0,1);assert_eq!(selection.group_mark(0),"◐");
        let merged=old.select(new,selection);
        assert_eq!(merged.view.theme,2);assert_eq!(merged.view.wallpaper,old.view.wallpaper);assert_eq!(merged.resource,old.resource);assert_eq!(merged.keyboard,old.keyboard);
        selection.toggle_group(0);selection.toggle_group(1);selection.toggle_group(2);assert_eq!(old.select(new,selection),new);
    }
    #[test]fn legacy_v1_does_not_reset_new_fields(){let p=fixture();let mut legacy=p;legacy.view.text_scale=None;legacy.view.sidebar_width=None;legacy.resource.profile=None;let incoming=Bundle::parse(&legacy.bytes().unwrap()).unwrap();assert_eq!(p.select(incoming,Selection::default()),p);}
    #[test]fn typed_density_v3_and_v2_migration(){
        let old=fixture();let mut dense=old;dense.view.compact_density=Some(true);
        assert_eq!(dense.value()["version"],3);assert_eq!(Bundle::parse(&dense.bytes().unwrap()).unwrap(),dense);
        let legacy=Bundle::parse(&old.bytes().unwrap()).unwrap();assert_eq!(legacy.view.compact_density,None);
        assert_eq!(dense.select(legacy,Selection::default()).view.compact_density,Some(true));
        let mut selected=Selection{view:[false;9],resource:[false;4],keyboard:false};selected.view[7]=true;
        assert_eq!(old.select(dense,selected).view.compact_density,Some(true));
        let mut centered=dense;centered.view.center_chats=Some(true);assert_eq!(centered.value()["version"],4);assert_eq!(Bundle::parse(&centered.bytes().unwrap()).unwrap(),centered);assert_eq!(centered.select(dense,Selection::default()).view.center_chats,Some(true));
        let mut bad=dense.value();bad["view"]["compact_density"]=json!("true");assert!(Bundle::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
    #[test]fn packet_round_trip_strict_allowlist(){
        let p=fixture();assert_eq!(Bundle::parse(&p.bytes().unwrap()).unwrap(),p);
        for key in ["profile","token","dpapi","chats","session","mcp","stream","secrets"]{let mut bad=p.value();bad[key]=json!("private");assert!(Bundle::parse(&serde_json::to_vec(&bad).unwrap()).is_err());}
        let mut bad=p.value();bad["resource"]["limits"]=json!([1,2,3]);assert!(Bundle::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
        let mut bad=p.value();bad["keyboard"]["hotkeys"]["secret"]=json!(42);assert!(Bundle::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
    #[test]fn wallpaper_packet_preserves_stable_ids_and_rejects_unknown_kinds(){
        let mut p=fixture();
        p.view.compact_density=Some(false);
        p.view.center_chats=Some(false);
        for id in [0,1,2,3]{
            p.view.wallpaper=id;
            assert_eq!(Bundle::parse(&p.bytes().unwrap()).unwrap(),p);
        }
        let mut bad=p.value();bad["view"]["wallpaper"]=json!(4);
        assert!(Bundle::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
    #[test]fn rejects_invalid_types_and_conflicts(){
        let mut bad=fixture().value();bad["view"]["wallpaper"]=json!(999);assert!(Bundle::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
        let mut bad=fixture().value();bad["keyboard"]["hotkeys"]["search_global"]=json!(crate::hotkey_data::CTRL|b'K' as u16);assert!(Bundle::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
        assert!(Bundle::parse(&vec![b' ';MAX_BYTES+1]).is_err());
        let valid=String::from_utf8(fixture().bytes().unwrap()).unwrap();
        let duplicate=valid.replacen("\"version\": 2", "\"version\": 2, \"vers\\u0069on\": 2", 1);
        assert!(Bundle::parse(duplicate.as_bytes()).is_err());
    }
}
