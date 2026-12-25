//! Local fixture preview. No Session, message action or TDLib request is
//! created; button labels are inert, and only fixture text/ordinary emoji draw.
use super::*;
use serde_json::{json,Value};
struct Fixture{format:Value,buttons:Vec<Vec<String>>,emoji:Option<String>,local:Option<(String,std::sync::Arc<crate::file_tools::LockedFile>)>,pictures:RefCell<crate::pictures::Cache>,scroll:Cell<i32>}
fn parse(v:&Value)->Option<Fixture>{
 let fmt=v.get("text")?;let raw=fmt["text"].as_str()?;if raw.encode_utf16().count()>8192{return None}
 let markup=&v["reply_markup"];let buttons=crate::bot_social_data::buttons(markup,markup["@type"]=="replyMarkupInlineKeyboard").into_iter().take(32).map(|r|r.into_iter().take(8).map(|b|b.label).collect::<Vec<_>>()).collect();
 let emoji=v["sticker_emoji"].as_str().filter(|s|s.encode_utf16().count()<=64).map(str::to_owned);Some(Fixture{format:fmt.clone(),buttons,emoji,local:None,pictures:RefCell::default(),scroll:Cell::new(0)})
}
unsafe extern "system" fn proc(h:HWND,msg:u32,wp:usize,lp:isize)->isize{
 if msg==WM_INITDIALOG{SetWindowLongPtrW(h,GWLP_USERDATA,lp);SetWindowTextW(h,w!("Hadal · Локальный предпросмотр бота (без отправки)"));let mut rc:RECT=zeroed();GetWindowRect(GetParent(h),&mut rc);SetWindowPos(h,null_mut(),rc.left+40,rc.top+40,620,490,SWP_NOZORDER);crate::visual_system::dialog_theme(h);return 1}
 let ptr=GetWindowLongPtrW(h,GWLP_USERDATA)as *const Fixture;let Some(f)=ptr.as_ref()else{return 0};
 match msg{WM_PAINT=>{let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(h,&mut ps);let rc=client(h);let dpi=GetDpiForWindow(h).max(96)as i32;let fonts=Fonts::new(dpi);let g=Geo::from_pixels(rc.right,rc.bottom,dpi);let p=Pen{dc,g,fonts:&fonts,underlay:None};let t=view::theme();p.fill(0,0,g.w,g.h,t.wall);p.fill(0,0,g.w,44,t.base);p.text(14,0,g.w-28,44,"Локальный fixture · кнопки не исполняются",BOLD,t.ink,0);
 let save=SaveDC(dc);IntersectClipRect(dc,0,g.s(44),rc.right,rc.bottom);let x=20;let width=(g.w-40).max(100);let mut y=56-f.scroll.get();let bg=t.field;let raw=f.format["text"].as_str().unwrap_or_default();
 let layout=crate::rich_layout::Layout::new(dc,raw,&f.format,g.s(width-24),dpi,&Default::default(),false,false);let th=g.unit(layout.height)+24;p.pill(x,y,width,th,12,bg,t.wall);
 layout.draw(&p,g.rect(x+12,y+12,width-24,th-24),g.rect(0,44,g.w,g.h-44),t.ink,bg,&mut vec![],&mut vec![],&mut vec![],&mut vec![],0,0);y+=th+6;
 if let Some((path,lock))=&f.local{if !f.pictures.borrow_mut().paint_locked(h,dc,path,g.rect(x,y,120,120),crate::pictures::Shape::Image(0),lock){p.text(x,y,120,120,"Стикер…",SUB,t.secondary,DT_CENTER);}y+=124;}else if let Some(e)=&f.emoji{crate::rich_layout::draw_emoji_sized(dc,g.rect(x,y,90,90),e,dpi,t.ink,t.wall,64);y+=94;}
 for row in &f.buttons{if row.is_empty(){continue}let bw=width/row.len()as i32;for (i,label) in row.iter().enumerate(){let xx=x+i as i32*bw;p.pill(xx,y,bw-4,38,8,t.field,t.wall);p.text(xx+3,y,bw-10,38,label,SUB,t.ink,DT_CENTER);}y+=42;}RestoreDC(dc,save);EndPaint(h,&ps);1},
 WM_MOUSEWHEEL=>{let d=(wp>>16)as i16 as i32;f.scroll.set((f.scroll.get()-d.signum()*72).clamp(0,20000));InvalidateRect(h,null(),0);1},
 crate::pictures::READY=>{f.pictures.borrow_mut().drain();InvalidateRect(h,null(),0);1},WM_SIZE=>{InvalidateRect(h,null(),0);1},WM_CLOSE=>{EndDialog(h,0);1},WM_COMMAND if wp as u16==IDCANCEL as u16=>{EndDialog(h,0);1},_=>0}
}
impl App{
 pub unsafe fn bot_fixture_preview(&self){
   if self.locked.get()||self.model.borrow().stream{return}
   let seed=json!({"text":{"text":"Локальный тест · привет!","entities":[{"offset":0,"length":14,"type":{"@type":"textEntityTypeBold"}}]},"reply_markup":{"@type":"replyMarkupInlineKeyboard","rows":[[{"@type":"inlineKeyboardButton","text":"Пример кнопки","type":{"@type":"inlineKeyboardButtonTypeCallback","data":"AA=="}}]]},"sticker_emoji":"👩‍💻"}).to_string();
   let profile=self.profile();let valid=||!self.locked.get()&&!self.model.borrow().stream&&self.profile()==profile;self.busy.set(true);
   let answer=modal::guarded_multiline(self.hwnd,"Локальный fixture бота","JSON: text (formattedText), reply_markup, sticker_emoji. Никаких отправок.",&seed,32768,&valid);
   self.busy.set(self.locked.get());let Some(raw)=answer else{return};if !valid(){return}let Some(mut f)=serde_json::from_str::<Value>(&raw).ok().and_then(|v|parse(&v))else{self.alert("Некорректный fixture JSON.");return};
   if self.approve("Добавить локальный стикер?","Можно выбрать один PNG или WebP с диска. Никаких сетевых запросов.","Выбрать файл")&&valid(){self.busy.set(true);let choice=file_ui::pick(self.hwnd);self.busy.set(self.locked.get());if !valid(){return}if let Ok(Some(files))=choice{if files.len()==1{let path=files[0].clone();if std::path::Path::new(&path).extension().and_then(|e|e.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("png")||s.eq_ignore_ascii_case("webp")){if let Ok(lock)=crate::file_tools::LockedFile::capture(&path,false){f.local=Some((path,lock));}}}}}
   if !valid(){return}let template=[WS_POPUP|WS_CAPTION|WS_SYSMENU|DS_MODALFRAME as u32,0,0,0,0,0];self.busy.set(true);DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),self.hwnd,Some(proc),(&f as *const Fixture)as isize);self.busy.set(self.locked.get());
 }
}
