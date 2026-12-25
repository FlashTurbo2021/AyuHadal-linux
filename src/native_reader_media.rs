//! Native modal viewer for explicitly selected article/story media. It uses
//! typed TDLib file IDs (or a distinctly scoped, authorized local article
//! file), separate bounded image cache, MFPlay/GDI+ and ordinary Win32 controls.
//! Protected stories never get an export/copy command.
use super::*;
use crate::reader_media_data::{self as data,Item,Kind};
use serde_json::{json,Value};
use std::sync::{Arc,mpsc,atomic::{AtomicU64,AtomicBool,Ordering}};
use std::time::{Duration,Instant};
static SERIAL:AtomicU64=AtomicU64::new(1);
const TIMER:usize=crate::timer_ids::READER_MEDIA_WINDOW;
const CHANGED:u32=WM_APP+198;
struct PlaybackFallback{rx:mpsc::Receiver<Result<Arc<crate::paste::Temporary>,String>>,cancel:Arc<AtomicBool>}
#[link(name="ole32")]extern "system"{fn CoInitializeEx(p:*mut std::ffi::c_void,mode:u32)->i32;fn CoUninitialize();}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub enum ResultAction{Close,Prev,Next}
struct Transfer{token:u64,profile:String,item:Item,progress:media::File,own_download:bool,protected:bool,window:HWND,error:String,cancelled:bool}
struct Cleanup{profile:String,id:i64,attempts:u8}
#[derive(Default)]pub struct State{active:Option<Transfer>,cleaning:std::collections::BTreeMap<u64,Cleanup>,cleanup_notice:bool}
impl App{
    pub fn reader_media_reset(&self){
        let old=self.reader_media_state.borrow_mut().active.take();
        if let Some(t)=old{if !t.window.is_null(){unsafe{SendMessageW(t.window,WM_CLOSE,0,0);}}self.reader_media_cleanup(&t);}
    }
    /// WM_ENDSESSION is not a normal window close: avoid synchronous MF/GDI
    /// teardown but register the owned protected transfer before retiring TDLib.
    pub fn reader_media_session_end(&self){
        let Some(state)=self.reader_media_state.try_borrow().ok()else{return};
        if let Some(t)=state.active.as_ref().filter(|t|t.protected&&t.own_download){
            if let Ok(slot)=self.session.try_borrow(){if let Some(session)=slot.as_ref().filter(|s|s.profile.id==t.profile){session.keep_reader_cleanup(t.token,t.item.file.id);}}
        }
    }
    pub fn reader_media_disconnect(&self){
        self.reader_media_reset();
        // A previous TDLib session cannot own future file IDs.
        self.reader_media_state.replace(Default::default());
    }
    fn reader_media_cleanup(&self,t:&Transfer){
        if self.profile().as_ref().map(|p|&p.id)!=Some(&t.profile){return}
        if t.own_download&&t.progress.path.is_empty(){let _=self.send(json!({"@type":"cancelDownloadFile","file_id":t.item.file.id,"only_if_pending":false,"@extra":{"op":"reader_media_cancel","token":t.token}}));}
        if t.protected&&t.own_download{
            // This is only a viewer-owned story transfer, never a pre-existing
            // file. TDLib makes the final decision whether its own cached file
            // can be deleted, and no private cache is written by Hadal.
            if let Some(session)=self.session.borrow().as_ref(){session.keep_reader_cleanup(t.token,t.item.file.id);}
            self.reader_media_state.borrow_mut().cleaning.insert(t.token,Cleanup{profile:t.profile.clone(),id:t.item.file.id,attempts:1});
            if !self.send(json!({"@type":"deleteFile","file_id":t.item.file.id,"@extra":{"op":"reader_media_delete","token":t.token}})){
                let mut s=self.reader_media_state.borrow_mut();s.cleaning.remove(&t.token);s.cleanup_notice=true;
            }
        }
    }
    pub unsafe fn reader_media_view(&self,owner:HWND,item:Item,title:&str,caption:&str,protected:bool,prev:bool,next:bool,valid:&dyn Fn()->bool,on_visible:&dyn Fn())->ResultAction{
        if !valid()||self.locked.get(){return ResultAction::Close}
        if protected{
            let warn={let mut s=self.reader_media_state.borrow_mut();std::mem::take(&mut s.cleanup_notice)};
            let retired=self.profile().is_some_and(|p|profiles::reader_cleanup_notice(&p,None).unwrap_or(true));
            if retired{if let Some(p)=self.profile(){let _=profiles::reader_cleanup_notice(&p,Some(false));}}
            let warn=warn||retired;
            if warn{modal::notice(owner,"Hadal · История","Telegram ранее не подтвердил удаление временного файла истории из своего кэша. Hadal не сохранял отдельную копию.");}
        }
        let Some(profile)=self.profile().map(|p|p.id)else{return ResultAction::Close};
        if self.reader_media_state.borrow().active.is_some(){return ResultAction::Close}
        let t=SERIAL.fetch_add(1,Ordering::Relaxed);
        let progress=item.file.clone();let transfer=Transfer{token:t,profile,item:item.clone(),progress,own_download:false,protected,window:null_mut(),error:String::new(),cancelled:false};
        self.reader_media_state.borrow_mut().active=Some(transfer);
        let view=Viewer::new(self,ViewItem::from(&item),ViewerSource::Tdlib(t),title,caption,protected,prev,next,valid,on_visible);
        let result=view.run(owner).unwrap_or(ResultAction::Close);
        let old={let mut s=self.reader_media_state.borrow_mut();if s.active.as_ref().is_some_and(|a|a.token==t){s.active.take()}else{None}};
        if let Some(t)=old{self.reader_media_cleanup(&t);}
        result
    }
    /// A separately typed, already validated local article file. No synthetic
    /// TDLib ID and no interaction with the shared download/cache state. Keep
    /// the RAII temporary alive until the dialog and decoder have closed.
    pub(crate) unsafe fn reader_local_media_view(&self,owner:HWND,file:&Arc<crate::paste::Temporary>,kind:Kind,width:i32,height:i32,title:&str,caption:&str,valid:&dyn Fn()->bool,webp:Option<Arc<crate::articles::webp_anim::Clip>>)->Result<(),String>{
        if !valid()||self.locked.get(){return Err("Доступ к статье изменился.".into())}
        if self.reader_media_state.borrow().active.is_some(){return Err("Сначала закрой другой просмотр медиа.".into())}
        if !matches!(kind,Kind::Photo|Kind::Animation|Kind::Video|Kind::Audio){return Err("У файла нет нативного формата просмотра.".into())}
        let path=file.0.to_str().and_then(pictures::local_name).ok_or("Некорректный локальный путь к медиафайлу.")?;
        let size=std::fs::metadata(&file.0).ok().filter(|m| m.is_file()).and_then(|m|i64::try_from(m.len()).ok()).filter(|n|*n>0).ok_or("Временный медиафайл недоступен.")?;
        let(kind,width,height)=webp.as_ref().map(|clip|(if clip.animated{Kind::Animation}else{Kind::Photo},clip.width,clip.height)).unwrap_or((kind,width,height));
        let item=ViewItem{kind,width,height,name:title.to_owned()};
        let view=Viewer::new(self,item,ViewerSource::Local{file:file.clone(),path,size,webp},title,caption,false,false,false,valid,&||{});
        view.run(owner).map(|_|())
    }
    fn reader_media_fetch(&self,t:u64)->bool{
        let mut state=self.reader_media_state.borrow_mut();let Some(a)=state.active.as_mut().filter(|a|a.token==t)else{return false};
        if a.cancelled{return false}if !a.progress.path.is_empty(){return true}
        if a.progress.active{return true}
        if !a.item.can_download{return false}
        a.own_download=true;a.error.clear();
        let q=json!({"@type":"downloadFile","file_id":a.item.file.id,"priority":16,"offset":0,"limit":0,"synchronous":false,"@extra":{"op":"reader_media_fetch","token":t}});
        if self.send(q){true}else{a.error="Не удалось начать загрузку.".into();false}
    }
    pub unsafe fn reader_media_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];let op=ex["op"].as_str().unwrap_or("");let ty=v["@type"].as_str().unwrap_or("");
        if op=="reader_media_cancel"{return true}
        if op=="reader_media_delete"{
            let t=ex["token"].as_u64().unwrap_or_default();
            let retry={let mut s=self.reader_media_state.borrow_mut();let old=s.cleaning.remove(&t);
                if ty=="error"{if let Some(mut c)=old{
                    if c.attempts<2&&self.profile().as_ref().map(|p|&p.id)==Some(&c.profile){c.attempts+=1;let id=c.id;s.cleaning.insert(t,c);Some(id)}
                    else{s.cleanup_notice=true;None}
                }else{None}}else{None}
            };
            if let Some(id)=retry{if !self.send(json!({"@type":"deleteFile","file_id":id,"@extra":{"op":"reader_media_delete","token":t}})){let mut s=self.reader_media_state.borrow_mut();s.cleaning.remove(&t);s.cleanup_notice=true;}}
            return true
        }
        let update=ty=="updateFile";
        if !update&&op!="reader_media_fetch"{return false}
        let profile=self.profile().map(|p|p.id);
        let mut state=self.reader_media_state.borrow_mut();
        state.cleaning.retain(|_,c|profile.as_ref()==Some(&c.profile));
        if update&&state.cleaning.values().any(|c|c.id==live::number(&v["file"]["id"])){return true}
        let Some(a)=state.active.as_mut()else{return !update};
        if !update&&ex["token"].as_u64()!=Some(a.token){return true}
        if ty=="error"{a.error=v["message"].as_str().unwrap_or("Telegram не вернул файл.").chars().take(240).collect();}
        else{
            let raw=if update{&v["file"]}else{v};if let Some(f)=media::File::parse(raw).filter(|f|f.id==a.item.file.id){
                let cap=if matches!(a.item.kind,Kind::Photo|Kind::Map){data::MAX_PHOTO_BYTES}else{data::MAX_VIEW_BYTES};
                if f.downloaded>cap||f.size>cap{
                    a.error="Файл превысил лимит безопасного просмотра.".into();a.cancelled=true;
                    if a.own_download{let _=self.send(json!({"@type":"cancelDownloadFile","file_id":a.item.file.id,"only_if_pending":false,"@extra":{"op":"reader_media_cancel","token":a.token}}));}
                }
                else if a.progress.active&&!f.active&&f.path.is_empty(){a.error="Загрузка прервана. Нажмите «Повторить».".into();}
                a.progress=f;
                if raw["local"]["can_be_deleted"]==true{a.item.can_delete=true;}
            }else{return !update}
        }
        if !a.window.is_null(){PostMessageW(a.window,CHANGED,0,0);}
        // Never route a protected story's path into the chat/gallery cache.
        !update||a.protected
    }
}
struct ViewItem{kind:Kind,width:i32,height:i32,name:String}
impl From<&Item> for ViewItem{fn from(v:&Item)->Self{Self{kind:v.kind,width:v.width,height:v.height,name:v.name.clone()}}}
enum ViewerSource{Tdlib(u64),Local{file:Arc<crate::paste::Temporary>,path:String,size:i64,webp:Option<Arc<crate::articles::webp_anim::Clip>>}}
struct ViewProgress{path:String,size:i64,downloaded:i64}
enum NativeAnimation{Gif(gif_player::GifPlayer),Webp(crate::articles::webp_anim::Player)}
impl NativeAnimation{
    fn playable(&self)->bool{match self{Self::Gif(_)=>true,Self::Webp(p)=>p.playable()}}
    fn playing(&self)->bool{match self{Self::Gif(g)=>g.playing(),Self::Webp(p)=>p.playing()}}
    fn toggle(&mut self){match self{Self::Gif(g)=>g.toggle(),Self::Webp(p)=>p.toggle()}}
    unsafe fn tick(&mut self)->bool{match self{Self::Gif(g)=>g.tick(),Self::Webp(p)=>p.tick()}}
    unsafe fn draw(&self,dc:HDC,r:RECT)->bool{match self{Self::Gif(g)=>g.draw(dc,r),Self::Webp(p)=>p.draw(dc,r)}}
}
struct Viewer<'a>{
    app:&'a App,item:ViewItem,source:ViewerSource,title:&'a str,caption:&'a str,protected:bool,valid:&'a dyn Fn()->bool,on_visible:&'a dyn Fn(),prev:bool,next:bool,
    result:Cell<ResultAction>,player:RefCell<Option<player::Player>>,gif:RefCell<Option<NativeAnimation>>,
    cache:RefCell<pictures::Cache>,font:RefCell<Option<Fonts>>,child:Cell<HWND>,com:Cell<bool>,ready:Cell<bool>,visible:Cell<bool>,muted:Cell<bool>,
    error:RefCell<String>,text:RefCell<Option<String>>,started_path:RefCell<String>,
    fallback:RefCell<Option<PlaybackFallback>>,converted:RefCell<Option<Arc<crate::paste::Temporary>>>,
    fallback_attempted:Cell<bool>,player_started:Cell<Option<Instant>>,paused_by_user:Cell<bool>,caption_expanded:Cell<bool>,caption_scroll:Cell<i32>
}
impl<'a> Viewer<'a>{
    fn new(app:&'a App,item:ViewItem,source:ViewerSource,title:&'a str,caption:&'a str,protected:bool,prev:bool,next:bool,valid:&'a dyn Fn()->bool,on_visible:&'a dyn Fn())->Self{
        Self{app,item,source,title,caption,protected,valid,on_visible,prev,next,result:Cell::new(ResultAction::Close),player:Default::default(),gif:Default::default(),cache:Default::default(),font:Default::default(),
            child:Cell::new(null_mut()),com:Cell::new(false),ready:Cell::new(false),visible:Cell::new(false),muted:Cell::new(false),error:Default::default(),text:Default::default(),started_path:Default::default(),fallback:Default::default(),converted:Default::default(),fallback_attempted:Cell::new(false),player_started:Cell::new(None),paused_by_user:Cell::new(false),caption_expanded:Cell::new(false),caption_scroll:Cell::new(0)}
    }
    unsafe fn run(&self,owner:HWND)->Result<ResultAction,String>{
        let style=WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_THICKFRAME|WS_CLIPCHILDREN;
        let template=[style,0,0,0,0,0];let prior=self.app.busy.replace(true);
        let result=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),owner,Some(proc),self as *const _ as isize);
        self.stop();self.app.busy.set(prior||self.app.locked.get());
        if result == -1{Err("Windows не смогла открыть окно нативного просмотра.".into())}else{Ok(self.result.get())}
    }
    unsafe fn stop(&self){
        if let Some(fallback)=self.fallback.borrow_mut().take(){fallback.cancel.store(true,Ordering::Release);}
        self.player.borrow_mut().take();self.converted.borrow_mut().take();self.gif.borrow_mut().take();self.cache.borrow_mut().clear();self.text.borrow_mut().take();self.started_path.borrow_mut().clear();
        self.fallback_attempted.set(false);self.player_started.set(None);self.paused_by_user.set(false);
        let child=self.child.replace(null_mut());if !child.is_null()&&IsWindow(child)!=0{DestroyWindow(child);}
        if self.com.replace(false){CoUninitialize();}
    }
    fn scope(&self)->bool{(self.valid)()&&!self.app.locked.get()&&match &self.source{
        ViewerSource::Tdlib(token)=>self.app.reader_media_state.borrow().active.as_ref().is_some_and(|a|a.token==*token),
        ViewerSource::Local{..}=>true,
    }}
    fn progress(&self)->Option<ViewProgress>{match &self.source{
        ViewerSource::Tdlib(token)=>self.app.reader_media_state.borrow().active.as_ref().filter(|a|a.token==*token).map(|a|ViewProgress{path:a.progress.path.clone(),size:a.progress.size,downloaded:a.progress.downloaded}),
        ViewerSource::Local{path,size,..}=>Some(ViewProgress{path:path.clone(),size:*size,downloaded:*size}),
    }}
    fn cancelled(&self)->bool{match &self.source{ViewerSource::Tdlib(token)=>self.app.reader_media_state.borrow().active.as_ref().filter(|a|a.token==*token).is_none_or(|a|a.cancelled),ViewerSource::Local{..}=>false}}
    fn transfer_error(&self)->String{match &self.source{ViewerSource::Tdlib(token)=>self.app.reader_media_state.borrow().active.as_ref().filter(|a|a.token==*token).map(|a|a.error.clone()).unwrap_or_default(),ViewerSource::Local{..}=>String::new()}}
    fn fetch(&self){if let ViewerSource::Tdlib(token)=&self.source{self.app.reader_media_fetch(*token);}}
    unsafe fn init(&self,h:HWND){
        SetWindowTextW(h,accounts::wide(self.title).as_ptr());
        if self.protected{
            // TDLib requires screenshotting to be forbidden. Never display
            // protected pixels if Windows cannot apply the capture exclusion.
            const WDA_EXCLUDEFROMCAPTURE:u32=0x11;
            let mut actual=0u32;
            if SetWindowDisplayAffinity(h,WDA_EXCLUDEFROMCAPTURE)==0||GetWindowDisplayAffinity(h,&mut actual)==0||actual!=WDA_EXCLUDEFROMCAPTURE{
                modal::notice(h,"Hadal","Windows не смог исключить это окно из захвата. Защищённая история не будет открыта.");EndDialog(h,0);return
            }
        }
        let owner=GetWindow(h,GW_OWNER);let dpi=GetDpiForWindow(owner).max(96)as i32;
        let (w,hg)=if self.item.width>0&&self.item.height>self.item.width{(scale(490,dpi),scale(730,dpi))}else{(scale(780,dpi),scale(590,dpi))};
        let r=crate::gdi::owner_popup(owner,w,hg);SetWindowPos(h,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER);
        if let ViewerSource::Tdlib(token)=&self.source{if let Some(a)=self.app.reader_media_state.borrow_mut().active.as_mut().filter(|a|a.token==*token){a.window=h;}}
        self.layout(h);self.fetch();self.start_ready(h);SetTimer(h,TIMER,if matches!(&self.source,ViewerSource::Local{webp:Some(clip),..} if clip.animated){10}else{40},None);SetFocus(h);
    }
    unsafe fn geo(h:HWND)->Geo{let r=client(h);Geo{side:0,..Geo::from_pixels(r.right,r.bottom,GetDpiForWindow(h).max(96)as i32)}}
    fn caption_height(&self,g:Geo)->i32{if self.caption.is_empty(){0}else if self.caption_expanded.get(){(g.h/3).clamp(120,260)}else{43}}
    fn body(&self,g:Geo)->[i32;4]{[14,52,(g.w-28).max(10),(g.h-140-self.caption_height(g)).max(10)]}
    fn picture(&self,g:Geo)->[i32;4]{
        let[x,y,w,h]=self.body(g);if self.item.width<=0||self.item.height<=0{return [x,y,w,h]}
        let k=(w as f64/self.item.width as f64).min(h as f64/self.item.height as f64);
        let(a,b)=((self.item.width as f64*k).round().max(1.)as i32,(self.item.height as f64*k).round().max(1.)as i32);
        [x+(w-a)/2,y+(h-b)/2,a,b]
    }
    unsafe fn layout(&self,h:HWND){
        let g=Self::geo(h);self.font.replace(Some(Fonts::new(g.dpi)));
        let child=self.child.get();
        if !child.is_null(){let [x,y,w,hg]=if self.item.kind==Kind::Document{self.body(g)}else{self.picture(g)};MoveWindow(child,g.s(x),g.s(y),g.s(w),g.s(hg),1);if let Some(p)=self.player.borrow().as_ref(){p.update();}}
        InvalidateRect(h,null(),0);
    }
    fn mark_visible(&self){if !self.visible.replace(true){(self.on_visible)();}}
    unsafe fn queue_fallback(&self,path:&str,why:String){
        if self.protected||!self.scope()||self.fallback_attempted.replace(true){
            self.error.replace(why);self.ready.set(false);return
        }
        let video=matches!(self.item.kind,Kind::Video|Kind::Animation);
        if !video&&!matches!(self.item.kind,Kind::Audio|Kind::Voice){self.error.replace(why);self.ready.set(false);return}
        let path=path.to_owned();let (tx,rx)=mpsc::channel();
        let source_file=if let ViewerSource::Local{file,..}=&self.source{Some(file.clone())}else{None};
        let cancel=Arc::new(AtomicBool::new(false));let worker_cancel=cancel.clone();
        let worker=std::thread::Builder::new().name("hadal-playback-prepare".into()).spawn(move||{
            let _hold=source_file;let result=crate::tgs::codec::playback_copy(&path,video,true,&worker_cancel);let _=tx.send(result);
        });
        if worker.is_err(){self.error.replace("Не удалось запустить нативный декодер.".into());return}
        self.fallback.replace(Some(PlaybackFallback{rx,cancel}));
        self.error.replace("Подготовка нативного воспроизведения…".into());self.ready.set(false);self.player_started.set(None);
    }
    unsafe fn open_player(&self,path:&std::path::Path)->Result<(),String>{
        let child=self.child.get();if child.is_null(){return Err("Поверхность воспроизведения недоступна.".into())}
        let p=player::Player::open(child,path)?;p.mute(self.muted.get());
        self.player.replace(Some(p));self.player_started.set(Some(Instant::now()));self.paused_by_user.set(false);
        if matches!(self.item.kind,Kind::Video|Kind::Animation){ShowWindow(child,SW_SHOWNA);}
        self.error.borrow_mut().clear();self.ready.set(true);Ok(())
    }
    unsafe fn fallback_tick(&self,h:HWND){
        let result=self.fallback.borrow().as_ref().map(|p|p.rx.try_recv());
        match result{
            Some(Ok(Ok(file)))=>{
                self.fallback.borrow_mut().take();if !self.scope(){return}
                if let Err(e)=self.open_player(&file.0){self.error.replace(e);}else{self.converted.replace(Some(file));}
                InvalidateRect(h,null(),0);
            }
            Some(Ok(Err(e)))=>{self.fallback.borrow_mut().take();self.error.replace(e);InvalidateRect(h,null(),0);}
            Some(Err(mpsc::TryRecvError::Disconnected))=>{self.fallback.borrow_mut().take();self.error.replace("Декодер завершился без результата.".into());InvalidateRect(h,null(),0);}
            _=>{}
        }
    }
    unsafe fn start_ready(&self,h:HWND){
        if !self.scope()||self.cancelled(){return}
        let Some(f)=self.progress().filter(|f|!f.path.is_empty())else{return};
        if self.started_path.borrow().as_str()==f.path{return}
        let Some(path)=pictures::local_name(&f.path)else{self.error.replace("Некорректный локальный путь к медиафайлу.".into());return};
        self.started_path.replace(path.clone());self.error.borrow_mut().clear();
        if let ViewerSource::Local{webp:Some(clip),..}=&self.source{
            match crate::articles::webp_anim::Player::new(clip.clone(),crate::visual_system::motion_enabled(self.app.preferences.get().effective_motion())){
                Ok(player)=>{self.gif.replace(Some(NativeAnimation::Webp(player)));self.ready.set(true);},Err(e)=>{self.error.replace(e);}
            }
            InvalidateRect(h,null(),0);return;
        }
        match self.item.kind{
            Kind::Photo|Kind::Map=>{self.ready.set(true);}
            Kind::Document=>{
                let ext=std::path::Path::new(&self.item.name).extension().and_then(|s|s.to_str()).unwrap_or("").to_ascii_lowercase();
                if matches!(ext.as_str(),"txt"|"md"|"json"|"xml"|"csv"|"log"|"yaml"|"yml"){
                    let guard=||self.scope()&&!self.cancelled()&&self.progress().is_some_and(|f|pictures::local_name(&f.path).as_deref()==Some(path.as_str()));
                    match document_preview::show_reader_document(h,&self.item.name,&path,&guard,!self.protected){
                        Ok(())=>{if self.scope(){self.mark_visible();}EndDialog(h,0);return},
                        Err(e)=>{self.error.replace(e);}
                    }
                }else{self.error.replace("Для этого документа нет безопасного текстового просмотра. Сохранение или выполнение файла не выполняется автоматически.".into());}
            }
            Kind::Animation if gif_player::is_gif(&path)=>{
                match gif_player::GifPlayer::open(&path,crate::visual_system::motion_enabled(self.app.preferences.get().effective_motion())){Ok(g)=>{self.gif.replace(Some(NativeAnimation::Gif(g)));self.ready.set(true);},Err(e)=>{self.error.replace(e);}}
            }
            _=>{
                let g=Self::geo(h);let [x,y,w,hg]=self.picture(g);
                let visual=matches!(self.item.kind,Kind::Video|Kind::Animation);
                let child=CreateWindowExW(0,w!("STATIC"),null(),WS_CHILD|0x4,g.s(x),g.s(y),if visual{g.s(w)}else{1},if visual{g.s(hg)}else{1},h,null_mut(),GetModuleHandleW(null()),null());
                if child.is_null(){self.error.replace("Не удалось создать нативную поверхность воспроизведения.".into());return}
                self.child.set(child);
                let com=CoInitializeEx(null_mut(),2)>=0;self.com.set(com);
                if !com{self.error.replace("Не удалось инициализировать Windows Media Foundation.".into());return}
                if matches!(&self.source,ViewerSource::Local{..}){
                    // A remote container may contain external file/URL references.
                    // Decode through the pinned network-disabled local codec first;
                    // only a complete self-contained MP4/WAV reaches MFPlay.
                    self.queue_fallback(&path,"Не удалось декодировать внешнее медиа.".into());
                }else if let Err(e)=self.open_player(std::path::Path::new(&path)){self.queue_fallback(&path,e);}
            }
        }
        InvalidateRect(h,null(),0);
    }
    unsafe fn draw(&self,h:HWND,dc:HDC){
        if !self.scope(){EndDialog(h,0);return}let g=Self::geo(h);if self.font.borrow().is_none(){self.font.replace(Some(Fonts::new(g.dpi)));}
        let fonts=self.font.borrow();let f=fonts.as_ref().unwrap();let theme=view::theme();let p=Pen{dc,g,fonts:f,underlay:None};
        p.fill(0,0,g.w,g.h,theme.base);p.text(14,8,g.w-28,36,self.title,TITLE,theme.ink,0);
        let[x,y,w,hg]=self.body(g);p.fill(x,y,w,hg,theme.field);
        let [px,py,pw,ph]=self.picture(g);let rect=g.rect(px,py,pw,ph);
        let Some(file)=self.progress()else{return};
        let err=self.error.borrow();let transfer_error=self.transfer_error();
        if !err.is_empty()||!transfer_error.is_empty(){
            let msg=if !err.is_empty(){err.as_str()}else{transfer_error.as_str()};p.text(x+10,y+10,w-20,hg-20,msg,SUB,theme.secondary,DT_CENTER);
        }else if self.ready.get(){
            match self.item.kind{
                Kind::Photo if self.gif.borrow().is_some()=>{
                    if self.gif.borrow().as_ref().is_some_and(|p|p.draw(dc,rect)){self.mark_visible();}
                }
                Kind::Photo|Kind::Map=>{
                    let painted={self.cache.borrow_mut().paint(h,dc,&file.path,rect,pictures::Shape::Image(5))};
                    if painted{self.mark_visible();}
                    else if self.cache.borrow().failed(&file.path){p.text(x,y,w,hg,"Windows не смог декодировать изображение.",SUB,theme.secondary,DT_CENTER);}else{p.text(x,y,w,hg,"Декодирование…",SUB,theme.secondary,DT_CENTER);}
                }
                Kind::Animation if self.gif.borrow().is_some()=>{
                    if self.gif.borrow().as_ref().is_some_and(|p|p.draw(dc,rect)){self.mark_visible();}
                }
                Kind::Audio|Kind::Voice=>{p.text(x+10,y+10,w-20,hg-20,&self.item.name,BOLD,theme.ink,DT_CENTER);}
                Kind::Document=>{
                    let text=self.text.borrow();
                    if let Some(s)=text.as_ref(){let words:Vec<u16>=s.encode_utf16().collect();SelectObject(dc,f.0[BODY]);SetTextColor(dc,rgb(theme.ink));DrawTextW(dc,words.as_ptr(),words.len()as i32,&mut g.rect(x+8,y+8,w-16,hg-16),DT_WORDBREAK|DT_EDITCONTROL|DT_NOPREFIX|DT_END_ELLIPSIS);}
                }
                _=>{}
            }
        }else{
            let progress=if file.size>0{format!("Загрузка… {}%",file.downloaded.saturating_mul(100).checked_div(file.size).unwrap_or(0).clamp(0,100))}else{"Загрузка…".into()};
            p.text(x,y,w,hg,&progress,BOLD,theme.secondary,DT_CENTER);
        }
        let cap=self.caption;
        if !cap.is_empty(){
            let area_h=self.caption_height(g);let top=g.h-77-area_h;let width=g.w-36;
            let words:Vec<u16>=cap.encode_utf16().collect();SelectObject(dc,f.0[SUB]);SetTextColor(dc,rgb(theme.ink));
            if self.caption_expanded.get(){
                let mut measure=g.rect(0,0,width,0);DrawTextW(dc,words.as_ptr(),words.len()as i32,&mut measure,DT_WORDBREAK|DT_CALCRECT|DT_NOPREFIX);
                let full=g.unit(measure.bottom).max(0);let scroll=self.caption_scroll.get().clamp(0,(full-area_h+10).max(0));self.caption_scroll.set(scroll);
                let clip=g.rect(18,top,width,area_h);let saved=SaveDC(dc);if saved!=0{
                    IntersectClipRect(dc,clip.left,clip.top,clip.right,clip.bottom);
                    DrawTextW(dc,words.as_ptr(),words.len()as i32,&mut g.rect(18,top-scroll,width,full+8),DT_WORDBREAK|DT_NOPREFIX);
                    RestoreDC(dc,saved);}
            }else{DrawTextW(dc,words.as_ptr(),words.len()as i32,&mut g.rect(18,top,width,area_h),DT_WORDBREAK|DT_END_ELLIPSIS|DT_NOPREFIX);}
        }
        let(play,length)=self.player.borrow().as_ref().map_or((0.,0.),|p|p.time());
        if length>0.{let bar=g.w-36;let ratio=(play/length).clamp(0.,1.);p.fill(18,g.h-68,bar,4,theme.line);p.fill(18,g.h-68,(bar as f64*ratio)as i32,4,theme.accent);}
        let button=|x,w,label:&str,enabled:bool|{p.pill(x,g.h-51,w,34,7,theme.field,theme.base);p.text(x,g.h-51,w,34,label,SUB,if enabled{theme.ink}else{theme.secondary},DT_CENTER);};
        button(14,72,"‹ Назад",self.prev);button(92,70,"Далее ›",self.next);
        let playing=self.player.borrow().as_ref().is_some_and(|p|p.playing())||self.gif.borrow().as_ref().is_some_and(|p|p.playing());
        button(170,84,if self.fallback.borrow().is_some(){"Декодер…"}else if !self.ready.get(){"Повторить"}else if playing{"Пауза"}else{"Играть"},self.fallback.borrow().is_none()&&(!self.ready.get()||self.player.borrow().is_some()||self.gif.borrow().as_ref().is_some_and(|g|g.playable())));
        button(262,72,if self.muted.get(){"Звук вкл"}else{"Без звука"},self.player.borrow().is_some());
        button(g.w-100,86,"Закрыть",true);
    }
    unsafe fn click(&self,h:HWND,x:i32,y:i32){
        let g=Self::geo(h);
        if y>=g.h-58{
            if x>=g.w-102{EndDialog(h,0);return}
            if x<86&&self.prev{self.result.set(ResultAction::Prev);EndDialog(h,0);return}
            if (92..162).contains(&x)&&self.next{self.result.set(ResultAction::Next);EndDialog(h,0);return}
            if (170..254).contains(&x){
                let has_player=self.player.borrow().is_some();let has_gif=self.gif.borrow().is_some();let has_fallback=self.fallback.borrow().is_some();
                if has_player{if let Some(p)=self.player.borrow().as_ref(){let was=p.playing();p.toggle();self.paused_by_user.set(was);}}
                else if has_gif{if let Some(p)=self.gif.borrow_mut().as_mut(){p.toggle();}}
                else if !self.ready.get()&&!has_fallback{self.stop();self.ready.set(false);self.error.borrow_mut().clear();self.fetch();self.start_ready(h);}
            }
            if (262..334).contains(&x){if let Some(p)=self.player.borrow().as_ref(){self.muted.set(!self.muted.get());p.mute(self.muted.get());}}
        }else if y>=g.h-80&&y<g.h-58{
            if let Some(p)=self.player.borrow().as_ref(){let (_,time)=p.time();if time>0.{p.seek(time*((x-18)as f64/(g.w-36).max(1)as f64).clamp(0.,1.));}}
        }else if y>=g.h-77-self.caption_height(g)&&y<g.h-77&&!self.caption.is_empty(){
            self.caption_expanded.set(!self.caption_expanded.get());self.caption_scroll.set(0);self.layout(h);
        }
        InvalidateRect(h,null(),0);
    }
}
unsafe extern "system" fn proc(h:HWND,msg:u32,wp:usize,lp:isize)->isize{
    if msg==WM_INITDIALOG{SetWindowLongPtrW(h,GWLP_USERDATA,lp);(&*(lp as *const Viewer)).init(h);if IsWindow(h)!=0{crate::visual_system::dialog_theme(h);}return 0}
    let p=GetWindowLongPtrW(h,GWLP_USERDATA)as *const Viewer;if p.is_null(){return 0}let v=&*p;
    match msg{
        WM_SIZE=>v.layout(h),
        WM_DPICHANGED=>{let r=*(lp as *const RECT);SetWindowPos(h,null_mut(),r.left,r.top,r.right-r.left,r.bottom-r.top,SWP_NOZORDER|SWP_NOACTIVATE);v.layout(h);},
        WM_PAINT=>{let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(h,&mut ps);paint_buffered(dc,ps.rcPaint,|dc|v.draw(h,dc));EndPaint(h,&ps);},
        pictures::READY=>{v.cache.borrow_mut().drain();InvalidateRect(h,null(),0);},
        CHANGED=>{v.start_ready(h);InvalidateRect(h,null(),0);},
        WM_TIMER if wp==TIMER=>{if !v.scope(){EndDialog(h,0);}else{
            v.start_ready(h);v.fallback_tick(h);
            let mut redraw=!v.ready.get();
            if let Some(gif)=v.gif.borrow_mut().as_mut(){redraw|=gif.tick();}
            let failed={let player=v.player.borrow();if let Some(p)=player.as_ref(){
                let (position,duration)=p.time();if duration>0.&&position>0.{v.mark_visible();}
                redraw=true;
                !v.visible.get()&&!v.paused_by_user.get()&&v.player_started.get().is_some_and(|at|at.elapsed()>Duration::from_secs(6))&&(!p.playing()||duration<=0.)
            }else{false}};
            if failed{v.player.borrow_mut().take();let path=v.started_path.borrow().clone();v.queue_fallback(&path,"Windows не поддерживает этот поток.".into());}
            if redraw{InvalidateRect(h,null(),0);}
        }},
        WM_LBUTTONUP=>{let g=Viewer::geo(h);v.click(h,g.hit_unit(lp as i16 as i32),g.hit_unit((lp>>16)as i16 as i32));},
        WM_MOUSEWHEEL if v.caption_expanded.get()=>{
            let g=Viewer::geo(h);let mut p=POINT{x:lp as i16 as i32,y:(lp>>16)as i16 as i32};ScreenToClient(h,&mut p);let y=g.unit(p.y);
            if y>=g.h-77-v.caption_height(g)&&y<g.h-77{v.caption_scroll.set((v.caption_scroll.get()-((wp>>16)as i16 as i32)/2).max(0));InvalidateRect(h,null(),0);}
        },
        WM_KEYDOWN=>match wp as u16{VK_ESCAPE=>{EndDialog(h,0);},VK_LEFT if v.prev=>{v.result.set(ResultAction::Prev);EndDialog(h,0);},VK_RIGHT if v.next=>{v.result.set(ResultAction::Next);EndDialog(h,0);},VK_SPACE=>{if let Some(p)=v.player.borrow().as_ref(){let was=p.playing();p.toggle();v.paused_by_user.set(was);}else if let Some(p)=v.gif.borrow_mut().as_mut(){p.toggle();}},_=>{}},
        WM_GETMINMAXINFO=>{let m=&mut *(lp as *mut MINMAXINFO);let dpi=GetDpiForWindow(h).max(96)as i32;m.ptMinTrackSize.x=scale(450,dpi);m.ptMinTrackSize.y=scale(370,dpi);},
        WM_CLOSE=>{v.stop();EndDialog(h,0);},WM_DESTROY=>{KillTimer(h,TIMER);v.stop();},WM_ERASEBKGND=>return 1,_=>return 0
    }1
}
