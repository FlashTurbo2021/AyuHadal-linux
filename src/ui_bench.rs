//! Opt-in foreground synthetic UI benchmark. No live profile, TDLib, bridge,
//! clipboard, background service or system configuration is opened.
use super::*;
use serde_json::json;
use std::{cell::RefCell,io::Write,time::{Duration,Instant}};
#[derive(Clone,Copy)]pub enum Phase{Render,Accessibility,History,Corner}
#[derive(Default,Clone)]struct Counts{render:f64,access:f64,history:f64,backing:u64,build:u64,skip:u64,hits:u64,miss:u64,resize:u64,scroll:u64,editor_paint:u64,history_paint:u64,history_draw:u64,corner_ms:f64,pill_calls:u64,fill_calls:u64,corner_tiles:u64,font_sets:u64}
thread_local!{static ACTIVE:RefCell<Option<Counts>>=const{RefCell::new(None)};static MODE:std::cell::Cell<u8>=const{std::cell::Cell::new(0)};}
// User-started fixed-size live aggregates. No payloads, key values, names,
// file paths, profile identifiers, raw timestamps or message content retained.
const LIVE_DURATION:Duration=Duration::from_secs(30);
const INPUT_MS:[u64;13]=[1,2,4,8,16,32,64,128,250,500,1000,2000,u64::MAX];
struct LiveProfile{started:Instant,counts:Counts,pending:Option<Instant>,histogram:[u64;13],coalesced:u64}
impl LiveProfile{
 fn active(&self)->bool{self.started.elapsed()<LIVE_DURATION}
 fn change(&mut self,now:Instant){if self.pending.is_some(){self.coalesced+=1}else{self.pending=Some(now)}}
 fn paint(&mut self,now:Instant){
    if let Some(start)=self.pending.take(){
        let ms=now.saturating_duration_since(start).as_millis();
        let bin=INPUT_MS.iter().position(|&limit|ms<=u128::from(limit)).unwrap_or(INPUT_MS.len()-1);
        self.histogram[bin]+=1;
    }
 }
}
thread_local!{static LIVE:RefCell<Option<LiveProfile>>=const{RefCell::new(None)};}
fn mode()->u8{
 let mut mode=MODE.with(std::cell::Cell::get);
 if mode==2&&!LIVE.with(|p|p.borrow().as_ref().is_some_and(LiveProfile::active)){MODE.with(|v|v.set(0));mode=0;}
 mode
}
fn enabled()->bool{mode()!=0}
fn bump(f:impl FnOnce(&mut Counts)){
 match mode(){
  1=>ACTIVE.with(|c|if let Ok(mut c)=c.try_borrow_mut(){if let Some(c)=c.as_mut(){f(c)}}),
  2=>LIVE.with(|p|if let Ok(mut p)=p.try_borrow_mut(){if let Some(p)=p.as_mut(){f(&mut p.counts)}}),
  _=>{},
 }
}
pub fn live_start(){LIVE.with(|p|p.replace(Some(LiveProfile{started:Instant::now(),counts:Counts::default(),pending:None,histogram:[0;13],coalesced:0})));MODE.with(|m|m.set(2));}
pub fn live_clear(){LIVE.with(|p|p.replace(None));if MODE.with(std::cell::Cell::get)==2{MODE.with(|m|m.set(0));}}
pub fn live_status()->u8{LIVE.with(|p|match p.borrow().as_ref(){Some(v) if v.active()=>1,Some(_)=>2,None=>0})}
pub fn live_change(){if mode()!=2{return}LIVE.with(|p|if let Some(p)=p.borrow_mut().as_mut().filter(|p|p.active()){p.change(Instant::now());})}
fn live_paint(){if mode()!=2{return}LIVE.with(|p|if let Some(p)=p.borrow_mut().as_mut().filter(|p|p.active()){p.paint(Instant::now());})}
fn live_report()->Option<serde_json::Value>{
 LIVE.with(|p|{
    let p=p.borrow();
    let p=p.as_ref().filter(|p|!p.active())?;
    let c=&p.counts;
    Some(json!({
       "schema":1,"duration_seconds":30,
       "latency_definition":"composer EN_CHANGE notification to subsequent native editor WM_PAINT; coalesced changes counted separately",
       "input_histogram_upper_ms":[1,2,4,8,16,32,64,128,250,500,1000,2000,null],
       "input_histogram_counts":p.histogram,"coalesced_changes":p.coalesced,
       "unpainted_change_at_deadline":p.pending.is_some(),
       "timing_ms":{"render":c.render,"accessibility":c.access,"history":c.history,"rounded_corners":c.corner_ms},
       "counts":{"history_draw_calls":c.history_draw,"history_paints":c.history_paint,"editor_paints":c.editor_paint,
          "accessibility_builds":c.build,"accessibility_unchanged_skips":c.skip,"rich_raster_hits":c.hits,
          "rich_raster_misses":c.miss,"resize_posts":c.resize,"backing_allocations":c.backing,"scroll_changes":c.scroll,
          "pill_calls":c.pill_calls,"fill_calls":c.fill_calls,"corner_dib_calls":c.corner_tiles,"font_sets_created":c.font_sets}
    }))
 })
}
pub unsafe fn live_export(app:&App){
 if app.locked.get(){return}
 let Some(report)=live_report() else{return};
 let Ok(bytes)=serde_json::to_vec_pretty(&report) else{return};
 match file_ui::destination(app.hwnd,"hadal-ui-profile.json"){
    Ok(Some(path))=>{
        if app.locked.get()||live_status()!=2{return}
        let target=std::path::Path::new(&path);
        use std::path::{Component,Prefix};
        let mut parts=target.components();
        if !matches!(parts.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))||
           !matches!(parts.next(),Some(Component::RootDir))||!parts.all(|p|matches!(p,Component::Normal(_)))||
           target.extension().and_then(|s|s.to_str()).is_none_or(|s|!s.eq_ignore_ascii_case("json")){
            app.alert("Select a local JSON file.");return
        }
        let Some(parent)=target.parent()else{return};
        let Ok(_locks)=crate::update_winfile::lock_dirs(parent)else{app.alert("The destination folder is unavailable or unsafe.");return};
        let result=std::fs::OpenOptions::new().create_new(true).write(true).open(target).and_then(|mut file|{file.write_all(&bytes)?;file.sync_all()});
        if let Err(e)=result{app.alert(&format!("Profile export failed: {e}"));}
    },Ok(None)=>{},Err(e)=>app.alert(&e),
 }
}
fn counters()->Counts{ACTIVE.with(|c|c.borrow().clone().unwrap_or_default())}
pub struct Measure{phase:Phase,start:Option<Instant>}
pub fn measure(phase:Phase)->Measure{Measure{phase,start:enabled().then(Instant::now)}}
impl Drop for Measure{fn drop(&mut self){if let Some(start)=self.start{let ms=start.elapsed().as_secs_f64()*1000.;bump(|c|match self.phase{Phase::Render=>c.render+=ms,Phase::Accessibility=>c.access+=ms,Phase::History=>{c.history+=ms;c.history_draw+=1},Phase::Corner=>c.corner_ms+=ms})}}}
pub fn scroll_changed(){bump(|c|c.scroll+=1)}pub fn resize_post(){bump(|c|c.resize+=1)}pub fn backing_alloc(){bump(|c|c.backing+=1)}pub fn accessible_build(){bump(|c|c.build+=1)}pub fn accessible_skip(){bump(|c|c.skip+=1)}pub fn rich_raster(hit:bool){bump(|c|if hit{c.hits+=1}else{c.miss+=1})}
pub fn gdi_pill(){bump(|c|c.pill_calls+=1)}
pub fn gdi_fill(){bump(|c|c.fill_calls+=1)}
pub fn gdi_corner_tile(){bump(|c|c.corner_tiles+=1)}
pub fn gdi_font_set(){bump(|c|c.font_sets+=1)}
pub unsafe fn editor_painted(){if enabled(){if mode()==1{GdiFlush();}bump(|c|c.editor_paint+=1);live_paint();}}
pub unsafe fn history_painted(app:&App,area:RECT){if !enabled(){return}let r=app.history_region(&app.model.borrow());if area.left<r.right&&area.right>r.left&&area.top<r.bottom&&area.bottom>r.top{if mode()==1{GdiFlush();}bump(|c|c.history_paint+=1)}}
unsafe fn pump(){let mut msg:MSG=zeroed();let mut n=0;while n<256&&PeekMessageW(&mut msg,null_mut(),0,0,PM_REMOVE)!=0{if msg.message==WM_QUIT{break}TranslateMessage(&msg);DispatchMessageW(&msg);n+=1;}}
unsafe fn until(deadline:Instant,condition:impl Fn()->bool)->bool{while Instant::now()<deadline{pump();if condition(){return true}std::thread::sleep(Duration::from_millis(1));}false}
fn percentile(data:&[f64],p:f64)->Option<f64>{if data.is_empty(){return None}let mut x=data.to_vec();x.sort_by(f64::total_cmp);Some(x[((x.len()as f64*p).ceil()as usize).saturating_sub(1).min(x.len()-1)])}
unsafe fn cpu()->Option<f64>{use windows_sys::Win32::System::Threading::{GetCurrentProcess,GetProcessTimes};let(mut create,mut exit,mut kernel,mut user)=(zeroed(),zeroed(),zeroed(),zeroed());if GetProcessTimes(GetCurrentProcess(),&mut create,&mut exit,&mut kernel,&mut user)==0{return None}let n=|x:FILETIME|((u64::from(x.dwHighDateTime)<<32)|u64::from(x.dwLowDateTime))as f64/10000.;Some(n(kernel)+n(user))}
#[path="ui_bench_extended.rs"]mod extended;
pub unsafe fn run(path:&std::path::Path,scenario:&str,mode:&str,width:i32,height:i32)->Result<(),String>{
 if matches!(scenario,"deep-history"|"media-history"|"mixed-composer"|"emoji-picker"|"visible-idle"|"memory-mixed"){return extended::run(path,scenario,mode,width,height)}
 if !(800..=1800).contains(&width)||!(600..=1300).contains(&height)||!path.is_absolute()||path.exists()||!matches!(scenario,"short"|"long"|"history"|"composer-steady"|"repaint"|"hidden-idle")||!matches!(mode,"flat"|"static"|"motion")||(matches!(scenario,"composer-steady"|"repaint")&&mode=="motion")||(scenario=="hidden-idle"&&mode!="motion"){return Err("Invalid benchmark arguments or destination already exists".into())}
 let create_started=Instant::now();let app=create().map_err(|e|format!("CreateWindow: {e}"))?;let create_ms=create_started.elapsed().as_secs_f64()*1000.;let dpi=app.geo.get().dpi;let mut rc=RECT{left:0,top:0,right:scale(width,dpi),bottom:scale(height,dpi)};AdjustWindowRectExForDpi(&mut rc,STYLE,0,0,dpi as u32);SetWindowPos(app.hwnd,null_mut(),0,0,rc.right-rc.left,rc.bottom-rc.top,SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE);let mut prefs=profiles::Settings::default();prefs.wallpaper=if mode=="flat"{0}else{1};prefs.motion=mode=="motion";prefs.resource_profile=0;prefs.build_quiet=false;app.preferences.set(prefs);app.model.borrow_mut().wallpaper=prefs.wallpaper;app.update_fonts();
 {let mut m=app.model.borrow_mut();let chat=m.chats.get_mut(0).ok_or("No demo chat")?;chat.recent=(1..=100).map(|i|{let body=if i%9==0{format!("Синтетический длинный пост №{i}: {}", "русский текст English 😀 ссылка https://example.org/ ".repeat(26))}else{format!("Тестовое сообщение №{i} • русский English 😀 العربية")};model::Line{data:dialogs::Message{id:i as i64,out:i%2==0,plain:true,text:body.clone(),..Default::default()},time:"12:34".into(),body}}).collect();m.history_version=m.history_version.wrapping_add(1);}
 // The app remains in native demo mode, never startup()/profile operations.
 app.active.set(true);ShowWindow(app.hwnd,SW_SHOWNORMAL);app.relayout();app.input_visible();app.sync_motion();SetFocus(app.editor);let event_count=if matches!(scenario,"composer-steady"|"repaint"){100}else if scenario=="hidden-idle"{0}else{80};let composing=matches!(scenario,"short"|"long"|"composer-steady");let baseline=if scenario=="composer-steady"{"one\ntwo\nthree ".into()}else if scenario=="long"{"Большой русский пост 😀 English https://example.org/\n".repeat(335)}else{"Короткий тестовый черновик".into()};if composing{app.update_input(&accounts::wide(&baseline));editor_end(app.editor);}
 ACTIVE.with(|c|c.replace(Some(Counts::default())));MODE.with(|m|m.set(1));let first=Instant::now();InvalidateRect(app.hwnd,null(),0);UpdateWindow(app.hwnd);let cold=until(Instant::now()+Duration::from_secs(8),||!app.ui.borrow().history.pending());let cold_ms=first.elapsed().as_secs_f64()*1000.;let before_reads=editor_snapshot::reads();let started=Instant::now();let cpu0=cpu();
 let initial_text=if composing{get_text_native(app.editor)}else{String::new()};
 let baseline_ok=initial_text.replace("\r\n","\n").replace('\r',"\n")==baseline;
 let start_extra=app.geo.get().extra;
 let warm_before=counters();
 let mut steady_geometry=true;
 if scenario=="hidden-idle"{
    ShowWindow(app.hwnd,SW_HIDE);app.active.set(false);app.sync_motion();pump();
 }
 let clock0=app.clock.borrow().ticks;
 let hidden_before=counters();
 if scenario=="hidden-idle" {
    let end=Instant::now()+Duration::from_secs(2);
    while Instant::now()<end{pump();std::thread::sleep(Duration::from_millis(5));}
 }

 let mut samples=Vec::new();let mut timeouts=0;let mut failed_events=Vec::new();for i in 0..event_count{
  let c=counters();let pre_reads=editor_snapshot::reads();let t=Instant::now();let ok=if scenario=="repaint"{
    let r=app.history_region(&app.model.borrow());
    InvalidateRect(app.hwnd,&r,0);UpdateWindow(app.hwnd);
    until(t+Duration::from_secs(2),||counters().history_paint>c.history_paint)
  }else if scenario=="history"{let g=app.geo.get();let mut pt=POINT{x:g.s(g.side+40),y:g.s(HEAD+100)};ClientToScreen(app.hwnd,&mut pt);let delta:i16=if i%2==0{120}else{-120};let wp=(delta as u16 as usize)<<16;let lp=(pt.x as u16 as usize)|((pt.y as u16 as usize)<<16);PostMessageW(app.hwnd,WM_MOUSEWHEEL,wp,lp as isize)!=0&&until(t+Duration::from_secs(2),||{let n=counters();n.scroll>c.scroll&&n.history_paint>c.history_paint})}else{PostMessageW(app.editor,WM_CHAR,if scenario=="composer-steady"{'i' as usize}else{'x' as usize},1)!=0&&until(t+Duration::from_secs(2),||{let n=counters();n.editor_paint>c.editor_paint&&editor_snapshot::reads()>pre_reads})};if app.geo.get().extra!=start_extra{steady_geometry=false}if ok{samples.push(t.elapsed().as_secs_f64()*1000.)}else{timeouts+=1;let n=counters();failed_events.push(json!({"index":i,"editor_paints":n.editor_paint.saturating_sub(c.editor_paint),"native_reads":editor_snapshot::reads().saturating_sub(pre_reads),"scroll_changes":n.scroll.saturating_sub(c.scroll),"history_paints":n.history_paint.saturating_sub(c.history_paint)}));}if timeouts>=5{break}}
 let text_verified=!composing||(baseline_ok&&get_text_native(app.editor)==format!("{initial_text}{}",if scenario=="composer-steady"{"i".repeat(event_count)}else{"x".repeat(event_count)}));
 let elapsed=started.elapsed().as_secs_f64()*1000.;let process_cpu=cpu().zip(cpu0).map(|(a,b)|(a-b).max(0.));let c=counters();
 let g=app.geo.get();let history=app.history_region(&app.model.borrow());let motion_ticks=app.clock.borrow().ticks.saturating_sub(clock0);let effective=app.preferences.get().effective_motion();
 let warm_draws=c.history_draw.saturating_sub(warm_before.history_draw);
 let warm_paints=c.history_paint.saturating_sub(warm_before.history_paint);
 let warm_msaa_builds=c.build.saturating_sub(warm_before.build);
 let warm_msaa_skips=c.skip.saturating_sub(warm_before.skip);
 let mode_ok=if scenario=="hidden-idle"{effective&&motion_ticks==0&&c.history_paint==hidden_before.history_paint&&IsWindowVisible(app.hwnd)==0}
 else{mode=="motion"&&effective&&motion_ticks>0||mode!="motion"&&!effective&&motion_ticks==0};
 let invariant=match scenario{
    "composer-steady"=>start_extra>0&&steady_geometry&&warm_draws==0&&warm_paints==0,
    "repaint"=>warm_msaa_builds==0&&warm_msaa_skips>=event_count as u64,
    _=>true,
 };
 let valid=text_verified&&cold&&samples.len()==event_count&&timeouts==0&&mode_ok&&invariant;
 let mut report=json!({"scenario":scenario,"motion":mode,"valid":valid,"dpi":g.dpi,"window_logical":[g.w,g.h],"history_physical":[history.right-history.left,history.bottom-history.top],"loaded_rows":100,"draft_utf16":baseline.encode_utf16().count(),"cold_layout_ms":cold_ms,"first_input_ms":samples.first(),"warm_p50_ms":percentile(samples.get(1..).unwrap_or(&[]),0.50),"warm_p95_ms":percentile(samples.get(1..).unwrap_or(&[]),0.95),"warm_p99_ms":percentile(samples.get(1..).unwrap_or(&[]),0.99),"samples_ms":samples,"timeouts":timeouts,"failed_events":failed_events,"text_verified":text_verified,"process_cpu_ms":process_cpu,"cpu_one_core_percent":process_cpu.map(|x|100.*x/elapsed.max(1.)),"native_composer_reads":editor_snapshot::reads().saturating_sub(before_reads),"resize_posts":c.resize,"motion_ticks":motion_ticks,"effective_motion":effective,"backing_allocations":c.backing,"accessibility_builds":c.build,"accessibility_unchanged_skips":c.skip,"rich_raster_hits":c.hits,"rich_raster_misses":c.miss,"render_ms_total":c.render,"accessibility_ms_total":c.access,"history_ms_total":c.history});for (key,value) in [("synthetic_create_window_ms",json!(create_ms)),("corner_ms_total",json!(c.corner_ms)),("pill_calls",json!(c.pill_calls)),("fill_calls",json!(c.fill_calls)),("corner_dib_calls",json!(c.corner_tiles)),("font_sets_created",json!(c.font_sets)),("history_draw_calls_total",json!(c.history_draw)),("warm_history_draw_calls",json!(warm_draws)),("warm_history_paints",json!(warm_paints)),("warm_msaa_builds",json!(warm_msaa_builds)),("warm_msaa_unchanged_skips",json!(warm_msaa_skips)),("expected_events",json!(event_count)),("composer_geometry_unchanged",json!(steady_geometry)),("scenario_invariant",json!(invariant)),("hidden_history_paints",json!(c.history_paint.saturating_sub(hidden_before.history_paint)))]{report[key]=value;}
 MODE.with(|m|m.set(0));ACTIVE.with(|c|c.replace(None));KillTimer(app.hwnd,options::WALL_CLOCK);DestroyWindow(app.hwnd);let mut f=std::fs::OpenOptions::new().create_new(true).write(true).open(path).map_err(|e|e.to_string())?;let bytes=serde_json::to_vec_pretty(&report).map_err(|e|e.to_string())?;f.write_all(&bytes).map_err(|e|e.to_string())?;f.sync_all().map_err(|e|e.to_string())?;if valid{Ok(())}else{Err("Invalid or timed-out UI benchmark; see report.".into())}
}

#[cfg(test)]
#[test]
fn live_profile_bins_coalesced_changes_without_payload(){
 let base=Instant::now();
 let mut p=LiveProfile{started:base,counts:Counts::default(),pending:None,histogram:[0;13],coalesced:0};
 p.change(base);p.change(base+Duration::from_millis(3));
 p.paint(base+Duration::from_millis(13));
 assert_eq!(p.coalesced,1);assert_eq!(p.histogram[4],1);
 p.paint(base+Duration::from_millis(20));
 assert_eq!(p.histogram.iter().sum::<u64>(),1);
 assert!(p.pending.is_none());
}
