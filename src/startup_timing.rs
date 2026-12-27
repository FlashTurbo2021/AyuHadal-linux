//! Explicit --startup-timing diagnostics. Only one current generation of
//! numeric elapsed times is retained in process memory. No profile IDs,
//! user names, messages, credentials, file paths or wall-clock timestamps.
use super::*;
use std::{cell::{Cell,RefCell},time::Instant,io::Write};
use serde_json::{json,Value};

#[derive(Clone,Copy)]pub(crate) enum Span{Main,Aux,Fence,Bot,Apply,Finalize,Prepare}
impl Span{fn index(self)->usize{self as usize}}
#[derive(Clone,Copy)]pub(crate) struct Ticket{generation:u64,start:Instant}
#[derive(Default)]struct Boot{created:Option<f64>,shown:Option<f64>}
struct Run{
 generation:u64,started:Instant,boot:bool,identified:Option<f64>,
 attempts:u32,parts:[Option<f64>;7],restore_end:Option<f64>,
 restore_ok:Option<bool>,aux_fail_closed:Option<bool>,bot_history_read_failed:Option<bool>,
 first_list:Option<f64>,first_history:Option<f64>,first_editor:Option<f64>,
}
#[derive(Default)]struct Timeline{process:Option<Instant>,boot:Boot,next:u64,run:Option<Run>}
impl Timeline{
 fn connect(&mut self,now:Instant){
    self.next=self.next.wrapping_add(1).max(1);
    self.run=Some(Run{generation:self.next,started:now,boot:self.next==1,identified:None,attempts:0,parts:[None;7],restore_end:None,restore_ok:None,aux_fail_closed:None,bot_history_read_failed:None,first_list:None,first_history:None,first_editor:None});
 }
 fn ticket(&self,now:Instant)->Option<Ticket>{self.run.as_ref().map(|r|Ticket{generation:r.generation,start:now})}
 fn finish(&mut self,t:Ticket,span:Span,now:Instant){if let Some(r)=self.run.as_mut().filter(|r|r.generation==t.generation){let n=ms(t.start,now);let slot=&mut r.parts[span.index()];*slot=Some(slot.unwrap_or(0.0)+n);}}
 fn reset_profile(&mut self){if self.run.take().is_some(){self.boot=Boot::default();self.process=None;}}
 fn lock(&mut self){self.reset_profile();self.boot=Boot::default();self.process=None;self.next=self.next.max(1);}
 fn report(&self)->Option<(u64,Value)>{
    let r=self.run.as_ref()?;
    Some((r.generation,json!({
        "schema":1,"generation":r.generation,"origin":if r.boot{"first_profile_after_process_start"}else{"profile_connect"},
        "process_to_window_create_ms":if r.boot{self.boot.created}else{None},"process_to_window_show_ms":if r.boot{self.boot.shown}else{None},
        "profile_connect_to_get_me_ms":r.identified,"restore_attempts":r.attempts,
        "read_decode_ms":{"resume":r.parts[0],"aux":r.parts[1],"fence":r.parts[2],"bot_history":r.parts[3]},
        "apply_parsed_resume_ms":r.parts[4],"finalize_restore_ms":r.parts[5],"prepare_local_state_worker_ms":r.parts[6],
        "profile_connect_to_restore_end_ms":r.restore_end,"main_restore_ok":r.restore_ok,"aux_fail_closed":r.aux_fail_closed,"bot_history_read_failed":r.bot_history_read_failed,
        "profile_connect_to_first_visible_chat_list_ms":r.first_list,
        "profile_connect_to_first_ready_history_paint_ms":r.first_history,
        "profile_connect_to_first_visible_writable_editor_ms":r.first_editor,
        "measurement_note":"Missing milestones are null. Editor readiness is not hardware input latency. Read/decode spans include disk, DPAPI and JSON parsing. Disk and profile preparation run off the UI thread."
    })))
 }
}
fn ms(start:Instant,end:Instant)->f64{end.saturating_duration_since(start).as_secs_f64()*1000.0}
thread_local!{
 static ENABLED:Cell<bool>=const{Cell::new(false)};
 static TRACE:RefCell<Timeline>=RefCell::new(Timeline::default());
}
fn enabled()->bool{ENABLED.with(Cell::get)}
pub(crate) fn begin(process:Instant){ENABLED.with(|v|v.set(true));TRACE.with(|t|*t.borrow_mut()=Timeline{process:Some(process),..Default::default()});}
pub(crate) fn created(){if enabled(){TRACE.with(|t|{let mut t=t.borrow_mut();t.boot.created=t.process.map(|p|ms(p,Instant::now()));});}}
pub(crate) fn shown(){if enabled(){TRACE.with(|t|{let mut t=t.borrow_mut();t.boot.shown=t.process.map(|p|ms(p,Instant::now()));});}}
pub(crate) fn connect(){if enabled(){TRACE.with(|t|t.borrow_mut().connect(Instant::now()));}}
pub(crate) fn clear(){if enabled(){TRACE.with(|t|t.borrow_mut().reset_profile());}}
pub(crate) fn lock(){if enabled(){TRACE.with(|t|t.borrow_mut().lock());}}
pub(crate) fn identified(){if enabled(){TRACE.with(|t|if let Some(r)=t.borrow_mut().run.as_mut(){if r.identified.is_none(){r.identified=Some(ms(r.started,Instant::now()));}});}}
pub(crate) fn resume_begin()->Option<Ticket>{
 if !enabled(){return None}
 TRACE.with(|t|{let mut t=t.borrow_mut();let r=t.run.as_mut()?;r.attempts=r.attempts.saturating_add(1);r.parts=[None;7];r.restore_end=None;r.restore_ok=None;r.aux_fail_closed=None;r.bot_history_read_failed=None;r.first_list=None;r.first_history=None;r.first_editor=None;Some(Ticket{generation:r.generation,start:Instant::now()})})
}
pub(crate) fn timer()->Option<Ticket>{if !enabled(){return None}TRACE.with(|t|t.borrow().ticket(Instant::now()))}
pub(crate) fn finish_elapsed(ticket:Option<Ticket>,span:Span,elapsed:std::time::Duration){if let Some(ticket)=ticket{TRACE.with(|t|t.borrow_mut().finish(ticket,span,ticket.start+elapsed));}}
pub(crate) fn finish(ticket:Option<Ticket>,span:Span){if let Some(ticket)=ticket{TRACE.with(|t|t.borrow_mut().finish(ticket,span,Instant::now()));}}
pub(crate) fn resume_done(ticket:Option<Ticket>,ok:bool,fail_closed:Option<bool>,bot_read_failed:Option<bool>){
 if let Some(ticket)=ticket{TRACE.with(|t|if let Some(r)=t.borrow_mut().run.as_mut().filter(|r|r.generation==ticket.generation){
    r.restore_end=Some(ms(r.started,Instant::now()));r.restore_ok=Some(ok);r.aux_fail_closed=fail_closed;r.bot_history_read_failed=bot_read_failed;
 });}
}
fn first_needed(history:bool)->bool{enabled()&&TRACE.with(|t|t.borrow().run.as_ref().is_some_and(|r|r.restore_ok==Some(true)&&if history{r.first_history.is_none()}else{r.first_editor.is_none()}))}
fn first(history:bool){TRACE.with(|t|if let Some(r)=t.borrow_mut().run.as_mut(){
 let slot=if history{&mut r.first_history}else{&mut r.first_editor};
 if slot.is_none(){*slot=Some(ms(r.started,Instant::now()));}
});}
pub(crate) unsafe fn editor_ready(app:&App){
 if !first_needed(false)||app.locked.get()||IsWindowVisible(app.editor)==0||IsIconic(app.hwnd)!=0{return}
 let ready=app.model.try_borrow().is_ok_and(|m|m.ready&&!m.demo)
   &&app.resume.try_borrow().is_ok_and(|r|r.loaded&&!r.load_failed);
 if ready&&app.ui.try_borrow().is_ok_and(|ui|ui.edit.as_ref().is_none_or(|e|!e.sending))&&app.show_editor(){first(false);}
}
pub(crate) unsafe fn painted(app:&App,area:RECT){
 editor_ready(app);
 if !enabled() || app.locked.get() || app.panel.open() || app.contact_is_open()
    || app.picker_open() || IsWindowVisible(app.hwnd)==0 || IsIconic(app.hwnd)!=0 {return}
 let Ok(m)=app.model.try_borrow()else{return};
 if !m.ready || m.demo || !app.resume.try_borrow().is_ok_and(|r|r.loaded&&!r.load_failed) {return}
 let g=app.geo.get();
 if !m.order.is_empty() && area.left<g.s(g.side) && area.bottom>g.s(m.chat_list_top()) {
    TRACE.with(|t|if let Some(r)=t.borrow_mut().run.as_mut() {
        if r.first_list.is_none() && r.restore_ok==Some(true) {r.first_list=Some(ms(r.started,Instant::now()));}
    });
 }
 if !first_needed(true) || !m.selected().is_some_and(|c|!c.loading)
    || !app.ui.try_borrow().is_ok_and(|ui|ui.zoom.is_none()&&!ui.history.pending()){return}
 let history=app.history_region(&m);
 if area.left<history.right&&area.right>history.left&&area.top<history.bottom&&area.bottom>history.top{first(true);}
}
pub(crate) fn available()->bool{enabled()&&TRACE.with(|t|t.borrow().run.is_some())}
pub(crate) unsafe fn export(app:&App){
 if app.locked.get(){return}
 let Some((generation,report))=TRACE.with(|t|t.borrow().report())else{return};
 let Ok(bytes)=serde_json::to_vec_pretty(&report)else{return};
 let path=match file_ui::destination(app.hwnd,"hadal-startup-timing.json"){Ok(Some(path))=>path,Ok(None)=>return,Err(e)=>{app.alert(&e);return}};
 if app.locked.get()||!TRACE.with(|t|t.borrow().run.as_ref().is_some_and(|r|r.generation==generation)){return}
 let target=std::path::Path::new(&path);
 use std::path::{Component,Prefix};
 let mut parts=target.components();
 if !matches!(parts.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))||
    !matches!(parts.next(),Some(Component::RootDir))||!parts.all(|p|matches!(p,Component::Normal(_)))||
    target.extension().and_then(|s|s.to_str()).is_none_or(|s|!s.eq_ignore_ascii_case("json")){
    app.alert("Выбери локальный файл JSON.");return
 }
 let Some(parent)=target.parent()else{return};
 let Ok(_locks)=crate::update_winfile::lock_dirs(parent)else{app.alert("Папка недоступна или её безопасность не удалось проверить.");return};
 let result=std::fs::OpenOptions::new().create_new(true).write(true).open(target).and_then(|mut file|{file.write_all(&bytes)?;file.sync_all()});
 if let Err(e)=result{app.alert(&format!("Не удалось сохранить замер запуска. {e}"));}
}
#[cfg(test)]
#[test]
fn startup_generation_drops_stale_spans_and_keeps_elapsed_order(){
 use std::time::Duration;
 let now=Instant::now();
 let mut t=Timeline{process:Some(now),..Default::default()};
 t.boot.created=Some(2.0);t.boot.shown=Some(4.0);
 t.connect(now+Duration::from_millis(3));
 let old=t.ticket(now+Duration::from_millis(6)).unwrap();
 t.finish(old,Span::Main,now+Duration::from_millis(9));
 let r=t.run.as_mut().unwrap();r.identified=Some(2.0);r.restore_end=Some(9.0);r.first_history=Some(15.0);
 let (_,report)=t.report().unwrap();
 assert!((report["read_decode_ms"]["resume"].as_f64().unwrap()-3.0).abs()<0.001);
 assert_eq!(report["process_to_window_create_ms"],2.0);
 assert!(report["profile_connect_to_get_me_ms"].as_f64().unwrap()<=report["profile_connect_to_restore_end_ms"].as_f64().unwrap());
 assert!(report["profile_connect_to_restore_end_ms"].as_f64().unwrap()<=report["profile_connect_to_first_ready_history_paint_ms"].as_f64().unwrap());
 t.reset_profile();assert!(t.report().is_none());
 t.connect(now+Duration::from_millis(20));
 t.finish(old,Span::Main,now+Duration::from_millis(25));
 let (_,next)=t.report().unwrap();assert_eq!(next["generation"],2);
 assert!(next["read_decode_ms"]["resume"].is_null());assert!(next["process_to_window_create_ms"].is_null());
 t.lock();assert!(t.report().is_none());
}

#[cfg(test)]
pub(crate) fn snapshot() -> Value {
    TRACE.with(|trace| trace.borrow().report().expect("profile tracing enabled").1)
}
