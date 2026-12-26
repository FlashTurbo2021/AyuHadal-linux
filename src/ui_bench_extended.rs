//! Candidate-only extended viewport/decode workloads. Never modify/rebuild a
//! public baseline to obtain these scenarios. The measured candidate keeps
//! the original --ui-bench cases unchanged.
use super::*;
use serde_json::Value;
use std::path::Path;
const ROWS:usize=300;
#[repr(C)]struct MemoryCounters{cb:u32,faults:u32,peak_ws:usize,ws:usize,peak_paged:usize,paged:usize,peak_nonpaged:usize,nonpaged:usize,pagefile:usize,peak_pagefile:usize,private:usize}
#[link(name="kernel32")]extern "system"{fn K32GetProcessMemoryInfo(process:windows_sys::Win32::Foundation::HANDLE,counters:*mut MemoryCounters,size:u32)->i32;}
unsafe fn phase(app:&App,start:Instant,name:&str)->Value{
 let mut counters:MemoryCounters=zeroed();counters.cb=std::mem::size_of::<MemoryCounters>()as u32;
 let ok=K32GetProcessMemoryInfo(windows_sys::Win32::System::Threading::GetCurrentProcess(),&mut counters,std::mem::size_of::<MemoryCounters>()as u32)!=0;
 let f=app.files.borrow();json!({"phase":name,"elapsed_ms":start.elapsed().as_secs_f64()*1000.,"private_bytes":ok.then_some(counters.private),"working_set_bytes":ok.then_some(counters.ws),"peak_commit_bytes":ok.then_some(counters.peak_pagefile),"picture":f.pictures.bench_counts(),"tgs":f.tgs.bench_counts(),"visible":IsWindowVisible(app.hwnd)!=0})
}
unsafe fn idle_for(duration:Duration){let deadline=Instant::now()+duration;while Instant::now()<deadline{pump();std::thread::sleep(Duration::from_millis(8));}}


#[link(name="user32")]extern "system"{
 fn OpenInputDesktop(flags:u32,inherit:i32,access:u32)->isize;
 fn GetThreadDesktop(thread:u32)->isize;
 fn GetUserObjectInformationW(object:isize,index:i32,buffer:*mut std::ffi::c_void,bytes:u32,needed:*mut u32)->i32;
 fn CloseDesktop(object:isize)->i32;
}
unsafe fn desktop_name(h:isize)->Option<String>{
 let mut buf=[0u16;256];let mut needed=0;
 if h==0||GetUserObjectInformationW(h,2,buf.as_mut_ptr().cast(),std::mem::size_of_val(&buf)as u32,&mut needed)==0{return None}
 Some(String::from_utf16_lossy(&buf[..buf.iter().position(|&n|n==0).unwrap_or(buf.len())]))
}
unsafe fn private_desktop()->bool{
 let own=GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
 let visible=OpenInputDesktop(0,0,1);if visible==0{return false}
 let names=desktop_name(own).zip(desktop_name(visible));CloseDesktop(visible);
 names.is_some_and(|(own,active)|own.starts_with("HadalBench_")&&own!=active)
}
fn local_fixture(path:&Path,name:&str,bytes:&[u8])->Result<media::File,String>{
 let p=path.join(name);std::fs::OpenOptions::new().create_new(true).write(true).open(&p).and_then(|mut f|f.write_all(bytes)).map_err(|e|e.to_string())?;
 Ok(media::File{path:p.into_os_string().into_string().map_err(|_|"fixture path must be Unicode")?,size:bytes.len()as i64,downloaded:bytes.len()as i64,..Default::default()})
}
fn fixtures(report:&Path,media:bool)->Result<Vec<crate::model::Line>,String>{
 let photos=if media{
     let dir=report.with_extension("synthetic-fixtures");std::fs::create_dir(&dir).map_err(|e|e.to_string())?;
     let mut photos=vec![];for i in 0..16{photos.push(local_fixture(&dir,&format!("photo-{i:02}.png"),include_bytes!("../fixtures/archive-original.png"))?)}
     let mut tgs=vec![];for i in 0..4{tgs.push(local_fixture(&dir,&format!("tgs-{i:02}.tgs"),include_bytes!("../fixtures/tgs-moving-dot.tgs"))?)}
     Some((photos,tgs))
 }else{None};
 Ok((1..=ROWS).map(|i|{
    let body=if i%9==0{format!("Синтетический пост №{i}: {}","русский текст English 😀 👩‍💻 ссылка https://example.org/ ".repeat(24))}else{format!("Сообщение №{i} • русский English 😀 👩‍💻")};
    let attachment=photos.as_ref().and_then(|(photos,tgs)|if i%7==0{
        Some(media::Attachment{file:tgs[(i/7)%tgs.len()].clone(),kind:"sticker".into(),width:128,height:128,sticker_tgs:true,..Default::default()})
    }else if i%5==0{
        let file=photos[(i/5)%photos.len()].clone();Some(media::Attachment{thumb:Some(file.clone()),file,kind:"photo".into(),width:384,height:256,caption:body.clone(),..Default::default()})
    }else{None});
    model::Line{data:dialogs::Message{id:i as i64,out:i%2==0,plain:attachment.is_none(),text:body.clone(),attachment:attachment.map(Box::new),..Default::default()},time:"12:34".into(),body}
 }).collect())
}
fn mixed()->(String,serde_json::Value,usize){
 let row="Жирный 😀 сайт https://t.me/demo · скрыто 👩‍💻\n";let row_units=row.encode_utf16().count();let n=10240usize.div_ceil(row_units);
 let text=row.repeat(n);let entities=(0..n).flat_map(|i|[
  json!({"@type":"textEntity","offset":i*row_units,"length":6,"type":{"@type":"textEntityTypeBold"}}),
  json!({"@type":"textEntity","offset":i*row_units+15,"length":17,"type":{"@type":"textEntityTypeTextUrl","url":"https://t.me/demo"}}),
  json!({"@type":"textEntity","offset":i*row_units+35,"length":4,"type":{"@type":"textEntityTypeSpoiler"}})
 ]).collect::<Vec<_>>();let fmt=json!({"text":text,"entities":entities});(text,fmt,(n/2)*row_units)
}
unsafe fn wheel(app:&App,x:i32,y:i32,delta:i16)->bool{
 let mut pt=POINT{x,y};if ClientToScreen(app.hwnd,&mut pt)==0{return false}
 let wp=(delta as u16 as usize)<<16;let lp=(pt.x as u16 as usize)|((pt.y as u16 as usize)<<16);
 PostMessageW(app.hwnd,WM_MOUSEWHEEL,wp,lp as isize)!=0
}
pub(super) unsafe fn run(path:&Path,scenario:&str,mode:&str,width:i32,height:i32)->Result<(),String>{
 if !private_desktop(){return Err("Extended benchmark requires its private inactive HadalBench_ desktop; no foreground fallback".into())}
 if !path.is_absolute()||path.exists()||!(800..=2200).contains(&width)||!(600..=1300).contains(&height)||!matches!(mode,"flat"|"static"|"motion")||scenario=="emoji-picker"&&mode=="motion"{return Err("Invalid extended benchmark arguments".into())}
 let mixed_memory=scenario=="memory-mixed";let media=scenario=="media-history"||mixed_memory;let rows=fixtures(path,media)?;
 let start=Instant::now();let app=create().map_err(|e|format!("CreateWindow: {e}"))?;let create_ms=start.elapsed().as_secs_f64()*1000.;
 let dpi=app.geo.get().dpi;let mut rc=RECT{left:0,top:0,right:scale(width,dpi),bottom:scale(height,dpi)};
 AdjustWindowRectExForDpi(&mut rc,STYLE,0,0,dpi as u32);SetWindowPos(app.hwnd,null_mut(),0,0,rc.right-rc.left,rc.bottom-rc.top,SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE);
 let mut prefs=profiles::Settings::default();prefs.wallpaper=if mode=="flat"{0}else{1};prefs.motion=mode=="motion";prefs.resource_profile=0;prefs.build_quiet=false;prefs.text_scale=110;
 crate::visual_system::set_text_scale(prefs.text_scale);crate::visual_system::refresh(1);app.preferences.set(prefs);app.model.borrow_mut().wallpaper=prefs.wallpaper;app.update_fonts();
 {let mut m=app.model.borrow_mut();m.chats[0].recent=rows;m.history_version=m.history_version.wrapping_add(1);}
 app.active.set(true);ShowWindow(app.hwnd,SW_SHOWNORMAL);app.relayout();app.input_visible();app.sync_motion();SetFocus(app.editor);
 let (draft,fmt,caret)=if scenario=="mixed-composer"{mixed()}else{(String::new(),Value::Null,0)};
 if scenario=="mixed-composer"{app.ui.borrow_mut().format=fmt.clone();app.update_input(&accounts::wide(&draft));}
 if scenario=="emoji-picker"{app.picker_toggle();}
 ACTIVE.with(|c|c.replace(Some(Counts::default())));MODE.with(|m|m.set(1));let first=Instant::now();InvalidateRect(app.hwnd,null(),0);UpdateWindow(app.hwnd);
 let cold=until(Instant::now()+Duration::from_secs(12),||!app.ui.borrow().history.pending());let cold_ms=first.elapsed().as_secs_f64()*1000.;
 let mut phases=vec![];if mixed_memory{phases.push(phase(&app,start,"cold_ready"));idle_for(Duration::from_secs(60));phases.push(phase(&app,start,"visible_idle_60s"));}
 let mut queue_peak=0;let mut picture_peak=[0usize;5];let mut tgs_peak=[0usize;4];
 let mut sample_media=||{let f=app.files.borrow();let p=f.pictures.bench_counts();let t=f.tgs.bench_counts();for i in 0..5{picture_peak[i]=picture_peak[i].max(p[i]);}for i in 0..4{tgs_peak[i]=tgs_peak[i].max(t[i]);}queue_peak=queue_peak.max(p[0]+t[0]);};
 let events=if scenario=="visible-idle"{0}else if scenario=="emoji-picker"{80}else if mixed_memory{300}else{100};let before_cpu=cpu();let started=Instant::now();let clock0=app.clock.borrow().ticks;
 let before_reads=editor_snapshot::reads();let mut samples=vec![];let mut timeouts=0;let mut peak_offset=0;let mut offset_trace=vec![];let mut exact=true;
 if events==0{let until=Instant::now()+Duration::from_secs(3);while Instant::now()<until{pump();std::thread::sleep(Duration::from_millis(5));}}
 for i in 0..events{
  let counters0=counters();let before=app.scroll.get();let picker0=app.bench_picker_offset();let t=Instant::now();let g=app.geo.get();
  let ok=if scenario=="mixed-composer"{
   let(add,a,b)=if i%2==0{(true,caret,caret)}else{(false,caret,caret+1)};
   SendMessageW(app.editor,EM_SETSEL,a,b as isize);
   PostMessageW(app.editor,if add{WM_CHAR}else{WM_CLEAR},if add{'x' as usize}else{0},1)!=0&&until(t+Duration::from_secs(3),||counters().editor_paint>counters0.editor_paint)
  }else if scenario=="emoji-picker"{
   let search=app.picker_input();let mut r:RECT=zeroed();let mut p=POINT{x:0,y:0};
   let got=!search.is_null()&&GetWindowRect(search,&mut r)!=0;if got{p.x=(r.left+r.right)/2;p.y=r.bottom+g.s(75);ScreenToClient(app.hwnd,&mut p);}
   got&&wheel(&app,p.x,p.y,if i<events/2{-120}else{120})&&until(t+Duration::from_secs(3),||app.bench_picker_offset()!=picker0&&counters().render>counters0.render)
  }else{
   let up = if mixed_memory {i%100<50} else {i<events/2};
   wheel(&app,g.s(g.side+40),g.s(HEAD+110),if up {120}else{-120})&&until(t+Duration::from_secs(3),||app.scroll.get()!=before&&counters().history_paint>counters0.history_paint)
  };
  if ok{samples.push(t.elapsed().as_secs_f64()*1000.)}else{timeouts+=1;}
  if scenario=="mixed-composer"&&i%2==1{exact&=get_text_native(app.editor).replace("\r\n","\n").replace('\r',"\n")==draft&&app.ui.borrow().format==fmt;}
  peak_offset=peak_offset.max(app.scroll.get());offset_trace.push(if scenario=="emoji-picker"{app.bench_picker_offset()}else{app.scroll.get()});sample_media();
  if mixed_memory&&(i+1)%100==0{exact&=app.scroll.get()==0;app.picker_toggle();idle_for(Duration::from_millis(350));app.picker_close();idle_for(Duration::from_millis(350));phases.push(phase(&app,start,&format!("history_and_emoji_loop_{}",(i+1)/100)));}
  if timeouts>=5{break}
 }
 let process_cpu=cpu().zip(before_cpu).map(|(a,b)|(a-b).max(0.));let elapsed=started.elapsed().as_secs_f64()*1000.;let c=counters();
 // Give native decode workers time to complete queued visible fixtures; no
 // fake successful bitmap or sleep counted as an input latency sample.
 let decode_deadline=Instant::now()+Duration::from_secs(4);
 if media{while Instant::now()<decode_deadline{pump();sample_media();std::thread::sleep(Duration::from_millis(8));}}
 drop(sample_media);
 let mut hidden_clean=true;
 if mixed_memory{phases.push(phase(&app,start,"after_media_settled"));ShowWindow(app.hwnd,SW_HIDE);app.active.set(false);app.sync_motion();idle_for(Duration::from_secs(15));let hidden=phase(&app,start,"hidden_settled_15s");hidden_clean=hidden["visible"]==false&&hidden["picture"][3]==0&&hidden["tgs"][2]==0;phases.push(hidden);ShowWindow(app.hwnd,SW_SHOWNORMAL);app.active.set(true);app.relayout();app.sync_motion();app.redraw();idle_for(Duration::from_secs(5));phases.push(phase(&app,start,"restored"));}
 let motion_ticks=app.clock.borrow().ticks.saturating_sub(clock0);let g=app.geo.get();let area=app.history_region(&app.model.borrow());let viewport=area.bottom-area.top;
 let motion_ok=if scenario=="emoji-picker"{!app.preferences.get().effective_motion()&&motion_ticks==0}else if mode=="motion"{motion_ticks>0&&app.preferences.get().effective_motion()}else{motion_ticks==0&&!app.preferences.get().effective_motion()};
 let invariant=match scenario{
   "deep-history"|"media-history"|"memory-mixed"=>peak_offset>=g.unit(viewport)*4&&app.scroll.get()==0&&(!media||picture_peak[3]>0&&tgs_peak[2]>0)&&(!mixed_memory||exact&&hidden_clean&&IsWindowVisible(app.hwnd)!=0),
   "mixed-composer"=>exact&&get_text_native(app.editor).replace("\r\n","\n").replace('\r',"\n")==draft&&app.ui.borrow().format==fmt,
   "emoji-picker"=>app.picker_open()&&offset_trace.iter().copied().max().unwrap_or(0)>500&&app.bench_picker_offset()==0,
   "visible-idle"=>IsWindowVisible(app.hwnd)!=0,_=>false};
 let valid=cold&&samples.len()==events&&timeouts==0&&invariant&&motion_ok;
 let report=json!({"schema":"hadal-extended-1","scenario":scenario,"motion":mode,"valid":valid,"dpi":g.dpi,"window_logical":[g.w,g.h],"text_scale":110,"loaded_rows":ROWS,"draft_utf16":draft.encode_utf16().count(),"expected_events":events,"samples_ms":samples,"timeouts":timeouts,"cold_layout_ms":cold_ms,"synthetic_create_window_ms":create_ms,"warm_p95_ms":percentile(samples.get(1..).unwrap_or(&[]),0.95),"warm_p99_ms":percentile(samples.get(1..).unwrap_or(&[]),0.99),"process_cpu_ms":process_cpu,"cpu_one_core_percent":process_cpu.map(|x|100.*x/elapsed.max(1.)),"native_composer_reads":editor_snapshot::reads().saturating_sub(before_reads),"peak_history_offset":peak_offset,"offset_trace":offset_trace,"history_viewport_physical":[area.right-area.left,viewport],"history_draw_calls_total":c.history_draw,"motion_ticks":motion_ticks,"exact_text_entities":exact,"decode_queue_peak_pending":queue_peak,"picture_peak_pending_queued_items_ready_bytes":picture_peak,"tgs_peak_pending_rows_ready_bytes":tgs_peak,"invariant":invariant,"memory_phases":phases,"hidden_pixels_released":hidden_clean,"gpu_metrics":null,"note":"candidate-only deterministic synthetic viewport, no Telegram session; motion ticks are not compositor FPS"});
 MODE.with(|m|m.set(0));ACTIVE.with(|c|c.replace(None));KillTimer(app.hwnd,options::WALL_CLOCK);DestroyWindow(app.hwnd);
 let bytes=serde_json::to_vec_pretty(&report).map_err(|e|e.to_string())?;let mut f=std::fs::OpenOptions::new().create_new(true).write(true).open(path).map_err(|e|e.to_string())?;f.write_all(&bytes).map_err(|e|e.to_string())?;
 if valid{Ok(())}else{Err("Extended invariant failed; see report".into())}
}
