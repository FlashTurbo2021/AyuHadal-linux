//! On-demand administrator statistics. The server verifies membership and
//! can_get_statistics. Chart data and tokens live only in the open UI scope.
use super::*;
use serde_json::{json,Value};
use std::time::{Instant,Duration};
use std::sync::atomic::{AtomicU64,Ordering};
static TOKEN:AtomicU64=AtomicU64::new(1);
pub const TIMER:usize=crate::timer_ids::CHAT_STATS;
const GRAPHS:&[(&str,&str)]=&[
("member_count_graph","Участники"),("join_graph","Подписки и отписки"),("mute_graph","Уведомления"),("join_by_source_graph","Источники вступления"),("language_graph","Языки"),("message_content_graph","Виды сообщений"),("action_graph","Действия"),("day_graph","Активность по дням"),("week_graph","Активность по неделям"),("view_count_by_hour_graph","Просмотры по часам"),("view_count_by_source_graph","Источники просмотров"),("message_interaction_graph","Взаимодействия с сообщениями"),("message_reaction_graph","Реакции"),("story_interaction_graph","Истории"),("story_reaction_graph","Реакции на истории"),("instant_view_interaction_graph","Instant View")];
const VALUES:&[(&str,&str)]=&[("member_count","Участники"),("message_count","Сообщения"),("viewer_count","Читатели"),("sender_count","Авторы"),("mean_message_view_count","Средние просмотры постов"),("mean_message_share_count","Средние пересылки постов"),("mean_message_reaction_count","Средние реакции постов"),("mean_story_view_count","Средние просмотры историй"),("mean_story_share_count","Средние пересылки историй"),("mean_story_reaction_count","Средние реакции историй")];
#[derive(Clone,PartialEq,Eq)]struct Scope{profile:String,chat:i64,group:i64}
struct Pending{token:u64,phase:u8,label:String,at:Instant}
#[derive(Default)]pub struct State{scope:Option<Scope>,pending:Option<Pending>,data:std::sync::Arc<Value>,allowed:bool}
fn admin(v:&Value)->bool{matches!(v["@type"].as_str(),Some("chatMemberStatusAdministrator"))||v["@type"]=="chatMemberStatusCreator"&&v["is_member"]==true}
fn finite(v:&Value)->Option<f64>{v.as_f64().filter(|n|n.is_finite()&&n.abs()<1e15)}
fn summary(v:&Value)->String{
 let start=live::number(&v["period"]["start_date"]);let end=live::number(&v["period"]["end_date"]);let mut out=if start>0&&end>=start{format!("Период: {} — {}\n\n",crate::date_ui::local_date_time(start),crate::date_ui::local_date_time(end))}else{String::new()};
 for (key,label) in VALUES{let value=&v[*key];if let Some(current)=finite(&value["value"]){out.push_str(&format!("{label}: {current:.2}"));if let Some(old)=finite(&value["previous_value"]){out.push_str(&format!(" · было {old:.2}"));}if let Some(growth)=finite(&value["growth_rate_percentage"]){out.push_str(&format!(" · {growth:+.2}%"));}out.push('\n');}}
 if let Some(percent)=finite(&v["enabled_notifications_percentage"]){out.push_str(&format!("Уведомления включены: {percent:.2}%\n"));}
 if out.is_empty(){out.push_str("Числовые показатели за период не предоставлены Telegram.");}out
}
impl App{
 fn stats_scope(&self)->Option<Scope>{if self.locked.get(){return None}let profile=self.profile()?;let m=self.model.borrow();let c=m.selected()?;let chat=m.current_id()?;
   if !m.ready||m.demo||m.bot||m.stream||c.private||c.supergroup==0||self.resume.borrow().dev_archive.policy.access_revoked(chat){return None}Some(Scope{profile:profile.id,chat,group:c.supergroup})}
 fn stats_valid(&self,s:&Scope)->bool{self.stats_scope().as_ref()==Some(s)}
 fn stats_guard(&self,s:&Scope)->bool{self.stats_valid(s)&&{let ui=self.ui.borrow();ui.chat_stats.allowed&&ui.chat_stats.scope.as_ref()==Some(s)}}
 pub unsafe fn chat_stats_open(&self){let Some(s)=self.stats_scope()else{return};let me=self.model.borrow().me;
  self.ui.borrow_mut().chat_stats=State{scope:Some(s.clone()),..State::default()};self.stats_request(&s,0,"",json!({"@type":"getChatMember","chat_id":s.chat,"member_id":{"@type":"messageSenderUser","user_id":me}}));}
 unsafe fn stats_request(&self,s:&Scope,phase:u8,label:&str,mut req:Value){if !self.stats_valid(s){return}let token=TOKEN.fetch_add(1,Ordering::Relaxed);req["@extra"]=json!({"op":"chat_stats","token":token,"phase":phase});if self.send(req){self.ui.borrow_mut().chat_stats.pending=Some(Pending{token,phase,label:label.into(),at:Instant::now()});SetTimer(self.hwnd,TIMER,1000,None);}else{self.alert("Не удалось запросить статистику.");}}
 pub unsafe fn chat_stats_tick(&self){let expired=self.ui.borrow().chat_stats.pending.as_ref().is_some_and(|p|p.at.elapsed()>Duration::from_secs(30));let scope=self.ui.borrow().chat_stats.scope.clone();if expired||scope.as_ref().is_none_or(|s|!self.stats_valid(s)){self.ui.borrow_mut().chat_stats=State::default();if expired{self.alert("Telegram не ответил на запрос статистики.");}KillTimer(self.hwnd,TIMER);}}
 pub unsafe fn chat_stats_event(&self,v:&Value)->bool{
  let scope=self.ui.borrow().chat_stats.scope.clone();let Some(s)=scope else{return v["@extra"]["op"]=="chat_stats"};
  let ty=v["@type"].as_str().unwrap_or("");
  if ty=="updateSupergroup"&&live::number(&v["supergroup"]["id"])==s.group&&!admin(&v["supergroup"]["status"])||ty=="updateSupergroupFullInfo"&&live::number(&v["supergroup_id"])==s.group&&v["supergroup_full_info"]["can_get_statistics"]!=true{self.ui.borrow_mut().chat_stats=State::default();KillTimer(self.hwnd,TIMER);return false}
  let ex=&v["@extra"];if ex["op"]!="chat_stats"{return false}
  let p={let mut ui=self.ui.borrow_mut();if ui.chat_stats.pending.as_ref().is_none_or(|p|ex["token"].as_u64()!=Some(p.token)||ex["phase"].as_u64()!=Some(u64::from(p.phase))){return true}ui.chat_stats.pending.take().unwrap()};
  KillTimer(self.hwnd,TIMER);if !self.stats_valid(&s){return true}
  if ty=="error"{self.ui.borrow_mut().chat_stats=State::default();self.alert(&format!("Telegram: {}",v["message"].as_str().unwrap_or("Статистика недоступна")));return true}
  match p.phase{
   0 if ty=="chatMember"&&crate::group_data::sender(&v["member_id"])==Some((false,self.model.borrow().me))&&admin(&v["status"])=>self.stats_request(&s,1,"",json!({"@type":"getSupergroupFullInfo","supergroup_id":s.group})),
   1 if ty=="supergroupFullInfo"&&v["can_get_statistics"]==true=>self.stats_request(&s,2,"",json!({"@type":"getChatStatistics","chat_id":s.chat,"is_dark":crate::visual_system::wallpaper_allowed()})),
   2 if matches!(ty,"chatStatisticsChannel"|"chatStatisticsSupergroup")=>{let mut ui=self.ui.borrow_mut();ui.chat_stats.allowed=true;ui.chat_stats.data=std::sync::Arc::new(v.clone());drop(ui);self.stats_menu(&s);},
   3 if ty=="statisticalGraphData"||ty=="statisticalGraphError"=>{self.stats_graph(&s,&p.label,v);self.stats_menu(&s);},
   _=>{self.ui.borrow_mut().chat_stats=State::default();self.alert("Telegram не подтвердил права или доступность статистики.");}
  }true
 }
 unsafe fn stats_menu(&self,s:&Scope){
    loop{
      if !self.stats_guard(s){return}
      let data=self.ui.borrow().chat_stats.data.clone();let mut items=vec![(1,"Основные показатели".into()),(2,"Участники и публикации".into()),(0,String::new())];
      for (i,(key,label)) in GRAPHS.iter().enumerate(){if data[*key].is_object(){items.push((100+i,(*label).into()));}}
      let g=self.geo.get();let old=self.busy.replace(true);let n=popup::show(self.hwnd,&items,g.s((g.w-380).max(g.side+15)),g.s(HEAD+8));self.busy.set(old||self.locked.get());
      if !self.stats_guard(s){return}
      if n==0{self.ui.borrow_mut().chat_stats=State::default();return}
      if n==1{let guard=||self.stats_guard(s);let old=self.busy.replace(true);modal::rich_preview(self.hwnd,"Статистика Telegram",&summary(&data),&Value::Null,None,None,&guard);self.busy.set(old||self.locked.get());continue}
      if n==2{self.stats_rows(s,&data);continue}
      let Some((key,label))=n.checked_sub(100).and_then(|i|GRAPHS.get(i))else{return};
      let graph=&data[*key];
      if graph["@type"]=="statisticalGraphAsync"{let Some(token)=graph["token"].as_str().filter(|t|!t.is_empty()&&t.len()<=4096)else{self.alert("Некорректный токен графика.");continue};self.stats_request(s,3,label,json!({"@type":"getStatisticalGraph","chat_id":s.chat,"token":token,"x":0}));return}
      self.stats_graph(s,label,graph);continue
    }
 }
 unsafe fn stats_rows(&self,s:&Scope,data:&Value){
    let mut groups=Vec::new();for(key,label,count)in [("top_senders","Авторы","sent_message_count"),("top_administrators","Администраторы: удалено сообщений","deleted_message_count"),("top_inviters","Пригласившие","added_member_count")]{
      for row in data[key].as_array().into_iter().flatten().take(500){let id=live::number(&row["user_id"]);let name=self.model.borrow().users.get(&id).cloned().unwrap_or_else(||"Участник Telegram".into());if let Some(n)=row[count].as_i64(){groups.push(format!("{label} · {}: {n}",crate::notice_data::safe_text(&name,80)));}}
    }
    for row in data["recent_interactions"].as_array().into_iter().flatten().take(500){let kind=match row["object_type"]["@type"].as_str(){Some("chatStatisticsObjectTypeMessage")=>"Публикация",Some("chatStatisticsObjectTypeStory")=>"История",_=>continue};
       let mut detail=vec![];for(k,label)in [("view_count","просмотров"),("forward_count","пересылок"),("reaction_count","реакций")]{if let Some(n)=row[k].as_i64(){detail.push(format!("{n} {label}"));}}if !detail.is_empty(){groups.push(format!("{kind} · {}",detail.join(" · ")));}
    }
    if groups.is_empty(){self.alert("Telegram не предоставил детализацию.");return}
    let mut page=0;loop{if !self.stats_guard(s){return}let items=groups.iter().skip(page*16).take(16).enumerate().map(|(i,row)|(100+i,row.clone())).chain(if page>0{Some((1,"← Предыдущая".into()))}else{None}).chain(if (page+1)*16<groups.len(){Some((2,"Следующая →".into()))}else{None}).collect::<Vec<_>>();let g=self.geo.get();let old=self.busy.replace(true);let n=popup::show(self.hwnd,&items,g.s((g.w-420).max(g.side+15)),g.s(HEAD+8));self.busy.set(old||self.locked.get());match n{1=>page=page.saturating_sub(1),2=>page+=1,_=>return}}
 }
 unsafe fn stats_graph(&self,s:&Scope,label:&str,v:&Value){
    if !self.stats_guard(s){return}if v["@type"]=="statisticalGraphError"{self.alert(v["error_message"].as_str().unwrap_or("Telegram не предоставил график."));return}
    let Some(chart)=v["json_data"].as_str().and_then(crate::stats_chart::parse)else{self.alert("Формат графика не поддерживается или Telegram вернул неполные данные.");return};
    let mut page=0;loop{if !self.stats_guard(s){return}let guard=||self.stats_guard(s);let text=chart.text(page);let old=self.busy.replace(true);let next=modal::chart_preview(self.hwnd,label,&text,&chart,(page+1)*16<chart.x.len(),&guard);self.busy.set(old||self.locked.get());if !next||(page+1)*16>=chart.x.len(){break}page+=1;}
 }
}
#[cfg(test)]mod tests{use super::*;#[test]fn summary_never_fabricates_missing_metrics(){let q=summary(&json!({"member_count":{"value":15.,"previous_value":10.,"growth_rate_percentage":50.}}));assert!(q.contains("15.00"));assert!(q.contains("+50.00%"));assert!(!q.contains("Сообщения:"));}}
