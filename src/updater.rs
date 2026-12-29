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
    next:Option<Instant>,checking:Option<mpsc::Receiver<Result<Option<(Release,String)>,String>>>,
    release:Option<Release>,notified:Option<Version>,download:Option<Download>,install:Option<Installation>,
    status:String,notes:String,last_cleanup:Option<Instant>,
}
impl State {
    fn active(&self)->bool{self.download.is_some()||self.install.is_some()}
    fn caption(&self)->Option<String>{
        if self.install.is_some(){Some("Подготовка…".into())}
        else if let Some(d)=&self.download{let n=d.progress.load(Ordering::Acquire);if n>=d.rel.size{Some("Проверка…".into())}else{Some(format!("Подготовка {}%",update_ui::percent(n,d.rel.size)))}}
        else if self.release.is_some(){Some(if !self.status.is_empty()&&!self.status.starts_with("Новая версия:"){"Повторить"}else{"Обновить"}.into())}else{None}
    }
}
fn package_managed() -> bool {
    std::env::var("AYUHADAL_PACKAGE_MANAGED").as_deref() == Ok("1")
}

impl App{
    unsafe fn update_error_notice(&self,text:&str){
        if self.locked.get()||self.busy.get(){return}
        if IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0{self.tray_update_notice(text);}
    }
    pub unsafe fn update_start(&self){
        if package_managed() { return; }
        self.updater.borrow_mut().next=Some(Instant::now());
        SetTimer(self.hwnd,timer_ids::UPDATE,500,None);
    }
    fn update_check(&self){
        let mut s=self.updater.borrow_mut();
        if s.active()||s.checking.is_some(){return}
        let (tx,rx)=mpsc::channel();
        s.status="Проверяю GitHub…".into();
        s.next=Some(Instant::now()+CHECK_INTERVAL);
        match std::thread::Builder::new().name("Hadal Release Check".into()).spawn(move||{let checked=update_http::latest_info(update_install::current()).and_then(|candidate|{if let Some((rel,_))=candidate.as_ref(){update_http::signed(rel,&AtomicBool::new(false))?;}Ok(candidate)});let _=tx.send(checked);}){
            Ok(_)=>s.checking=Some(rx),Err(_)=>s.status="Не удалось запустить проверку".into()
        }
    }
    pub fn update_setting(&self)->(String,String){
        if package_managed() {
            return ("Обновление через Arch Linux".into(), "Установи новую версию пакета AyuHadal-linux.".into());
        }
        let s=self.updater.borrow();
        if let Some(caption)=s.caption(){
            let detail=if let Some(rel)=&s.release{
                if let Some(d)=&s.download {
                    format!("{} · подготовлено {} · нажми для отмены",rel.version.tag(),
                        update_ui::progress(d.progress.load(Ordering::Acquire),d.rel.size))
                } else {
                    let progress=if s.install.is_some(){"Проверка и подготовка замены".into()}else{s.status.clone()+" · Что нового"};
                    format!("{} · до {} МиБ · {}",rel.version.tag(),update_ui::package_size(rel.size),progress)
                }
            }else{"Не закрывай Hadal во время установки".into()};
            return (caption,detail)
        }
        let status=if s.status.is_empty(){"Проверка обновлений при запуске и каждые 10 минут".into()}else{s.status.clone()};
        ("Проверить обновления".into(),status)
    }
    pub fn update_button_visible(&self)->bool{self.updater.borrow().caption().is_some()}
    pub(crate) fn update_rect(&self,g:Geo)->[i32;4]{crate::sidebar_layout::update(g)}
    pub fn update_button_hit(&self,x:i32,y:i32)->bool{
        if self.panel.open()||!self.update_button_visible(){return false}
        let [l,t,w,h]=self.update_rect(self.geo.get());
        (l..l+w).contains(&x)&&(t..t+h).contains(&y)
    }
    pub unsafe fn draw_update_button(&self,p:&Pen,t:&view::Theme){
        if let Some(caption)=self.updater.borrow().caption(){
            let [x,y,w,h]=self.update_rect(p.g);
            p.pill(x,y,w,h,10,t.accent,t.rail);
            let caption=caption.split_whitespace().last().filter(|v|v.ends_with('%')).unwrap_or(if caption=="Повторить"{"Повтор"}else if caption=="Обновить"{"Обнов."}else{"Ждите"});
            p.text(x+3,y,w-6,h,caption,SMALL,crate::visual_system::on_accent(t.accent),DT_CENTER);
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
            Ok(_)=>{s.download=Some(Download{rel,rx,progress,cancel});s.status="Подготовка проверенного пакета".into();},
            Err(_)=>s.status="Не удалось начать загрузку обновления".into()
        }
    }
    pub unsafe fn update_action(&self){
        if package_managed() {
            self.alert("Обновления этой сборки устанавливаются через пакет AyuHadal-linux.");
            return;
        }
        if self.busy.get()||self.locked.get(){return}
        let (active,install,release)={
            let s=self.updater.borrow();(s.download.is_some(),s.install.is_some(),s.release.clone())
        };
        if install{
            let version=release.as_ref().map(|r|r.version.tag()).unwrap_or_default();
            if self.approve("Подготовка обновления",&format!("{version}\nПроверенный архив готовится к замене приложения. Можно отменить до переключения; текущая версия и данные сохранятся."),"Отменить подготовку"){
                let mut s=self.updater.borrow_mut();if s.release==release&&s.install.as_ref().is_some_and(|i|!i.committed){let install=s.install.take();s.status="Установка отменена".into();drop(s);drop(install);self.redraw();}}
            return
        }
        if active{
            let detail={let state=self.updater.borrow();state.download.as_ref().map(|d|{let done=d.progress.load(Ordering::Acquire).min(d.rel.size);format!("{} · подготовлено {}\n{}",d.rel.version.tag(),update_ui::progress(done,d.rel.size),if done>=d.rel.size{"Проверка подписи, хэша и содержимого"}else{"Проверка локальных компонентов и загрузка недостающих"})}).unwrap_or_default()};
            if self.approve("Обновление Hadal",&format!("{detail}\n\nОтмена не изменит текущую версию."),"Отменить загрузку"){
                // The download may finish during this modal and start a
                // helper, but update_tick cannot commit while the modal owns
                // busy. Cancel either phase of this exact release.
                let mut s=self.updater.borrow_mut();
                if s.release==release&&s.install.as_ref().is_none_or(|i|!i.committed){
                    let download=s.download.take();let install=s.install.take();s.status="Загрузка отменена".into();drop(s);drop(download);drop(install);self.redraw();
                }
            }
            return;
        }
        if let Some(rel)=release{
            let notes=self.updater.borrow().notes.clone();let notes=if notes.trim().is_empty(){"Автор релиза не добавил описание.".into()}else{notes};
            let note=std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
                .map(|p|update_ui::migration_note(&p.join("Hadal"),rel.version)).unwrap_or_default();
            let text=format!("Текущая версия · {}\nДоступна · {} · до {} МиБ\nСовпавшие подписанные компоненты будут использованы повторно.\nОфициальный GitHub · подпись проверена{note}\n\nИзменения от автора релиза\n{notes}\n\nСкачивание и установка начнутся после подтверждения.",env!("HADAL_BUILD"),rel.version.tag(),update_ui::package_size(rel.size));
            if self.approve("Обновление Hadal",&text,"Скачать и установить")&&self.updater.borrow().release.as_ref()==Some(&rel){self.download_update(rel);self.redraw();}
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
                Ok(Some((r,notes)))=>{s.status=format!("Новая версия: {}",r.version.tag());s.release=Some(r);s.notes=notes;},
                Ok(None)=>{s.status="Новая стабильная версия не найдена".into();s.release=None;s.notes.clear();},
                Err(e)=>{s.release=None;s.notes.clear();s.status=format!("Не удалось проверить обновления: {e}");},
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
            // A release discovery never opens a modal or starts downloading.
            // The header/About card is available immediately and the tray
            // message is shown only when the main window is out of sight.
            if IsWindowVisible(self.hwnd)==0||IsIconic(self.hwnd)!=0{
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
