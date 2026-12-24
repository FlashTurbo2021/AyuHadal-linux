//! Native update UI. No automatic installation; only the Update button or
//! explicit confirmation can begin a download, followed by checkpoint/exit.
use super::*;
use crate::{update_data::{Release,Version},update_http,update_install};
use std::{path::PathBuf,process::Child,sync::{Arc,mpsc,atomic::{AtomicU64,AtomicBool,Ordering}},time::{Instant,Duration}};
const CHECK_INTERVAL:Duration=Duration::from_secs(10*60);
struct Download{rel:Release,rx:mpsc::Receiver<Result<PathBuf,String>>,progress:Arc<AtomicU64>,cancel:Arc<AtomicBool>}
impl Drop for Download{fn drop(&mut self){self.cancel.store(true,Ordering::Release);if let Ok(Ok(stage))=self.rx.try_recv(){let _=std::thread::Builder::new().name("Hadal cancelled update cleanup".into()).spawn(move||update_install::clean(&stage));}}}
struct Installation{stage:PathBuf,child:Child,since:Instant,committed:bool}
impl Drop for Installation{
    fn drop(&mut self){if !self.committed{let _=self.child.kill();let _=self.child.wait();update_install::clean(&self.stage);}}
}
#[derive(Default)]
pub struct State{
    next:Option<Instant>,checking:Option<mpsc::Receiver<Result<Option<Release>,String>>>,
    release:Option<Release>,notified:Option<Version>,download:Option<Download>,install:Option<Installation>,
    status:String,last_cleanup:Option<Instant>,
}
impl State {
    fn active(&self)->bool{self.download.is_some()||self.install.is_some()}
    fn caption(&self)->Option<String>{
        if self.install.is_some(){Some("Установка…".into())}
        else if let Some(d)=&self.download{Some(format!("Скачивание {}%",(d.progress.load(Ordering::Acquire)*100/d.rel.size.max(1)).min(100)))}
        else if self.release.is_some(){Some("Обновить".into())}else{None}
    }
}
impl App{
    unsafe fn update_error_notice(&self,text:&str){
        if self.locked.get()||self.busy.get(){return}
        if IsWindowVisible(self.hwnd)!=0&&IsIconic(self.hwnd)==0{self.alert(text);}
        else{self.tray_update_notice(text);}
    }
    pub unsafe fn update_start(&self){
        self.updater.borrow_mut().next=Some(Instant::now());
        SetTimer(self.hwnd,timer_ids::UPDATE,500,None);
    }
    fn update_check(&self){
        let mut s=self.updater.borrow_mut();
        if s.active()||s.checking.is_some(){return}
        let (tx,rx)=mpsc::channel();
        s.status="Проверяю GitHub…".into();
        s.next=Some(Instant::now()+CHECK_INTERVAL);
        match std::thread::Builder::new().name("Hadal Release Check".into()).spawn(move||{let _=tx.send(update_http::latest(update_install::current()));}){
            Ok(_)=>s.checking=Some(rx),Err(_)=>s.status="Не удалось запустить проверку".into()
        }
    }
    pub fn update_setting(&self)->(String,String){
        let s=self.updater.borrow();
        if let Some(caption)=s.caption(){
            let detail=if let Some(rel)=&s.release{format!("Официальный GitHub · {}",rel.version.tag())}else{"Не закрывай Hadal во время установки".into()};
            return (caption,detail)
        }
        let status=if s.status.is_empty(){"Проверка обновлений при запуске и каждые 10 минут".into()}else{s.status.clone()};
        ("Проверить обновления".into(),status)
    }
    pub fn update_button_visible(&self)->bool{self.updater.borrow().caption().is_some()}
    fn update_rect(&self,g:Geo)->[i32;4]{
        let x=if self.nav.open.get(){54}else{15};
        [x,9,(g.side-x-104).clamp(100,145),34]
    }
    pub fn update_button_hit(&self,x:i32,y:i32)->bool{
        if self.panel.open()||!self.update_button_visible(){return false}
        let [l,t,w,h]=self.update_rect(self.geo.get());
        (l..l+w).contains(&x)&&(t..t+h).contains(&y)
    }
    pub unsafe fn draw_update_button(&self,p:&Pen,t:&view::Theme){
        if let Some(caption)=self.updater.borrow().caption(){
            let [x,y,w,h]=self.update_rect(p.g);
            p.pill(x,y,w,h,10,t.accent,t.base);
            p.text(x+3,y,w-6,h,&caption,SMALL,crate::visual_system::on_accent(t.accent),DT_CENTER);
        }
    }
    fn download_update(&self,rel:Release){
        let mut s=self.updater.borrow_mut();
        if s.active(){return}
        let progress=Arc::new(AtomicU64::new(0));let cancel=Arc::new(AtomicBool::new(false));
        let p=progress.clone();let c=cancel.clone();let r=rel.clone();let (tx,rx)=mpsc::channel();
        match std::thread::Builder::new().name("Hadal Update Download".into()).spawn(move||{
            let result=update_install::prepare(&r,&p,&c);
            if let Err(mpsc::SendError(Ok(stage)))=tx.send(result){update_install::clean(&stage);}
        }){
            Ok(_)=>{s.download=Some(Download{rel,rx,progress,cancel});s.status="Загрузка проверенного пакета".into();},
            Err(_)=>s.status="Не удалось начать загрузку обновления".into()
        }
    }
    pub unsafe fn update_action(&self){
        if self.busy.get()||self.locked.get(){return}
        let (active,install,release)={
            let s=self.updater.borrow();(s.download.is_some(),s.install.is_some(),s.release.clone())
        };
        if install{return}
        if active{
            if self.approve("Отменить загрузку?","Загрузка обновления будет отменена. Текущая версия не изменится.","Отменить загрузку"){
                self.updater.borrow_mut().download.take();self.updater.borrow_mut().status="Загрузка отменена".into();self.redraw();
            }
            return;
        }
        if let Some(rel)=release{
            let text=format!("Доступна версия {}. Скачать проверенный пакет с официального GitHub ({} МБ) и установить его? Hadal сохранит данные и перезапустится после выхода.",rel.version.tag(),rel.size.div_ceil(1024*1024));
            if self.approve("Обновление Hadal",&text,"Обновиться"){self.download_update(rel);self.redraw();}
        }else{self.update_check();self.redraw();}
    }
    pub unsafe fn update_tick(&self){
        // Keep cleanup infrequent. It deletes only completed updater-owned
        // staging files, never any profile or unknown directory.
        let cleanup={let mut s=self.updater.borrow_mut();if !s.active()&&s.last_cleanup.is_none_or(|t|t.elapsed()>Duration::from_secs(30)){s.last_cleanup=Some(Instant::now());true}else{false}};
        if cleanup{let _=std::thread::Builder::new().name("Hadal update cleanup".into()).spawn(update_install::cleanup_finished);}
        let check={let s=self.updater.borrow();!s.active()&&s.checking.is_none()&&s.next.is_some_and(|t|t<=Instant::now())};
        if check{self.update_check();}
        let checked={
            let s=self.updater.borrow();
            s.checking.as_ref().and_then(|r|match r.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Проверка прервана".into())),Err(mpsc::TryRecvError::Empty)=>None})
        };
        if let Some(result)=checked{
            let mut s=self.updater.borrow_mut();s.checking.take();
            match result{
                Ok(Some(r))=>{s.status=format!("Новая версия: {}",r.version.tag());s.release=Some(r);},
                Ok(None)=>{s.status="Новая стабильная версия не найдена".into();s.release=None;},
                Err(e)=>s.status=format!("Не удалось проверить обновления: {e}"),
            }
            drop(s);self.redraw();
        }
        // Notify once per release, after other modal operations complete.
        // This is a genuine user confirmation; cancellation leaves a button.
        let announcement=if !self.busy.get()&&!self.locked.get(){
            let mut s=self.updater.borrow_mut();
            if !s.active(){
                if let Some(r)=s.release.clone().filter(|r|s.notified!=Some(r.version)){
                    s.notified=Some(r.version);Some(r)
                }else{None}
            }else{None}
        }else{None};
        if let Some(r)=announcement{
            let mut flash=FLASHWINFO{cbSize:std::mem::size_of::<FLASHWINFO>()as u32,hwnd:self.hwnd,dwFlags:FLASHW_ALL,uCount:3,dwTimeout:0};
            FlashWindowEx(&mut flash);
            if IsWindowVisible(self.hwnd)!=0&&IsIconic(self.hwnd)==0{
                let text=format!("Вышла версия {}. Скачать проверенное обновление с официального GitHub ({} МБ)? Можно обновиться позже кнопкой в клиенте.",r.version.tag(),r.size.div_ceil(1024*1024));
                if self.approve("Доступно обновление Hadal",&text,"Обновиться"){self.download_update(r);}
            }else{
                self.tray_update_notice(&format!("Доступна версия {}. Открой Hadal и нажми «Обновить».",r.version.tag()));
            }
            self.redraw();
        }
        let delivered={
            let s=self.updater.borrow();
            s.download.as_ref().and_then(|d|match d.rx.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Загрузка прервана".into())),Err(mpsc::TryRecvError::Empty)=>None})
        };
        if let Some(result)=delivered{
            let rel={let mut s=self.updater.borrow_mut();s.download.take().map(|d|d.rel.clone())};
            match(result,rel){
                (Ok(stage),Some(rel))=> match update_install::launch(&stage,&rel){
                    Ok(child)=>self.updater.borrow_mut().install=Some(Installation{stage,child,since:Instant::now(),committed:false}),
                    Err(e)=>{update_install::clean(&stage);self.updater.borrow_mut().status=e.clone();self.update_error_notice(&e);}
                },
                (Err(e),_)=>{self.updater.borrow_mut().status=e.clone();self.update_error_notice(&e);},
                (Ok(stage),None)=>update_install::clean(&stage),
            }
            self.redraw();
        }
        let failed={
            let mut s=self.updater.borrow_mut();
            s.install.as_mut().and_then(|i|{
                match i.child.try_wait(){
                    Ok(Some(_))=>Some(update_install::error(&i.stage).unwrap_or_else(||"Помощник обновления завершился до установки".into())),
                    Err(_)=>Some("Не удалось проверить помощник обновления".into()),
                    Ok(None) if i.since.elapsed()>Duration::from_secs(180)&&!update_install::ready(&i.stage)=>Some("Помощник обновления не подготовил установку вовремя".into()),
                    _=>None,
                }
            })
        };
        if let Some(e)=failed{
            let mut s=self.updater.borrow_mut();s.install.take();s.status=e.clone();drop(s);
            self.update_error_notice(&e);self.redraw();
        }
        if self.updater.borrow().active(){self.redraw();}
        if self.busy.get()||self.locked.get(){return}
        let stage={
            let s=self.updater.borrow();
            s.install.as_ref().filter(|i|update_install::ready(&i.stage)).map(|i|i.stage.clone())
        };
        if let Some(stage)=stage{
            // The same shutdown checkpoint used for normal exit. Do not
            // authorize the helper if the user decides to keep waiting.
            if IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0{self.tray_restore();}
            if !self.leave_ready(){
                self.updater.borrow_mut().install.take();
                self.updater.borrow_mut().status="Установка отменена".into();
                self.redraw();return;
            }
            let mut s=self.updater.borrow_mut();
            if let Some(i)=s.install.as_mut().filter(|i|i.stage==stage){
                if let Err(e)=update_install::commit(&stage){s.install.take();s.status=e.clone();drop(s);self.alert(&e);return;}
                i.committed=true;
                drop(s);
                self.resume.borrow_mut().loaded=false;
                DestroyWindow(self.hwnd);
            }
        }
    }
    pub fn update_stop(&self){
        let mut s=self.updater.borrow_mut();
        s.download.take();s.install.take();s.checking.take();
    }
}
