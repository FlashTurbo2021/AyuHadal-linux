//! Contact and location cards. Live tracking exists only in the explicit Windows Location session.
//! Contact import, map opening and sending personal information require an
//! explicit action and a destination-bound confirmation.
use super::*;
use serde_json::{json,Value};

#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Card{
    Contact{name:String,first:String,last:String,phone:String,user:i64},
    Location{lat:i32,lon:i32,title:String,address:String,live:bool},
    Info(crate::service_messages::StaticCard),
    /// A locally retained visual only, never a contact/map/interaction target.
    Archived{glyph:String,title:String,detail:String},
}
fn clip(v:&Value,max:usize)->String{
    v.as_str().unwrap_or("").trim().chars().filter(|c|!c.is_control()).take(max).collect()
}
fn num(v:&Value)->i64{v.as_i64().or_else(||v.as_str()?.parse().ok()).unwrap_or_default()}
fn coord(lat:f64,lon:f64)->Option<(i32,i32)>{
    if !lat.is_finite()||!lon.is_finite()||!(-90.0..=90.0).contains(&lat)||!(-180.0..=180.0).contains(&lon){return None}
    Some(((lat*1_000_000.).round() as i32,(lon*1_000_000.).round() as i32))
}
fn location_value(lat:i32,lon:i32)->Value{
    json!({"@type":"location","latitude":lat as f64/1e6,"longitude":lon as f64/1e6,"horizontal_accuracy":0})
}
fn valid_phone(s:&str)->bool{
    let digits=s.chars().filter(|c|c.is_ascii_digit()).count();
    (5..=20).contains(&digits)&&s.chars().all(|c|c.is_ascii_digit()||matches!(c,'+'|' '|'-'|'('|')'))
}
impl Card{
    pub fn parse(c:&Value)->Option<Self>{
        match c["@type"].as_str()?{
            "messageContact"=>{
                let v=&c["contact"];let first=clip(&v["first_name"],64);let last=clip(&v["last_name"],64);
                let name=[first.as_str(),last.as_str()].into_iter().filter(|s|!s.is_empty()).collect::<Vec<_>>().join(" ");
                let phone=clip(&v["phone_number"],40);
                Some(Self::Contact{name:if name.is_empty(){"Контакт".into()}else{name},first,last,phone:if valid_phone(&phone){phone}else{String::new()},user:num(&v["user_id"])})
            }
            ty@("messageLocation"|"messageVenue"|"messageLiveLocation")=>{
                let live=ty=="messageLiveLocation";
                let point=if ty=="messageVenue"{&c["venue"]["location"]}else if live{&c["location"]["location"]}else{&c["location"]};
                let (lat,lon)=coord(point["latitude"].as_f64()?,point["longitude"].as_f64()?)?;
                let title=if ty=="messageVenue"{clip(&c["venue"]["title"],90)}else if live{if num(&c["expires_in"])>0{"Живая геопозиция · последний снимок".into()}else{"Геопозиция · завершена".into()}}else{"Геопозиция".into()};
                let address=if ty=="messageVenue"{clip(&c["venue"]["address"],180)}else{String::new()};
                Some(Self::Location{lat,lon,title,address,live})
            }
            _=>crate::service_messages::static_card(c).map(Self::Info),
        }
    }
    /// Only the visible card face; no phone numbers, coordinates, invite links,
    /// stories, payment metadata or action IDs are copied into the archive.
    pub fn archive_face(&self)->Value{
        let (glyph,title,detail)=match self{
            Self::Contact{name,..}=>("\u{e77b}",name.as_str(),"Посмотреть контакт"),
            Self::Location{title,..}=>("\u{e707}",title.as_str(),"Открыть карту ↗"),
            Self::Info(c)=>(c.glyph,c.title.as_str(),c.summary.as_str()),
            Self::Archived{glyph,title,detail}=>(glyph.as_str(),title.as_str(),detail.as_str()),
        };
        json!({"glyph":glyph,"title":title,"detail":detail})
    }
    pub fn from_archive(v:&Value)->Option<Self>{
        let glyph=v["glyph"].as_str()?;
        if glyph.chars().count()!=1{return None}
        let title=clip(&v["title"],300);let detail=clip(&v["detail"],300);
        if title.is_empty()&&detail.is_empty(){return None}
        Some(Self::Archived{glyph:glyph.to_owned(),title,detail})
    }
    pub unsafe fn draw(&self,p:&Pen,[x,y,w,h]:[i32;4],bg:u32,stream:bool){
        let t=view::theme();
        p.pill(x,y,w,h,9,t.field,bg);
        let (glyph,title,detail)=match self{
            Self::Contact{name,..}=>("\u{e77b}",if stream{"Контакт скрыт"}else{name},"Посмотреть контакт"),
            Self::Location{title,..}=>("\u{e707}",if stream{"Геопозиция скрыта"}else{title},"Открыть карту ↗"),
            Self::Info(c)=>(c.glyph,if stream{c.kind}else{c.title.as_str()},c.summary.as_str()),
            Self::Archived{glyph,title,detail}=>(glyph.as_str(),title.as_str(),detail.as_str()),
        };
        p.pill(x+8,y+12,44,44,22,t.accent,t.field);
        p.text(x+8,y+12,44,44,glyph,ICON,t.base,DT_CENTER);
        p.text(x+62,y+8,w-70,25,title,BOLD,t.ink,DT_LEFT);
        p.text(x+62,y+34,w-70,24,if stream{"Режим трансляции"}else{detail},SUB,t.secondary,DT_LEFT);
    }
}
impl App{
    pub unsafe fn media_card_action(&self,msg:&dialogs::Message){
        let Some(card)=msg.card.as_deref()else{return};
        if msg.local_deleted||msg.restricted||msg.protected||self.model.borrow().stream{return}
        match card{
            Card::Archived{..}=>{},
            Card::Info(c)=>{
                if c.kind=="Чеклист"{self.open_checklist(msg.id);return}
                if c.kind=="История Telegram"{self.story_message(msg.chat_id,msg.id);return}
                let prev=self.busy.replace(true);
                let title=format!("{} · {}",c.kind,c.title);
                modal::confirm(self.hwnd,&title,&c.details,"Закрыть");
                self.busy.set(prev);
            },
            Card::Contact{name,first,last,phone,user}=>{
                if phone.is_empty(){self.alert(&format!("{name}\nНомер телефона недоступен."));return}
                let chat=self.model.borrow().current_id();
                if self.approve("Контакт", &format!("{name}\n{phone}\nДобавить в контакты? Твой номер не будет передан."),"Добавить")
                    && self.model.borrow().current_id()==chat{
                    let contact=json!({"@type":"importedContact","phone_number":phone,
                        "first_name":if first.is_empty(){name}else{first},"last_name":last,"note":null});
                    let mut request=if *user>0{
                        json!({"@type":"addContact","user_id":user,"contact":contact,"share_phone_number":false})
                    }else{json!({"@type":"importContacts","contacts":[contact]})};
                    request["@extra"]=json!({"op":"card_import"});
                    if !self.send(request){self.alert("Telegram недоступен.");}
                }
            }
            Card::Location{lat,lon,title,address,live}=>{
                if *live&&msg.out&&self.live_location_owns(msg.chat_id,msg.id){
                    if self.approve("Остановить живую геопозицию?","Новые координаты больше не будут отправляться. Telegram сохранит последний снимок.","Остановить"){self.live_location_stop();}
                    return
                }
                let (lat,lon)=(*lat as f64/1e6,*lon as f64/1e6);
                if self.approve("Открыть карту",&format!("{title}\n{}{lat:.6}, {lon:.6}\nКоординаты будут переданы OpenStreetMap.{}",if address.is_empty(){String::new()}else{format!("{address}\n")},if *live{" Это последний полученный снимок, не слежение."}else{""}),"Открыть"){
                    let url=format!("https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=16/{lat:.6}/{lon:.6}");
                    let opened=windows_sys::Win32::UI::Shell::ShellExecuteW(self.hwnd,w!("open"),accounts::wide(&url).as_ptr(),null(),null(),SW_SHOWNORMAL);
                    if opened as isize<=32{self.alert("Не удалось открыть карту.");}
                }
            }
        }
    }
    pub unsafe fn share_own_contact(&self){
        let m=self.model.borrow();let Some(chat)=m.current_id()else{return};
        if m.bot||!m.may_send(m.active){return}
        let me=m.me;drop(m);
        let topic=self.current_topic();
        if !self.send(json!({"@type":"getMe","@extra":{"op":"own_contact","chat":chat,"topic":topic,"me":me}})){self.alert("Telegram недоступен.");}
    }
    pub unsafe fn share_static_location(&self){
        let (chat,title,permitted)={let m=self.model.borrow();(m.current_id(),m.selected().map(|c|c.name.clone()).unwrap_or_default(),m.may_send(m.active))};
        let Some(chat)=chat.filter(|_|permitted)else{return};
        let topic=self.current_topic();
        self.busy.set(true);
        let text=modal::prompt(self.hwnd,"Статичная геопозиция","Введи широту, долготу через запятую (например 55.7558, 37.6173). GPS и слежение не включаются.",false,80);
        self.busy.set(false);
        let Some(text)=text else{return};
        let value=text.split_once(',').and_then(|(a,b)|coord(a.trim().parse().ok()?,b.trim().parse().ok()?));
        let Some((lat,lon))=value else{self.alert("Некорректные координаты.");return};
        if self.approve("Поделиться координатами",&format!("{title}\n{:.6}, {:.6}\nОтправить один статичный снимок?",lat as f64/1e6,lon as f64/1e6),"Отправить"){
            self.send_card(chat,topic,json!({"@type":"inputMessageLocation","location":location_value(lat,lon)}));
        }
    }
    pub unsafe fn card_event(&self,v:&Value)->bool{
        let extra=&v["@extra"];
        match extra["op"].as_str(){
            Some("card_import")=>{self.alert(if v["@type"]=="error"{"Telegram не разрешил импорт контакта."}else{"Контакт добавлен."});true}
            Some("own_contact")=>{
                let chat=num(&extra["chat"]);let topic=num(&extra["topic"]) as i32;
                if self.model.borrow().current_id()!=Some(chat)||self.current_topic()!=topic{return true}
                if v["@type"]!="user"||num(&v["id"])!=num(&extra["me"])||num(&v["id"])!=self.model.borrow().me{return true}
                let phone=clip(&v["phone_number"],40);
                if !valid_phone(&phone){self.alert("Номер собственного аккаунта недоступен.");return true}
                let first=clip(&v["first_name"],64);let last=clip(&v["last_name"],64);
                let title=self.model.borrow().selected().map(|c|c.name.clone()).unwrap_or_default();
                if self.approve("Отправить свой контакт?",&format!("Получатель: {title}\n{first} {last}\n{phone}\nПолучатель увидит твой номер."),"Отправить"){
                    self.send_card(chat,topic,json!({"@type":"inputMessageContact","contact":{"@type":"contact","phone_number":phone,"first_name":first,"last_name":last,"vcard":"","user_id":num(&v["id"])}}));
                }
                true
            }
            _=>false,
        }
    }
    unsafe fn send_card(&self,chat:i64,topic:i32,content:Value){
        let valid={let m=self.model.borrow();m.current_id()==Some(chat)&&m.may_send(m.active)};
        if !valid||self.current_topic()!=topic{return}
        let seq={let mut book=self.book.borrow_mut();match book.allocate(chat,None,""){
            Ok(n)=>{book.set_topic(n,topic);n},Err(e)=>{drop(book);self.alert(&e);return}
        }};
        let mut req=json!({"@type":"sendMessage","chat_id":chat,"input_message_content":content,"options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0},
            "@extra":{"op":"send","seq":seq,"chat":chat,"sticker":true}});
        self.bind_topic(&mut req);
        if let Some(reply)=self.ui.borrow().reply{self.bind_reply(&mut req,reply);}
        self.apply_send_mode(&mut req);
        if !self.send_mode_valid()||!self.send(req){self.book.borrow_mut().cancel(seq);self.alert("Telegram недоступен.");}
        else{self.ui.borrow_mut().reply=None;self.refresh_ui();}
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn bounds_and_import(){
        assert_eq!(coord(90.,180.),Some((90_000_000,180_000_000)));
        assert!(coord(91.,0.).is_none());assert!(coord(f64::NAN,0.).is_none());
        let c=Card::parse(&json!({"@type":"messageContact","contact":{"first_name":"Demo","phone_number":"+123456789","user_id":7}})).unwrap();
        assert!(matches!(c,Card::Contact{user:7,..}));
        assert!(Card::parse(&json!({"@type":"messageLocation","location":{"latitude":100.0,"longitude":0.0}})).is_none());
    }
}
