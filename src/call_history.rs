//! Read-only server-paged call journal. No second database or background poll.
//! Redial is an explicit action and reuses the ordinary call consent flow.
use super::*;
use serde_json::{json,Value};
use std::time::{Instant,Duration};
use std::sync::atomic::{AtomicU64,Ordering};
static TOKEN:AtomicU64=AtomicU64::new(1);
pub const TIMER:usize=crate::timer_ids::CALL_HISTORY;
#[derive(Clone,Debug,Eq,PartialEq)]struct Row{chat:i64,id:i64,date:i64,out:bool,video:bool,group:bool,missed:bool,duration:i64}
fn parse(v:&Value)->Option<Row>{
    if !crate::archive_data::message_allowed(v){return None}
    let chat=live::number(&v["chat_id"]);let id=live::number(&v["id"]);let c=&v["content"];
    let (group,missed)=match c["@type"].as_str()?{
        "messageCall"=>(false,matches!(c["discard_reason"]["@type"].as_str(),Some("callDiscardReasonMissed"|"callDiscardReasonDeclined"))),
        "messageGroupCall"=>(true,c["was_missed"]==true),
        "messageVideoChatStarted"|"messageVideoChatEnded"|"messageVideoChatScheduled"=>(true,false),
        _=>return None,
    };
    (chat!=0&&id>0).then_some(Row{chat,id,date:live::number(&v["date"]),out:v["is_outgoing"]==true,video:c["is_video"]==true,group,missed,duration:live::number(&c["duration"]).clamp(0,86400)})
}
#[derive(Clone)]struct Pending{profile:String,token:u64,offset:String,missed:bool,phase:u8,row:Option<Row>,redial:bool,back:Vec<String>,at:Instant}
#[derive(Default)]pub struct State{pending:Option<Pending>}
impl App{
    fn call_log_profile(&self)->Option<String>{let m=self.model.borrow();if self.locked.get()||!m.ready||m.demo||m.bot||m.stream{return None}self.profile().map(|p|p.id)}
    pub unsafe fn call_log_open(&self){let Some(profile)=self.call_log_profile()else{return};let p=Pending{profile,token:0,offset:String::new(),missed:false,phase:0,row:None,redial:false,back:vec![],at:Instant::now()};self.call_log_page(p);}
    unsafe fn call_log_page(&self,p:Pending){let request=json!({"@type":"searchCallMessages","offset":p.offset,"limit":20,"only_missed":p.missed});self.call_log_request(p,0,request)}
    unsafe fn call_log_request(&self,mut p:Pending,phase:u8,mut request:Value){
        if self.call_log_profile().as_ref()!=Some(&p.profile){return}
        p.token=TOKEN.fetch_add(1,Ordering::Relaxed);p.phase=phase;p.at=Instant::now();
        request["@extra"]=json!({"op":"call_log","token":p.token,"phase":phase});
        if self.send(request){self.calls.borrow_mut().log.pending=Some(p);SetTimer(self.hwnd,TIMER,1000,None);}
        else{self.alert("Не удалось запросить журнал звонков.");}
    }
    pub unsafe fn call_log_tick(&self){
        let pending=self.calls.borrow().log.pending.clone();
        if let Some(p)=pending{if self.call_log_profile().as_ref()==Some(&p.profile)&&p.at.elapsed()<Duration::from_secs(30){return}
            self.calls.borrow_mut().log.pending=None;if self.call_log_profile().as_ref()==Some(&p.profile){self.alert("Telegram не ответил на запрос журнала звонков.");}}
        KillTimer(self.hwnd,TIMER);
    }
    pub unsafe fn call_log_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];if ex["op"]!="call_log"{return false}
        let pending=self.calls.borrow().log.pending.clone();let Some(mut p)=pending else{return true};
        if ex["token"].as_u64()!=Some(p.token)||ex["phase"].as_u64()!=Some(u64::from(p.phase)){return true}
        self.calls.borrow_mut().log.pending=None;KillTimer(self.hwnd,TIMER);
        if self.call_log_profile().as_ref()!=Some(&p.profile){return true}
        if v["@type"]=="error"{self.alert(&format!("Telegram: {}",v["message"].as_str().unwrap_or("Журнал недоступен")));return true}
        match p.phase{
            0 if v["@type"]=="foundMessages"=>{
                let mut seen=std::collections::BTreeSet::new();
                let rows=v["messages"].as_array().into_iter().flatten().filter_map(parse).filter(|r|seen.insert((r.chat,r.id))&&!self.resume.borrow().dev_archive.policy.denied(r.chat)).take(20).collect::<Vec<_>>();
                let next=v["next_offset"].as_str().filter(|s|!s.is_empty()&&s.len()<=4096&&*s!=p.offset).map(str::to_owned);
                let mut items=vec![(1,if p.missed{"✓ Только пропущенные".into()}else{"Показать только пропущенные".into()}),(0,String::new())];
                {let m=self.model.borrow();for(i,row)in rows.iter().enumerate(){let name=m.ids.get(&row.chat).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).or_else(||m.users.get(&row.chat).cloned()).unwrap_or_else(||"Чат Telegram".into());
                    let time=crate::date_ui::formatted(crate::date_data::DateEntity{unix_time:row.date.clamp(1,i32::MAX as i64)as i32,style:crate::date_data::Style::Absolute{date:crate::date_data::Precision::Short,time:crate::date_data::Precision::Short,weekday:false}}).unwrap_or_else(||crate::live::time(row.date));
                    let direction=if row.group{"Групповой"}else if row.missed&&!row.out{"Пропущенный"}else if row.out{"Исходящий"}else{"Входящий"};
                    let duration=if row.duration>0{format!(" · {}:{:02}",row.duration/60,row.duration%60)}else{String::new()};
                    items.push((100+i,format!("{} · {direction} {}{duration} · {time}",crate::notice_data::safe_text(&name,40),if row.video{"видео"}else{"звонок"})));}}
                if rows.is_empty(){items.push((4,"На этой странице нет доступных звонков".into()));}
                if !p.back.is_empty(){items.push((2,"← Предыдущая страница".into()));}if next.is_some(){items.push((3,"Следующая страница →".into()));}
                let g=self.geo.get();let prev=self.busy.replace(true);let n=popup::show(self.hwnd,&items,g.s((g.w-420).max(g.side+15)),g.s(HEAD+4));self.busy.set(prev||self.locked.get());
                if self.call_log_profile().as_ref()!=Some(&p.profile){return true}
                match n{
                    1=>{p.missed=!p.missed;p.offset.clear();p.back.clear();self.call_log_page(p);},
                    2=>if let Some(offset)=p.back.pop(){p.offset=offset;self.call_log_page(p)},
                    3=>if let Some(next)=next{if p.back.len()<64{p.back.push(p.offset);p.offset=next;self.call_log_page(p);}else{self.alert("Достигнут предел страниц. Уточни фильтр.");}},
                    100.. =>if let Some(row)=rows.get(n-100).cloned(){
                        let mut choices=vec![(1,"Открыть сообщение".into())];if !row.group&&row.chat>0{choices.push((2,"Позвонить снова…".into()));}
                        let prev=self.busy.replace(true);let action=popup::show(self.hwnd,&choices,g.s((g.w-290).max(g.side+15)),g.s(HEAD+4));self.busy.set(prev||self.locked.get());
                        if matches!(action,1|2){p.redial=action==2;let(chat,id)=(row.chat,row.id);p.row=Some(row);self.call_log_request(p,1,json!({"@type":"getMessage","chat_id":chat,"message_id":id}));}
                    },_=>{}
                }
            },
            1 if v["@type"]=="message"=>{
                let Some(row)=p.row.as_ref()else{return true};if parse(v).as_ref()!=Some(row)||self.resume.borrow().dev_archive.policy.denied(row.chat){self.alert("Telegram не подтвердил запись звонка.");return true}
                if p.redial{let chat=row.chat;self.call_log_request(p,2,json!({"@type":"getChat","chat_id":chat}));}
                else{self.jump(row.chat,row.id,true);}
            },
            2 if v["@type"]=="chat"=>{
                let Some(row)=p.row.as_ref()else{return true};let user=live::number(&v["type"]["user_id"]);
                if row.group||live::number(&v["id"])!=row.chat||v["type"]["@type"]!="chatTypePrivate"||user<=0||user!=row.chat||v["has_protected_content"]!=false||!v["block_list"].is_null(){self.alert("Этот контакт больше недоступен для звонка.");return true}
                {let mut m=self.model.borrow_mut();m.chat_update(v);}
                if row.video{self.start_video_call(user);}else{self.start_voice_call(user);}
            },_=>self.alert("Telegram не подтвердил запрос журнала.")
        }true
    }
    pub fn call_log_reset(&self){self.calls.borrow_mut().log=State::default();unsafe{KillTimer(self.hwnd,TIMER);}}
}
#[cfg(test)]mod tests{use super::*;#[test]fn raw_call_rows_require_access_and_direction(){let mut v=json!({"chat_id":42,"id":2,"date":100,"can_be_saved":true,"is_outgoing":false,"content":{"@type":"messageCall","discard_reason":{"@type":"callDiscardReasonMissed"},"duration":0,"is_video":true}});let r=parse(&v).unwrap();assert!(r.missed&&!r.out&&r.video&&!r.group);v["can_be_saved"]=json!(false);assert!(parse(&v).is_none());}}
