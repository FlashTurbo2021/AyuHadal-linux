//! Standalone portable native installer. It downloads only the latest stable
//! package from the pinned GitHub release repository after user confirmation.
#![windows_subsystem = "windows"]
#![allow(dead_code)]
#[path="../update_data.rs"] mod update_data;
#[path="../update_ui.rs"] mod update_ui;
#[path="../update_http.rs"] mod update_http;
#[path="../release_signature.rs"] mod release_signature;
#[path="../prerequisites.rs"] mod prerequisites;
#[path="../update_install.rs"] mod update_install;
#[path="../update_winfile.rs"] mod update_winfile;
#[path="../installer_data.rs"] mod installer_data;
#[path="../install_integration.rs"] mod install_integration;
#[path="../autostart.rs"] mod autostart;
#[path="../toast_shell.rs"] mod toast_shell;
#[path="../installer_fs.rs"] mod installer_fs;
#[path="../shortcuts.rs"] mod shortcuts;
#[path="../runtime_ownership.rs"] mod runtime_ownership;
#[path="../uninstall.rs"] mod uninstall;
use installer_fs::{Installed,Plan};
use update_data::{Release,Version};
use std::{path::PathBuf,ptr::{null,null_mut},sync::{Arc,mpsc,atomic::{AtomicU8,AtomicU64,AtomicBool,Ordering}}};
use windows_sys::{core::w,Win32::{Foundation::*,Graphics::Gdi::*,System::LibraryLoader::GetModuleHandleW,UI::{Controls::*,HiDpi::{GetDpiForWindow,AdjustWindowRectExForDpi},Input::KeyboardAndMouse::EnableWindow,WindowsAndMessaging::*}}};
use windows::{core::PCWSTR,Win32::{Foundation::HWND as ComHwnd,System::Com::{CoCreateInstance,CoInitializeEx,CoTaskMemFree,CoUninitialize,CLSCTX_INPROC_SERVER,COINIT_APARTMENTTHREADED},UI::Shell::{IFileOpenDialog,FileOpenDialog,FOLDERID_LocalAppData,SHGetKnownFolderPath,KNOWN_FOLDER_FLAG,FOS_PICKFOLDERS,FOS_FORCEFILESYSTEM,FOS_PATHMUSTEXIST,FOS_NOCHANGEDIR,SIGDN_FILESYSPATH}}};
const BROWSE:usize=101;const INSTALL:usize=102;const CHECK:usize=103;const CANCEL:usize=104;const RECOVER:usize=105;const SHORTCUT:usize=106;const LAUNCH:usize=107;const DESKTOP:usize=108;const UNINSTALL:usize=109;const PURGE:usize=110;const OFFLINE:usize=111;const NOTICES:usize=112;
const LOCAL_DATA:usize=113;
const CLIENT_W:i32=632;const CLIENT_H:i32=507;
fn client_height(expanded:bool)->i32 { if expanded {588} else {CLIENT_H} }
const TIMER:usize=1;
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
unsafe fn text(h:HWND,s:&str){SetWindowTextW(h,wide(s).as_ptr());}
unsafe fn get_text(h:HWND)->String{let n=GetWindowTextLengthW(h).clamp(0,8192)as usize;let mut b=vec![0u16;n+1];let got=GetWindowTextW(h,b.as_mut_ptr(),b.len()as i32).max(0)as usize;String::from_utf16_lossy(&b[..got])}
unsafe fn alert(h:HWND,message:&str){MessageBoxW(h,wide(message).as_ptr(),w!("Hadal · Установщик"),MB_OK|MB_ICONWARNING);}
unsafe fn confirm(h:HWND,title:&str,message:&str)->bool{MessageBoxW(h,wide(message).as_ptr(),wide(title).as_ptr(),MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2)==IDYES}
unsafe fn checked(h:HWND)->bool{SendMessageW(h,BM_GETCHECK,0,0)==BST_CHECKED as isize}
unsafe fn known(id:&windows::core::GUID)->Result<PathBuf,String>{
    let p=SHGetKnownFolderPath(id,KNOWN_FOLDER_FLAG(0),None).map_err(|e|format!("Не удалось найти папку пользователя Windows: {e}"))?;
    let value=p.to_string().map(PathBuf::from).map_err(|_|"Некорректный путь папки пользователя".into());CoTaskMemFree(Some(p.0.cast()));value
}
unsafe fn choose(owner:HWND)->Result<Option<PathBuf>,String>{
    let dialog:IFileOpenDialog=CoCreateInstance(&FileOpenDialog,None,CLSCTX_INPROC_SERVER).map_err(|e|format!("Не удалось открыть выбор папки: {e}"))?;
    let options=dialog.GetOptions().map_err(|e|e.to_string())?;dialog.SetOptions(options|FOS_PICKFOLDERS|FOS_FORCEFILESYSTEM|FOS_PATHMUSTEXIST|FOS_NOCHANGEDIR).map_err(|e|e.to_string())?;
    dialog.SetTitle(PCWSTR(wide("Выбери папку установки Hadal").as_ptr())).map_err(|e|e.to_string())?;
    if let Err(e)=dialog.Show(ComHwnd(owner.cast())){if e.code().0 as u32==0x800704c7{return Ok(None)}return Err(e.to_string())}
    let p=dialog.GetResult().and_then(|v|v.GetDisplayName(SIGDN_FILESYSPATH)).map_err(|e|e.to_string())?;
    let path=p.to_string().map(PathBuf::from).map_err(|_|"Некорректный путь папки".to_owned());CoTaskMemFree(Some(p.0.cast()));path.map(Some)
}
#[derive(Default)]struct Controls{title:HWND,sub:HWND,version:HWND,path_label:HWND,path:HWND,browse:HWND,shortcut:HWND,desktop:HWND,launch:HWND,progress:HWND,status:HWND,check:HWND,recover:HWND,install:HWND,cancel:HWND,uninstall:HWND,local_data:HWND,purge_hint:HWND,purge:HWND,offline:HWND,notices:HWND}
struct Work{rx:mpsc::Receiver<Result<Installed,String>>,phase:Arc<AtomicU8>,cancel:Arc<AtomicBool>,progress:Arc<AtomicU64>,size:u64,make_shortcut:bool,make_desktop:bool,launch:bool}
struct State{controls:Controls,profile:PathBuf,default_path:PathBuf,release:Option<Release>,offline:Option<PathBuf>,lookup:Option<mpsc::Receiver<Result<Option<Release>,String>>>,work:Option<Work>,recovery:Option<mpsc::Receiver<Result<(),String>>>,removal:Option<mpsc::Receiver<Result<String,String>>>,close_after:bool,expanded:bool,font:HFONT,title_font:HFONT}
impl State{
    fn new(profile:PathBuf,default_path:PathBuf)->Self{Self{controls:Default::default(),profile,default_path,release:None,offline:None,lookup:None,work:None,recovery:None,removal:None,close_after:false,expanded:false,font:null_mut(),title_font:null_mut()}}
    fn busy(&self)->bool{self.work.is_some()||self.recovery.is_some()||self.removal.is_some()}
    unsafe fn control(h:HWND,class:*const u16,label:&str,style:u32,id:usize,ex:u32)->HWND{CreateWindowExW(ex,class,wide(label).as_ptr(),WS_CHILD|WS_VISIBLE|style,0,0,1,1,h,id as HMENU,GetModuleHandleW(null()),null())}
    unsafe fn init(&mut self,h:HWND)->bool{
        let c=&mut self.controls;
        c.title=Self::control(h,w!("STATIC"),"Установка Hadal",0,0,0);
        c.sub=Self::control(h,w!("STATIC"),"Нативный клиент Telegram · Windows x64",0,0,0);
        c.notices=Self::control(h,w!("BUTTON"),"Лицензии",WS_TABSTOP|BS_PUSHBUTTON as u32,NOTICES,0);
        c.version=Self::control(h,w!("STATIC"),"Проверяю стабильный релиз GitHub…",0,0,0);
        c.path_label=Self::control(h,w!("STATIC"),"Папка установки:",0,0,0);
        c.path=Self::control(h,w!("EDIT"),&self.default_path.to_string_lossy(),WS_TABSTOP|ES_AUTOHSCROLL as u32,0,WS_EX_CLIENTEDGE);
        SendMessageW(c.path,EM_SETLIMITTEXT,4096,0);
        c.browse=Self::control(h,w!("BUTTON"),"Обзор…",WS_TABSTOP|BS_PUSHBUTTON as u32,BROWSE,0);
        c.shortcut=Self::control(h,w!("BUTTON"),"Добавить Hadal в меню «Пуск» и поиск Windows",WS_TABSTOP|BS_AUTOCHECKBOX as u32,SHORTCUT,0);
        c.desktop=Self::control(h,w!("BUTTON"),"Создать ярлык на рабочем столе",WS_TABSTOP|BS_AUTOCHECKBOX as u32,DESKTOP,0);
        SendMessageW(c.shortcut,BM_SETCHECK,BST_CHECKED as usize,0);
        SendMessageW(c.desktop,BM_SETCHECK,BST_CHECKED as usize,0);
        c.launch=Self::control(h,w!("BUTTON"),"Запустить Hadal после установки",WS_TABSTOP|BS_AUTOCHECKBOX as u32,LAUNCH,0);
        c.progress=Self::control(h,w!("msctls_progress32"),"",PBS_SMOOTH as u32,0,0);
        SendMessageW(c.progress,PBM_SETRANGE32,0,100);
        c.status=Self::control(h,w!("STATIC"),"Будет установлен только официальный пакет GitHub. Данные профилей остаются на месте.",0,0,0);
        c.check=Self::control(h,w!("BUTTON"),"Проверить",WS_TABSTOP|BS_PUSHBUTTON as u32,CHECK,0);
        c.recover=Self::control(h,w!("BUTTON"),"Восстановить",WS_TABSTOP|BS_PUSHBUTTON as u32,RECOVER,0);
        c.install=Self::control(h,w!("BUTTON"),"Установить",WS_TABSTOP|BS_DEFPUSHBUTTON as u32,INSTALL,0);
        c.cancel=Self::control(h,w!("BUTTON"),"Закрыть",WS_TABSTOP|BS_PUSHBUTTON as u32,CANCEL,0);
        c.uninstall=Self::control(h,w!("BUTTON"),"Удалить Hadal (сохранить профили)",WS_TABSTOP|BS_PUSHBUTTON as u32,UNINSTALL,0);
        c.offline=Self::control(h,w!("BUTTON"),"Из пакета…",WS_TABSTOP|BS_PUSHBUTTON as u32,OFFLINE,0);
        c.local_data=Self::control(h,w!("BUTTON"),"Локальные данные ▸",WS_TABSTOP|BS_AUTOCHECKBOX as u32|BS_PUSHLIKE as u32,LOCAL_DATA,0);
        c.purge_hint=Self::control(h,w!("STATIC"),"Необратимое удаление всех профилей текущего пользователя Windows, включая сеансы, ключи, черновики и кэш.",0,0,0);
        c.purge=Self::control(h,w!("BUTTON"),"Удалить все локальные профили…",WS_TABSTOP|BS_PUSHBUTTON as u32,PURGE,0);
        if [c.title,c.sub,c.version,c.path_label,c.path,c.browse,c.shortcut,c.desktop,c.launch,c.progress,c.status,c.check,c.recover,c.install,c.cancel,c.uninstall,c.local_data,c.purge_hint,c.purge,c.offline,c.notices].iter().any(|v|v.is_null()){return false}
        self.layout(h);SetTimer(h,TIMER,100,None);self.check();self.refresh();true
    }
    unsafe fn layout(&mut self,h:HWND){
        let dpi=GetDpiForWindow(h).max(96)as i32;let mut client:RECT=std::mem::zeroed();GetClientRect(h,&mut client);
        let effective=dpi.min(((client.right-client.left).max(1)*96/CLIENT_W).max(48)).min(((client.bottom-client.top).max(1)*96/client_height(self.expanded)).max(48));
        let scale=|v:i32|v*effective/96;
        let old_font=self.font;let old_title=self.title_font;
        self.font=CreateFontW(-scale(15),0,0,0,FW_NORMAL as i32,0,0,0,DEFAULT_CHARSET as u32,OUT_DEFAULT_PRECIS as u32,CLIP_DEFAULT_PRECIS as u32,CLEARTYPE_QUALITY as u32,DEFAULT_PITCH as u32,w!("Segoe UI"));
        self.title_font=CreateFontW(-scale(28),0,0,0,FW_SEMIBOLD as i32,0,0,0,DEFAULT_CHARSET as u32,OUT_DEFAULT_PRECIS as u32,CLIP_DEFAULT_PRECIS as u32,CLEARTYPE_QUALITY as u32,DEFAULT_PITCH as u32,w!("Segoe UI"));
        let c=&self.controls;let place=|win:HWND,x:i32,y:i32,wid:i32,hei:i32|{MoveWindow(win,scale(x),scale(y),scale(wid),scale(hei),1);let font=if win==c.title{self.title_font}else{self.font};SendMessageW(win,WM_SETFONT,font as usize,1);};
        place(c.title,22,17,580,40);place(c.sub,24,57,442,22);place(c.notices,472,51,136,30);place(c.version,24,89,440,25);place(c.offline,472,87,136,30);
        place(c.path_label,24,125,580,22);place(c.path,24,151,470,30);place(c.browse,502,150,106,32);
        place(c.shortcut,24,194,570,25);place(c.desktop,24,224,570,25);place(c.launch,24,254,570,25);
        place(c.progress,24,294,584,19);place(c.status,24,324,584,85);
        place(c.check,24,418,125,34);place(c.recover,156,418,134,34);place(c.install,343,418,137,34);place(c.cancel,488,418,120,34);
        place(c.uninstall,24,461,285,34);
        place(c.local_data,323,461,285,34);
        place(c.purge_hint,24,503,584,38);
        place(c.purge,323,542,285,34);
        for hwnd in [c.purge_hint,c.purge] {
            ShowWindow(hwnd,if self.expanded{SW_SHOWNOACTIVATE}else{SW_HIDE});
        }
        if !old_font.is_null(){DeleteObject(old_font);}if !old_title.is_null(){DeleteObject(old_title);}
        InvalidateRect(h,null(),1);
    }
    unsafe fn toggle_data(&mut self,h:HWND) {
        if self.busy(){return}
        self.expanded=checked(self.controls.local_data);
        text(self.controls.local_data,if self.expanded {"Локальные данные ▾"}else{"Локальные данные ▸"});
        let mut r:RECT=std::mem::zeroed();
        GetWindowRect(h,&mut r);
        fit_window(h,Some(&r),self.expanded);
        self.layout(h);
        self.refresh();
    }

    unsafe fn refresh(&self){let c=&self.controls;let active=self.busy();let checking=self.lookup.is_some();
        for control in [c.path,c.browse,c.shortcut,c.desktop,c.launch,c.recover,c.uninstall,c.local_data,c.offline]{EnableWindow(control,i32::from(!active));}
        EnableWindow(c.purge,i32::from(!active&&self.expanded));
        EnableWindow(c.install,i32::from(!active&&!checking&&self.release.is_some()));EnableWindow(c.check,i32::from(!active&&!checking));
        if let Some(w)=&self.work{let phase=w.phase.load(Ordering::Acquire);text(c.cancel,if phase==installer_fs::COMMIT{"Установка…"}else if phase==installer_fs::CANCELLED{"Отменяю…"}else{"Отмена"});EnableWindow(c.cancel,i32::from(phase<installer_fs::COMMIT));}
        else if self.recovery.is_some()||self.removal.is_some(){text(c.cancel,"Операция…");EnableWindow(c.cancel,0);}
        else{text(c.cancel,"Закрыть");EnableWindow(c.cancel,1);}
    }
    unsafe fn check(&mut self){if self.lookup.is_some()||self.busy(){return}self.release=None;self.offline=None;text(self.controls.version,"Проверяю стабильный релиз GitHub…");text(self.controls.status,"Обращаюсь к официальному GitHub API без учётных данных.");
        let(tx,rx)=mpsc::channel();match std::thread::Builder::new().name("Hadal installer release check".into()).spawn(move||{let _=tx.send(update_http::latest(Version([0,0,0,0])));}){Ok(_)=>self.lookup=Some(rx),Err(_)=>text(self.controls.status,"Не удалось начать проверку.")}self.refresh();}
    unsafe fn cancel(&mut self,h:HWND,close:bool){
        if self.recovery.is_some()||self.removal.is_some(){if close{alert(h,"Дождись завершения операции. Она не может быть безопасно прервана.");}return}
        if let Some(w)=&self.work{loop{let phase=w.phase.load(Ordering::Acquire);if phase==installer_fs::COMMIT{if close{alert(h,"Установка уже меняет проверенные файлы. Дождись завершения.");}return}if phase==installer_fs::CANCELLED{break}if w.phase.compare_exchange(phase,installer_fs::CANCELLED,Ordering::AcqRel,Ordering::Acquire).is_ok(){w.cancel.store(true,Ordering::Release);break}}
            self.close_after|=close;text(self.controls.status,"Отменяю загрузку или проверку. Текущие файлы не меняются.");self.refresh();return}
        DestroyWindow(h);
    }
    unsafe fn offline(&mut self,h:HWND){if self.busy(){return}let dir=match choose(h){Ok(Some(p))=>p,Ok(None)=>return,Err(e)=>{alert(h,&e);return}};match release_signature::local(&dir).and_then(|s|s.release()){Ok(r)=>{self.lookup.take();self.offline=Some(dir);text(self.controls.version,&format!("Подписанный локальный пакет: {}",r.version.tag()));text(self.controls.status,"Выбран локальный манифест и подпись.");self.release=Some(r);self.refresh();},Err(e)=>alert(h,&format!("Выбери папку Offline с ZIP, манифестом и подписью. {e}"))}}
    unsafe fn root(&self)->Result<PathBuf,String>{installer_fs::target(&get_text(self.controls.path),&self.profile)}
    unsafe fn install(&mut self,h:HWND){if self.busy()||self.lookup.is_some(){return}let Some(release)=self.release.clone()else{return};let root=match self.root(){Ok(p)=>p,Err(e)=>{alert(h,&e);return}};
        let plan=match installer_fs::inspect(&root){Ok(p)=>p,Err(e)=>{alert(h,&e);return}};
        if plan.version().is_some_and(|v|v>release.version){alert(h,"Установленная версия новее стабильного релиза. Понижение не выполняется.");return}
        let existing=match &plan{Plan::Missing=>"Будет создана новая папка.",Plan::Empty=>"Будет использована пустая папка.",Plan::Existing{version:Some(_),..}=>"Это существующая установка. Замена только файлов приложения; предыдущие файлы будут сохранены для восстановления. Полностью закрой Hadal.",Plan::Existing{version:None,..}=>"Распознана структура старой установки Hadal без номера версии. Будут заменены только файлы приложения; полностью закрой Hadal."};
        let make_shortcut=checked(self.controls.shortcut);let make_desktop=checked(self.controls.desktop);let launch=checked(self.controls.launch);
        let yes=|v|if v{"да"}else{"нет"};
        let note=update_ui::migration_note(&self.profile,release.version);
        let message=format!("Проверить и установить стабильный релиз {} ({} МиБ) в папку\n{}\n\n{existing}\nМеню «Пуск» и поиск — {}. Рабочий стол — {}. Запуск приложения — {}.\nПрофили, сеансы и настройки сохранятся.{note}\nПродолжить?",release.version.tag(),update_ui::package_size(release.size),root.display(),yes(make_shortcut),yes(make_desktop),yes(launch));
        if !confirm(h,"Подтвердить установку Hadal",&message){return}
        let phase=Arc::new(AtomicU8::new(installer_fs::DOWNLOAD));let cancel=Arc::new(AtomicBool::new(false));let progress=Arc::new(AtomicU64::new(0));let p=phase.clone();let c=cancel.clone();let n=progress.clone();let size=release.size;let profile=self.profile.clone();let offline=self.offline.clone();let(tx,rx)=mpsc::channel();
        match std::thread::Builder::new().name("Hadal installer transaction".into()).spawn(move||{let _=tx.send(installer_fs::install(root,profile,plan,release,offline,make_shortcut,&n,&c,&p));}){Ok(_)=>{self.work=Some(Work{rx,phase,cancel,progress,size,make_shortcut,make_desktop,launch});SendMessageW(self.controls.progress,PBM_SETPOS,0,0);text(self.controls.status,"Скачиваю официальный пакет…");},Err(_)=>alert(h,"Не удалось начать установку.")};self.refresh();
    }
    unsafe fn recover(&mut self,h:HWND){if self.busy(){return}let root=match self.root(){Ok(root)=>root,Err(e)=>{alert(h,&e);return}};

        if !confirm(h,"Восстановить прежнюю версию",&format!("Восстановить предыдущие файлы Hadal из резервной копии в {}? Полностью закрой Hadal. Профили и неизвестные файлы не меняются.",root.display())){return}
        let profile=self.profile.clone();let(tx,rx)=mpsc::channel();match std::thread::Builder::new().name("Hadal installer recovery".into()).spawn(move||{let _=tx.send(if root.join(installer_data::JOURNAL).exists(){installer_fs::recover(&root,&profile)}else{installer_fs::target(&root.to_string_lossy(),&profile).and_then(|_|update_install::recover_stages(&root))});}){Ok(_)=>{self.recovery=Some(rx);text(self.controls.status,"Восстанавливаю предыдущую версию…");},Err(_)=>alert(h,"Не удалось начать восстановление.")}self.refresh();
    }
    unsafe fn uninstall(&mut self,h:HWND){
        if self.busy(){return}let root=match self.root(){Ok(r)=>r,Err(e)=>{alert(h,&e);return}};
        if !confirm(h,"Удалить установленный Hadal?", &format!("Удалить только проверенные файлы Hadal и его собственные ярлыки для папки:
{}

Профили, сессии и остальные файлы не будут удалены. Если Hadal работает, выбери «Выход» в трее. Установщик дождётся завершения не более 90 секунд. Для старого релиза без записи владения может потребоваться проверка официального архива GitHub. Продолжить?",root.display())){return}
        let profile=self.profile.clone();let(tx,rx)=mpsc::channel();
        match std::thread::Builder::new().name("hadal-uninstall".into()).spawn(move||{let _=tx.send(uninstall::uninstall(root,profile));}){Ok(_)=>{self.removal=Some(rx);text(self.controls.status,"Проверяю владение и жду полного выхода Hadal (в том числе из трея)…");},Err(_)=>alert(h,"Не удалось начать удаление.")}self.refresh();
    }
    unsafe fn purge(&mut self,h:HWND){
        if self.busy()||!self.expanded||!checked(self.controls.local_data){return}
        if !confirm(h,"Удалить ВСЕ локальные профили?", &format!("Это отдельная операция. Будут удалены локальные записи профилей, ключи, сеансы и их кэш в:
{}

Облачные чаты Telegram не удаляются. Выход из всех окон Hadal обязателен. Для повторного входа потребуются данные Telegram. Это необратимо.",self.profile.display())){return}
        if !confirm(h,"Необратимое удаление данных","Подтверди ещё раз: удалить все локальные профили этого пользователя Windows? Не делай этого, если нужно сохранить сеансы, черновики или локальный кэш."){return}
        let profile=self.profile.clone();let(tx,rx)=mpsc::channel();
        match std::thread::Builder::new().name("hadal-profile-purge".into()).spawn(move||{let _=tx.send(uninstall::purge_profiles(&profile));}){Ok(_)=>{self.removal=Some(rx);text(self.controls.status,"Жду полного выхода Hadal; затем проверю папки локальных профилей…");},Err(_)=>alert(h,"Не удалось начать удаление профилей.")}self.refresh();
    }
    unsafe fn tick(&mut self,h:HWND){
        if let Some(result)=self.lookup.as_ref().and_then(|rx|match rx.try_recv(){Ok(r)=>Some(r),Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Проверка прервана".into())),_=>None}){
            self.lookup.take();if self.removal.is_some(){self.refresh();return}match result{Ok(Some(r))=>{text(self.controls.version,&format!("Стабильный релиз: {} · {} МиБ",r.version.tag(),update_ui::package_size(r.size)));text(self.controls.status,"Выбери папку и нажми «Установить». Подлинность пакета проверяется независимой подписью и SHA-256 GitHub.");self.release=Some(r);},Ok(None)=>{text(self.controls.version,"Стабильный релиз не найден");text(self.controls.status,"В публичном репозитории kpaakeh/Hadal пока нет доступного стабильного релиза. Повтори проверку после публикации.");},Err(e)=>{text(self.controls.version,"GitHub: ошибка проверки");text(self.controls.status,&e);}}self.refresh();
        }
        if let Some(w)=&self.work{let phase=w.phase.load(Ordering::Acquire);let downloaded=w.progress.load(Ordering::Acquire).min(w.size);let percent=update_ui::percent(downloaded,w.size);SendMessageW(self.controls.progress,PBM_SETPOS,percent as usize,0);
            let status=match phase{installer_fs::DOWNLOAD=>format!("Загрузка… {} · {}%",update_ui::progress(downloaded,w.size),percent),installer_fs::VERIFY=>"Проверяю SHA-256, файлы ZIP и номера сборки…".into(),installer_fs::COMMIT=>"Устанавливаю проверенные файлы; сохраняю резервную копию. Не закрывай установщик.".into(),_=>"Отменяю…".into()};if get_text(self.controls.status)!=status{text(self.controls.status,&status)}
        }
        if let Some(result)=self.work.as_ref().and_then(|w|match w.rx.try_recv(){Ok(r)=>Some(r),Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Установка прервана.".into())),_=>None}){
            let w=self.work.take().unwrap();match result{Ok(done)=>{
                SendMessageW(self.controls.progress,PBM_SETPOS,100,0);let mut message=format!("Hadal {} установлен.\n{}",done.version.tag(),done.root.display());if !done.ownership_ready{message+="\nЛокальная запись владения не сохранена; при удалении потребуется официальная проверка этой версии.";}if let Some(e)=&done.integration_error{message+=&format!("\nInstalled Apps: {e}")}else{message+="\nЗарегистрирован в параметрах Windows → Установленные приложения."; }
                if w.make_shortcut{match shortcuts::ensure_start_menu(&done.root){Ok(p)=>message+=&format!("\nПуск / поиск Windows: {} (ярлык проверен)",p.display()),Err(e)=>message+=&format!("\nНе удалось создать ярлык в меню «Пуск»: {e}")}}
                else if let Err(e)=shortcuts::remove_start_menu(&done.root){message+=&format!("\nНе удалось снять интеграцию Пуск: {e}")}
                if w.make_desktop{match shortcuts::ensure_desktop(&done.root){Ok(p)=>message+=&format!("\nРабочий стол: {} (ярлык проверен)",p.display()),Err(e)=>message+=&format!("\nНе удалось создать ярлык на рабочем столе: {e}")}}
                else if let Err(e)=shortcuts::remove_desktop(&done.root){message+=&format!("\nНе удалось снять ярлык рабочего стола: {e}")}
                if w.launch{match installer_fs::launch_installed(&done){Ok(_)=>message+="\nЗапуск запрошен.",Err(e)=>message+=&format!("\nНе удалось запустить Hadal: {e}")}}
                text(self.controls.status,&message);MessageBoxW(h,wide(&message).as_ptr(),w!("Hadal установлен"),MB_OK|MB_ICONINFORMATION);
            },Err(e)=>{SendMessageW(self.controls.progress,PBM_SETPOS,0,0);text(self.controls.status,&e);if w.phase.load(Ordering::Acquire)!=installer_fs::CANCELLED{alert(h,&e);}}}
            if self.close_after{self.close_after=false;DestroyWindow(h);return}self.refresh();
        }else if self.work.is_some(){self.refresh();}
        if let Some(result)=self.removal.as_ref().and_then(|rx|match rx.try_recv(){Ok(r)=>Some(r),Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Операция удаления прервана.".into())),_=>None}){
            self.removal.take();match result{Ok(message)=>{text(self.controls.status,&message);MessageBoxW(h,wide(&message).as_ptr(),w!("Hadal"),MB_OK|MB_ICONINFORMATION);},Err(e)=>{text(self.controls.status,&e);alert(h,&e);}}self.refresh();
        }
        if let Some(result)=self.recovery.as_ref().and_then(|rx|match rx.try_recv(){Ok(r)=>Some(r),Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Восстановление прервано.".into())),_=>None}){self.recovery.take();match result{Ok(())=>text(self.controls.status,"Прежние файлы восстановлены. Можно начать новую установку."),Err(e)=>{text(self.controls.status,&e);alert(h,&e);}}self.refresh();}
    }
}
// Gate outside State prevents nested modal/synchronous callbacks aliasing State.
struct Dispatch{state:std::cell::UnsafeCell<State>,entered:std::cell::Cell<bool>,dpi:std::cell::Cell<Option<RECT>>,resize:std::cell::Cell<bool>,destroyed:std::cell::Cell<bool>}
impl Dispatch{fn new(state:State)->Self{Self{state:std::cell::UnsafeCell::new(state),entered:std::cell::Cell::new(false),dpi:std::cell::Cell::new(None),resize:std::cell::Cell::new(false),destroyed:std::cell::Cell::new(false)}}}
unsafe extern "system" fn wndproc(h:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
 if msg==WM_NCCREATE{let cs=&*(lp as *const CREATESTRUCTW);SetWindowLongPtrW(h,GWLP_USERDATA,cs.lpCreateParams as isize);return DefWindowProcW(h,msg,wp,lp)}
 let pointer=GetWindowLongPtrW(h,GWLP_USERDATA)as *const Dispatch;if pointer.is_null(){return DefWindowProcW(h,msg,wp,lp)}let d=&*pointer;
 if msg==WM_CTLCOLORSTATIC{let dc=wp as HDC;SetBkMode(dc,TRANSPARENT as i32);SetTextColor(dc,GetSysColor(COLOR_WINDOWTEXT));return GetSysColorBrush(COLOR_WINDOW)as isize}
 if d.entered.replace(true){return match msg{WM_DPICHANGED=>{d.dpi.set(Some(*(lp as *const RECT)));0},WM_SIZE=>{d.resize.set(true);0},WM_DESTROY=>{KillTimer(h,TIMER);d.destroyed.set(true);PostQuitMessage(0);0},WM_TIMER|WM_COMMAND|WM_CLOSE=>0,_=>DefWindowProcW(h,msg,wp,lp)}}
 let result={let s=&mut *d.state.get();match msg{
 WM_CREATE=>if s.init(h){0}else{-1},WM_DPICHANGED=>{fit_window(h,Some(&*(lp as *const RECT)),s.expanded);d.resize.set(true);0},WM_TIMER if wp==TIMER=>{s.tick(h);0},WM_SIZE=>{if wp!=SIZE_MINIMIZED as usize&&!s.controls.path.is_null(){s.layout(h);}0},
 WM_COMMAND=>{match wp&0xffff{BROWSE=>if !s.busy(){match choose(h){Ok(Some(path))=>text(s.controls.path,&path.to_string_lossy()),Ok(None)=>{},Err(e)=>alert(h,&e)}},INSTALL=>s.install(h),CHECK=>s.check(),CANCEL=>s.cancel(h,false),RECOVER=>s.recover(h),UNINSTALL=>s.uninstall(h),LOCAL_DATA=>s.toggle_data(h),PURGE=>s.purge(h),OFFLINE=>s.offline(h),NOTICES=>if !s.busy(){match choose(h){
     Ok(Some(dir))=>{use std::io::Write;let path=dir.join(concat!("Hadal-",env!("HADAL_BUILD"),"-notices.txt"));let result=(||->std::io::Result<()>{let mut f=std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;f.write_all(include_bytes!(concat!(env!("OUT_DIR"),"/hadal-notices.txt")))?;f.sync_all()})();match result{Ok(())=>alert(h,&format!("Уведомления сохранены: {}",path.display())),Err(e)=>alert(h,&format!("Не удалось сохранить уведомления (существующий файл не заменяется): {e}"))}},
     Ok(None)=>{},Err(e)=>alert(h,&e)
 }},_=>{}}0},
 WM_CLOSE=>{s.cancel(h,true);0},WM_DESTROY=>{KillTimer(h,TIMER);d.destroyed.set(true);PostQuitMessage(0);0},_=>DefWindowProcW(h,msg,wp,lp)}};
 if d.destroyed.get(){let s=&mut *d.state.get();if !s.font.is_null(){DeleteObject(s.font);s.font=null_mut();}if !s.title_font.is_null(){DeleteObject(s.title_font);s.title_font=null_mut();}}
 else{if let Some(r)=d.dpi.take(){fit_window(h,Some(&r),(*d.state.get()).expanded);d.resize.set(true);}if d.resize.replace(false){let s=&mut *d.state.get();if !s.controls.path.is_null(){s.layout(h);}}}d.entered.set(false);result
}
unsafe fn fit_window(h:HWND,suggested:Option<&RECT>,expanded:bool){
    let dpi=GetDpiForWindow(h).max(96);let style=WS_OVERLAPPED|WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX;
    let mut desired=RECT{left:0,top:0,right:CLIENT_W*dpi as i32/96,bottom:client_height(expanded)*dpi as i32/96};
    AdjustWindowRectExForDpi(&mut desired,style,0,0,dpi);
    let monitor=if let Some(r)=suggested{MonitorFromRect(r,MONITOR_DEFAULTTONEAREST)}else{MonitorFromWindow(h,MONITOR_DEFAULTTONEAREST)};let mut m:MONITORINFO=std::mem::zeroed();m.cbSize=std::mem::size_of::<MONITORINFO>()as u32;
    let w=desired.right-desired.left;let hei=desired.bottom-desired.top;
    if GetMonitorInfoW(monitor,&mut m)!=0{let r=m.rcWork;let wid=w.min(r.right-r.left);let ht=hei.min(r.bottom-r.top);
        let x=suggested.map(|s|s.left).unwrap_or(r.left+(r.right-r.left-wid)/2).clamp(r.left,r.right-wid);
        let y=suggested.map(|s|s.top).unwrap_or(r.top+(r.bottom-r.top-ht)/2).clamp(r.top,r.bottom-ht);
        SetWindowPos(h,null_mut(),x,y,wid,ht,SWP_NOZORDER|SWP_NOACTIVATE);
    }else{SetWindowPos(h,null_mut(),0,0,w,hei,SWP_NOMOVE|SWP_NOZORDER|SWP_NOACTIVATE);}
}
fn main(){unsafe{
    let co=CoInitializeEx(None,COINIT_APARTMENTTHREADED);if co.is_err(){alert(null_mut(),"Не удалось инициализировать Windows COM.");return}
    let local=match known(&FOLDERID_LocalAppData){Ok(p)=>p,Err(e)=>{alert(null_mut(),&e);CoUninitialize();return}};
    let mut args=std::env::args_os().skip(1);if let Some(arg)=args.next(){
      if arg=="--managed-uninstall"{
        let result=(||->Result<String,String>{let root=args.next().map(PathBuf::from).ok_or("Не указана папка удаления.")?;if args.next().is_some(){return Err("Непредусмотренные параметры удаления.".into())}install_integration::validate_launcher(&root)?;
          if !confirm(null_mut(),"Удалить Hadal?",&format!("Удалить проверенное приложение Hadal из {}? Профили и пользовательские файлы сохраняются. Полностью выйди из Hadal, в том числе из трея. Удаление не требует GitHub.",root.display())){return Ok("Удаление отменено.".into())}
          uninstall::uninstall_managed(root,local.join("Hadal"))
        })();match result{Ok(s)=>{MessageBoxW(null_mut(),wide(&s).as_ptr(),w!("Hadal"),MB_OK|MB_ICONINFORMATION);},Err(e)=>alert(null_mut(),&e)}CoUninitialize();return
      }else{alert(null_mut(),"Неизвестная команда установщика.");CoUninitialize();return}
    }
    let state=Box::new(Dispatch::new(State::new(local.join("Hadal"),local.join("Programs").join("Hadal"))));
    let mut common=INITCOMMONCONTROLSEX{dwSize:std::mem::size_of::<INITCOMMONCONTROLSEX>()as u32,dwICC:ICC_PROGRESS_CLASS|ICC_STANDARD_CLASSES};InitCommonControlsEx(&mut common);
    let inst=GetModuleHandleW(null());let class=w!("HadalInstallerNative");let icon=LoadIconW(inst,1usize as *const u16);let wc=WNDCLASSEXW{cbSize:std::mem::size_of::<WNDCLASSEXW>()as u32,style:CS_HREDRAW|CS_VREDRAW,lpfnWndProc:Some(wndproc),cbClsExtra:0,cbWndExtra:0,hInstance:inst,hIcon:icon,hCursor:LoadCursorW(null_mut(),IDC_ARROW),hbrBackground:GetSysColorBrush(COLOR_WINDOW),lpszMenuName:null(),lpszClassName:class,hIconSm:icon};
    if RegisterClassExW(&wc)==0{alert(null_mut(),"Не удалось создать класс окна установщика.");CoUninitialize();return}
    let style=WS_OVERLAPPED|WS_CAPTION|WS_SYSMENU|WS_MINIMIZEBOX;let mut rect=RECT{left:0,top:0,right:CLIENT_W,bottom:CLIENT_H};AdjustWindowRectEx(&mut rect,style,0,0);
    let h=CreateWindowExW(0,class,w!("Hadal Installer"),style,CW_USEDEFAULT,CW_USEDEFAULT,rect.right-rect.left,rect.bottom-rect.top,null_mut(),null_mut(),inst,(&*state as *const Dispatch).cast());
    if h.is_null(){alert(null_mut(),"Не удалось открыть окно установщика.");CoUninitialize();return}
    fit_window(h,None,false);SendMessageW(h,WM_SIZE,0,0);ShowWindow(h,SW_SHOW);UpdateWindow(h);
    let mut m:MSG=std::mem::zeroed();while GetMessageW(&mut m,null_mut(),0,0)>0{if IsDialogMessageW(h,&m)==0{TranslateMessage(&m);DispatchMessageW(&m);}}
    CoUninitialize();
}}
