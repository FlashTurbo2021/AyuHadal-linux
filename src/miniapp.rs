//! WebView2 Mini Apps. Dedicated STA and isolated temporary browser profile;
//! no host objects, external navigation, permissions or unsolicited pop-ups.
use super::*;
use std::{sync::{Arc,atomic::{AtomicBool,Ordering},mpsc},time::Duration};
use serde_json::{Value,json};
use windows::{core::{PCWSTR,PWSTR,Interface},Win32::{Foundation::{HWND as Wh,RECT as Wr},System::{Com::*,WinRT::EventRegistrationToken}}};
use webview2_com::{*,Microsoft::Web::WebView2::Win32::*};
pub const TIMER:usize=crate::timer_ids::MINI_APP;
const CHECK_TIMER:usize=crate::timer_ids::MINI_APP_WINDOW;
const REQUEST_CLOSE:u32=WM_APP+16;
const POPUP:u32=WM_APP+17;
const TG_LINK:u32=WM_APP+18;
enum Outcome{Data(String),Inline(crate::bot_social_data::MiniSwitch)}
enum Event{Closed(std::result::Result<Option<Outcome>,()>),Link(String),External(String)}
#[derive(Default)]
pub struct State(Vec<Session>);
struct Session{stop:Arc<AtomicBool>,active:Arc<AtomicBool>,events:mpsc::Receiver<Event>,profile:profiles::Profile,chat:i64,topic:i32,launch:i64,bot:i64,label:String}
impl Drop for Session{fn drop(&mut self){self.stop.store(true,Ordering::Relaxed);}}
use crate::fix_data::mini_origin as origin;
const BRIDGE:&str=r#"(()=>{if(window.top!==window)return;
 const recv=(type,data)=>{if(window.Telegram?.WebView?.receiveEvent)window.Telegram.WebView.receiveEvent(type,data);};
 const send=(type,data)=>window.chrome.webview.postMessage({type,data});
 const theme=__HADAL_THEME__;
 const cfg={main:{},secondary:{},back:{},settings:{}};let controls,header,lastArea='';
 const available=()=>({top:cfg.back.is_visible||cfg.settings.is_visible?40:0,bottom:cfg.main.is_visible&&cfg.secondary.is_visible&&['top','bottom'].includes(cfg.secondary.position)?102:cfg.main.is_visible||cfg.secondary.is_visible?54:0,left:0,right:0});
 const vp=()=>{recv('viewport_changed',{height:innerHeight,is_expanded:true,is_state_stable:true});recv('safe_area_changed',{top:0,bottom:0,left:0,right:0});const a=available(),s=JSON.stringify(a);if(lastArea!==s){lastArea=s;recv('content_safe_area_changed',a);}};
 const color=(x,fallback)=>typeof x==='string'&&/^#[a-f\d]{6}$/i.test(x)?x:fallback;
 const button=(event,label,data)=>{const b=document.createElement('button');b.type='button';b.textContent=String(data.text||label).slice(0,128);b.disabled=data.is_active===false;b.style.cssText='font:600 16px system-ui;border:0;border-radius:8px;min-width:0;padding:8px 12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;cursor:pointer';b.style.background=color(data.color,theme.button_color);b.style.color=color(data.text_color,theme.button_text_color);b.addEventListener('click',()=>recv(event,{}));return b;};
 const mount=()=>{if(!document.body)return;
 if(!controls){controls=document.createElement('div');controls.style.cssText='all:initial;position:fixed;bottom:0;left:0;right:0;z-index:2147483647;display:flex;padding:5px 8px;gap:6px;min-height:44px;background:'+theme.bottom_bar_bg_color;document.body.appendChild(controls);}
 if(!header){header=document.createElement('div');header.style.cssText='all:initial;position:fixed;top:0;left:0;right:0;z-index:2147483647;display:flex;justify-content:space-between;padding:4px;box-sizing:border-box;pointer-events:none';document.body.appendChild(header);}
 controls.replaceChildren();header.replaceChildren();
 const m=cfg.main,s=cfg.secondary,stack=['top','bottom'].includes(s.position);controls.style.flexDirection=stack?'column':'row';
 const main=m.is_visible?button('main_button_pressed','OK',m):null,secondary=s.is_visible?button('secondary_button_pressed','Назад',s):null;
 for(const b of ((s.position==='left'||s.position==='top')?[secondary,main]:[main,secondary]))if(b){b.style.flex='1';controls.appendChild(b);}
 if(cfg.back.is_visible){const b=button('back_button_pressed','‹ Назад',{});b.style.pointerEvents='auto';header.appendChild(b);}
 if(cfg.settings.is_visible){const b=button('settings_button_pressed','⋯',{});b.style.marginLeft='auto';b.style.pointerEvents='auto';header.appendChild(b);}
 controls.style.display=controls.children.length?'flex':'none';header.style.display=header.children.length?'flex':'none';vp();};
 window.TelegramWebviewProxy={postEvent(type,raw){let d={};try{d=(typeof raw==='string'?JSON.parse(raw):raw)||{}}catch{};
 switch(type){case 'web_app_request_theme':recv('theme_changed',{theme_params:theme});break;
 case 'web_app_request_viewport':case 'web_app_expand':vp();break;
 case 'web_app_request_safe_area':recv('safe_area_changed',{top:0,bottom:0,left:0,right:0});break;
 case 'web_app_request_content_safe_area':recv('content_safe_area_changed',available());break;
 case 'web_app_setup_main_button':cfg.main=d;mount();break;
 case 'web_app_setup_secondary_button':cfg.secondary=d;mount();break;
 case 'web_app_setup_back_button':cfg.back=d;mount();break;
 case 'web_app_setup_settings_button':cfg.settings=d;mount();break;
 case 'web_app_setup_closing_behavior':case 'web_app_open_popup':case 'web_app_close':case 'web_app_data_send':case 'web_app_switch_inline_query':case 'web_app_open_tg_link':case 'web_app_open_link':send(type,d);break;
 case 'web_app_request_fullscreen':recv('fullscreen_failed',{error:'UNSUPPORTED'});break;
 case 'web_app_exit_fullscreen':recv('fullscreen_changed',{is_fullscreen:false});break;
 case 'web_app_ready':recv('theme_changed',{theme_params:theme});mount();break;
 }}};window.addEventListener('resize',vp);window.addEventListener('DOMContentLoaded',mount,{once:true});
 document.addEventListener('visibilitychange',()=>recv('visibility_changed',{is_visible:!document.hidden}));
})();"#;
unsafe extern "system" fn wnd(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
    match msg{WM_CLOSE=>{PostMessageW(hwnd,REQUEST_CLOSE,0,0);0},WM_DESTROY=>{PostQuitMessage(0);0},_=>DefWindowProcW(hwnd,msg,wp,lp)}
}
/// Same actual application colours used by the TDLib launch and the Web API.
pub fn theme_parameters()->Value{
    let t=view::theme();json!({"@type":"themeParameters","background_color":t.base,"secondary_background_color":t.field,
        "header_background_color":t.base,"bottom_bar_background_color":t.field,"section_background_color":t.field,
        "section_separator_color":t.line,"text_color":t.ink,"accent_text_color":0x78b9ff,"section_header_text_color":0x78b9ff,
        "subtitle_text_color":t.secondary,"destructive_text_color":0xff9292,"hint_color":t.secondary,"link_color":0x78b9ff,
        "button_color":0x4584c7,"button_text_color":0xffffff})
}
fn js_theme()->Value{
    let p=theme_parameters();let mut result=json!({});
    for (js,td) in [("bg_color","background_color"),("secondary_bg_color","secondary_background_color"),("header_bg_color","header_background_color"),
        ("bottom_bar_bg_color","bottom_bar_background_color"),("section_bg_color","section_background_color"),("section_separator_color","section_separator_color"),
        ("text_color","text_color"),("accent_text_color","accent_text_color"),("section_header_text_color","section_header_text_color"),("subtitle_text_color","subtitle_text_color"),
        ("destructive_text_color","destructive_text_color"),("hint_color","hint_color"),("link_color","link_color"),("button_color","button_color"),("button_text_color","button_text_color")]{
        result[js]=json!(format!("#{:06x}",p[td].as_u64().unwrap_or_default()));
    }
    result
}
unsafe extern "system" fn popup_tick(hwnd:HWND,msg:i32,_:usize,_:isize,data:isize)->i32{
    use windows_sys::Win32::UI::Controls::TDN_TIMER;
    if msg==TDN_TIMER && (*(data as *const AtomicBool)).load(Ordering::Relaxed){PostMessageW(hwnd,WM_CLOSE,0,0);}
    0
}
unsafe fn native_popup(hwnd:HWND,title:&str,message:&str,buttons:&[(String,String)],stop:&AtomicBool)->Option<String>{
    use windows_sys::Win32::UI::Controls::*;
    if buttons.is_empty()||buttons.len()>3||stop.load(Ordering::Relaxed){return None}
    let texts=buttons.iter().map(|(_,label)|accounts::wide(label)).collect::<Vec<_>>();
    let items=texts.iter().enumerate().map(|(i,p)|TASKDIALOG_BUTTON{nButtonID:100+i as i32,pszButtonText:p.as_ptr()}).collect::<Vec<_>>();
    let title=accounts::wide(title);let body=accounts::wide(message);
    let mut config:TASKDIALOGCONFIG=zeroed();config.cbSize=std::mem::size_of::<TASKDIALOGCONFIG>() as u32;config.hwndParent=hwnd;
    config.dwFlags=TDF_ALLOW_DIALOG_CANCELLATION|TDF_POSITION_RELATIVE_TO_WINDOW|TDF_CALLBACK_TIMER;
    config.pszWindowTitle=w!("Hadal · Mini App");config.pszMainInstruction=title.as_ptr();config.pszContent=body.as_ptr();
    config.cButtons=items.len() as u32;config.pButtons=items.as_ptr();config.pfCallback=Some(popup_tick);config.lpCallbackData=stop as *const AtomicBool as isize;
    let mut selected=0;if TaskDialogIndirect(&config,&mut selected,null_mut(),null_mut())<0||stop.load(Ordering::Relaxed){return None}
    buttons.get(selected.checked_sub(100)? as usize).map(|(id,_)|id.clone())
}
fn popup_data(v:&Value)->Option<(String,String,Vec<(String,String)>)>{
    let title=v["title"].as_str().unwrap_or_default();let message=v["message"].as_str()?;
    if title.chars().count()>64||title.chars().any(|c|c.is_control())||message.is_empty()||message.chars().count()>256||message.chars().any(|c|c.is_control()&&!matches!(c,'\n'|'\r'|'\t')){return None}
    let mut buttons=Vec::new();for b in v["buttons"].as_array()?{
        let id=b["id"].as_str().unwrap_or_default();if id.chars().count()>64||buttons.iter().any(|(old,_)|old==id){return None}
        let txt=b["text"].as_str().unwrap_or_default();let label=match b["type"].as_str().unwrap_or("default"){
            "ok"=>"OK","close"=>"Закрыть","cancel"=>"Отмена","default"|"destructive"=>txt,_=>return None};
        if label.is_empty()||label.chars().count()>64||label.chars().any(|c|c.is_control()){return None}buttons.push((id.to_owned(),label.to_owned()));
    }
    if buttons.is_empty()||buttons.len()>3{return None}Some((title.to_owned(),message.to_owned(),buttons))
}
unsafe fn receive(web:&ICoreWebView2,kind:&str,data:&Value){
    let js=format!("window.Telegram?.WebView?.receiveEvent({},{});",json!(kind),data);
    let _=web.ExecuteScript(PCWSTR(accounts::wide(&js).as_ptr()),None);
}
unsafe fn text_param(read:impl FnOnce(*mut PWSTR)->windows::core::Result<()>)->String{
    let mut p=PWSTR::null();if read(&mut p).is_err(){return String::new()}CoTaskMemPWSTR::from(p).to_string()
}
unsafe fn run(url:String,host:String,dir:std::path::PathBuf,stop:Arc<AtomicBool>,allow_data:bool,allow_inline:bool,events:mpsc::SyncSender<Event>)->std::result::Result<Option<Outcome>,()>{
    let _=CoInitializeEx(None,COINIT_APARTMENTTHREADED).ok().map_err(|_|())?;
    struct Com;impl Drop for Com{fn drop(&mut self){unsafe{CoUninitialize();}}}let _com=Com;
    let instance=GetModuleHandleW(null());let cls=w!("HadalMiniAppWindow");
    let wc=WNDCLASSW{lpfnWndProc:Some(wnd),hInstance:instance,lpszClassName:cls,hCursor:LoadCursorW(null_mut(),IDC_ARROW),hbrBackground:GetStockObject(BLACK_BRUSH)as HBRUSH,..zeroed()};RegisterClassW(&wc);
    let title=accounts::wide(&format!("Hadal · Mini App · {host}"));let hwnd=CreateWindowExW(0,cls,title.as_ptr(),WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,CW_USEDEFAULT,CW_USEDEFAULT,540,760,null_mut(),null_mut(),instance,null());if hwnd.is_null(){return Err(())}
    struct Frame(HWND);impl Drop for Frame{fn drop(&mut self){unsafe{if IsWindow(self.0)!=0{DestroyWindow(self.0);}}}}let _frame=Frame(hwnd);
    let parent=Wh(hwnd);let user=accounts::wide(dir.to_str().ok_or(())?);
    // Load the small SDK loader only on Mini App launch, from the actual
    // executable directory. The regular messenger doesn't depend on it.
    let loader_path=std::env::current_exe().map_err(|_|())?.with_file_name("WebView2Loader.dll");
    use std::os::windows::fs::{MetadataExt,OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ};
    let locks=crate::tgs_worker::lock_dirs(loader_path.parent().ok_or(())?).ok_or(())?;
    let mut file=std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&loader_path).map_err(|_|())?;
    let meta=file.metadata().map_err(|_|())?;
    if !meta.is_file()||meta.len()!=165968||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return Err(())}
    let digest=crate::tgs_worker::hash(&mut file).ok_or(())?.iter().map(|b|format!("{b:02x}")).collect::<String>();
    if digest!=include_str!("../native/WebView2Loader.sha256").trim(){return Err(())}
    let module=windows_sys::Win32::System::LibraryLoader::LoadLibraryExW(accounts::wide(loader_path.to_str().ok_or(())?).as_ptr(),null_mut(),windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR|windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32);
    if module.is_null(){return Err(())}
    drop(file);drop(locks);
    struct Loader(HMODULE);impl Drop for Loader{fn drop(&mut self){unsafe{FreeLibrary(self.0);}}}let _loader=Loader(module);
    type Create=unsafe extern "system" fn(PCWSTR,PCWSTR,*mut std::ffi::c_void,*mut std::ffi::c_void)->windows::core::HRESULT;
    let symbol=windows_sys::Win32::System::LibraryLoader::GetProcAddress(module,b"CreateCoreWebView2EnvironmentWithOptions\0".as_ptr()).ok_or(())?;
    let create:Create=std::mem::transmute(symbol);
    let (tx,rx)=mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(Box::new(move|h|create(PCWSTR::null(),PCWSTR(user.as_ptr()),null_mut(),h.as_raw()).ok().map_err(webview2_com::Error::from)),Box::new(move|e,env|{e?;let _=tx.send(env);Ok(())})).map_err(|_|())?;
    let env=rx.recv().map_err(|_|())?.ok_or(())?;
    if stop.load(Ordering::Relaxed){return Ok(None)}
    let (tx,rx)=mpsc::channel();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(Box::new(move|h|env.CreateCoreWebView2Controller(parent,&h).map_err(webview2_com::Error::from)),Box::new(move|e,controller|{e?;let _=tx.send(controller);Ok(())})).map_err(|_|())?;
    let controller=rx.recv().map_err(|_|())?.ok_or(())?;
    struct Ctrl(ICoreWebView2Controller);impl Drop for Ctrl{fn drop(&mut self){unsafe{let _=self.0.Close();}}}let _ctrl=Ctrl(controller.clone());
    let web=controller.CoreWebView2().map_err(|_|())?;
    let settings=web.Settings().map_err(|_|())?;settings.SetAreDevToolsEnabled(false).map_err(|_|())?;settings.SetAreHostObjectsAllowed(false).map_err(|_|())?;settings.SetAreDefaultContextMenusEnabled(false).map_err(|_|())?;settings.SetIsWebMessageEnabled(true).map_err(|_|())?;
    let mut tok=EventRegistrationToken::default();let permitted=host.clone();
    web.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move|_,args|{if let Some(a)=args{let uri=text_param(|p|a.Uri(p));if origin(&uri).as_deref()!=Some(&permitted){a.SetCancel(true)?;}}Ok(())})),&mut tok).map_err(|_|())?;
    // Registration is mandatory: a custom scheme must not bypass the
    // bridge's explicit native confirmation by requesting an OS handler.
    let w18=web.cast::<ICoreWebView2_18>().map_err(|_|())?;
    w18.add_LaunchingExternalUriScheme(&LaunchingExternalUriSchemeEventHandler::create(Box::new(|_,args|{if let Some(a)=args{a.SetCancel(true)?;}Ok(())})),&mut tok).map_err(|_|())?;
    let frame_origin=host.clone();
    web.add_FrameNavigationStarting(&FrameNavigationStartingEventHandler::create(Box::new(move|_,args|{if let Some(a)=args{
        let uri=text_param(|p|a.Uri(p));if origin(&uri).as_deref()!=Some(&frame_origin){a.SetCancel(true)?;}
    }Ok(())})),&mut tok).map_err(|_|())?;
    web.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|_,args|{if let Some(a)=args{a.SetHandled(true)?;}Ok(())})),&mut tok).map_err(|_|())?;
    web.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(|_,args|{if let Some(a)=args{a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;}Ok(())})),&mut tok).map_err(|_|())?;
    let w4=web.cast::<ICoreWebView2_4>().map_err(|_|())?;
    w4.add_DownloadStarting(&DownloadStartingEventHandler::create(Box::new(|_,args|{if let Some(a)=args{a.SetCancel(true)?;}Ok(())})),&mut tok).map_err(|_|())?;
    let output=std::rc::Rc::new(RefCell::new(None));let result=output.clone();let source=host.clone();
    let closing=std::rc::Rc::new(Cell::new(false));let closing_cb=closing.clone();
    let popup=std::rc::Rc::new(RefCell::new(None));let popup_cb=popup.clone();let popup_busy=std::rc::Rc::new(Cell::new(false));let busy_cb=popup_busy.clone();
    let stop_cb=stop.clone();let link_pending=std::rc::Rc::new(RefCell::new(None));let link_cb=link_pending.clone();let link_busy=std::rc::Rc::new(Cell::new(false));let link_busy_cb=link_busy.clone();
    web.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(move|_,args|{if let Some(a)=args{
        if stop_cb.load(Ordering::Relaxed){return Ok(())}
        let src=text_param(|p|a.Source(p));if origin(&src).as_deref()!=Some(&source){return Ok(())}
        let raw=text_param(|p|a.WebMessageAsJson(p));if raw.len()>8192{return Ok(())}
        if let Ok(v)=serde_json::from_str::<Value>(&raw){match v["type"].as_str(){
            Some("web_app_close")=>{PostMessageW(hwnd,REQUEST_CLOSE,1,0);},
            Some("web_app_data_send") if allow_data=>{if let Some(s)=v["data"]["data"].as_str().filter(|v|!v.is_empty()&&v.len()<=4096){
                let mut out=result.borrow_mut();if out.is_none(){*out=Some(Outcome::Data(s.to_owned()));PostMessageW(hwnd,REQUEST_CLOSE,1,0);}
            }},
            Some("web_app_switch_inline_query") if allow_inline=>{if let Some(request)=crate::bot_social_data::mini_switch(&v["data"]){let mut out=result.borrow_mut();if out.is_none(){*out=Some(Outcome::Inline(request));PostMessageW(hwnd,REQUEST_CLOSE,1,0);}}},
            Some("web_app_open_tg_link") if !link_busy_cb.get()=>{if let Some(link)=crate::bot_social_data::mini_tg_url(&v["data"]){link_busy_cb.set(true);*link_cb.borrow_mut()=Some((link,false));PostMessageW(hwnd,TG_LINK,0,0);}},
            Some("web_app_open_link") if !link_busy_cb.get()=>{if let Some((link,_))=v["data"]["url"].as_str().and_then(crate::fix_data::mini_external_url){link_busy_cb.set(true);*link_cb.borrow_mut()=Some((link,true));PostMessageW(hwnd,TG_LINK,0,0);}},
            Some("web_app_setup_closing_behavior")=>closing_cb.set(v["data"]["need_confirmation"]==true),
            Some("web_app_open_popup") if !busy_cb.replace(true)=>{*popup_cb.borrow_mut()=popup_data(&v["data"]);PostMessageW(hwnd,POPUP,0,0);},
            _=>{}
        }}
    }Ok(())})),&mut tok).map_err(|_|())?;
    let w=web.clone();let script=BRIDGE.replace("__HADAL_THEME__",&js_theme().to_string());
    AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(Box::new(move|h|w.AddScriptToExecuteOnDocumentCreated(PCWSTR(accounts::wide(&script).as_ptr()),&h).map_err(webview2_com::Error::from)),Box::new(|e,_|e)).map_err(|_|())?;
    if stop.load(Ordering::Relaxed){return Ok(None)}
    let resize=||{let mut rect:RECT=zeroed();GetClientRect(hwnd,&mut rect);let _=controller.SetBounds(Wr{left:0,top:0,right:rect.right,bottom:rect.bottom});};
    resize();controller.SetIsVisible(true).map_err(|_|())?;web.Navigate(PCWSTR(accounts::wide(&url).as_ptr())).map_err(|_|())?;
    if SetTimer(hwnd,CHECK_TIMER,250,None)==0{return Err(())}ShowWindow(hwnd,SW_SHOWNORMAL);
    let mut msg:MSG=zeroed();while GetMessageW(&mut msg,null_mut(),0,0)>0{
        if stop.load(Ordering::Relaxed){break}
        if msg.hwnd==hwnd{match msg.message{
            WM_TIMER if msg.wParam==CHECK_TIMER=>{resize();continue},
            REQUEST_CLOSE=>{
                if msg.wParam==0&&closing.get(){
                    let buttons=[("close".into(),"Закрыть всё равно".into()),("cancel".into(),"Отмена".into())];
                    if native_popup(hwnd,"Закрыть Mini App?","Изменения могут не сохраниться.",&buttons,&stop).as_deref()!=Some("close"){continue}
                }
                break
            },
            TG_LINK=>{let pending=link_pending.borrow_mut().take();if let Some((url,external))=pending{let buttons=[("open".into(),if external{"Открыть в браузере".into()}else{"Открыть в Hadal".into()}),("cancel".into(),"Отмена".into())];if native_popup(hwnd,if external{"Открыть внешнюю ссылку?"}else{"Открыть ссылку Telegram?"},&url,&buttons,&stop).as_deref()==Some("open")&&!stop.load(Ordering::Relaxed){let _=events.try_send(if external{Event::External(url)}else{Event::Link(url)});}}link_busy.set(false);continue},
            POPUP=>{let pending=popup.borrow_mut().take();let selected=pending.and_then(|(title,body,buttons)|native_popup(hwnd,&title,&body,&buttons,&stop));
                if !stop.load(Ordering::Relaxed){receive(&web,"popup_closed",&selected.map(|id|json!({"button_id":id})).unwrap_or_else(||json!({})));}popup_busy.set(false);continue},
            _=>{}
        }}
        TranslateMessage(&msg);DispatchMessageW(&msg);
    }
    let out=output.borrow_mut().take();Ok(if stop.load(Ordering::Relaxed){None}else{out})
}
impl App{
    pub fn miniapp_stop(&self){
        let launches=if let Ok(mut state)=self.miniapp.try_borrow_mut(){state.0.iter_mut().filter_map(|s|{s.stop.store(true,Ordering::Relaxed);let launch=std::mem::take(&mut s.launch);(launch!=0).then_some(launch)}).collect::<Vec<_>>()}else{Vec::new()};
        for launch in launches{self.send(json!({"@type":"closeWebApp","web_app_launch_id":launch.to_string()}));}
    }
    pub fn miniapp_message_sent(&self,launch:i64){
        if launch==0{return}let found=if let Some(s)=self.miniapp.borrow_mut().0.iter_mut().find(|s|s.launch==launch){s.stop.store(true,Ordering::Relaxed);s.launch=0;true}else{false};
        if found{self.send(json!({"@type":"closeWebApp","web_app_launch_id":launch.to_string()}));}
    }
    pub unsafe fn miniapp_open(&self,url:&str,chat:i64,launch:i64,bot:i64,label:&str,allow_inline:bool)->bool{
        let Some(host)=origin(url)else{return false};let Some(profile)=self.profile()else{return false};
        if self.miniapp.borrow().0.len()>=8{self.alert("Открыто восемь Mini Apps. Закрой одно приложение перед запуском следующего.");return false}
        let stop=Arc::new(AtomicBool::new(false));let thread_stop=stop.clone();let active=Arc::new(AtomicBool::new(true));let thread_active=active.clone();let (tx,rx)=mpsc::sync_channel(8);let url=url.to_owned();let allow_data=launch==0&&bot>0&&!label.is_empty();
        let dir=std::env::temp_dir().join(format!("Hadal-WebView-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()));
        if std::thread::Builder::new().name("hadal-miniapp".into()).spawn(move||{let result=unsafe{run(url,host,dir.clone(),thread_stop,allow_data,allow_inline,tx.clone())};thread_active.store(false,Ordering::Release);let _=tx.send(Event::Closed(result));for _ in 0..8{if std::fs::remove_dir_all(&dir).is_ok()||!dir.exists(){break}std::thread::sleep(Duration::from_millis(250));}}).is_err(){return false}
        if SetTimer(self.hwnd,TIMER,500,None)==0{stop.store(true,Ordering::Relaxed);return false}
        self.miniapp.borrow_mut().0.push(Session{stop,active,events:rx,profile,chat,topic:self.current_topic(),launch,bot,label:label.to_owned()});true
    }
    pub unsafe fn miniapp_tick(&self){
        let mut state=self.miniapp.borrow_mut();if state.0.is_empty(){KillTimer(self.hwnd,TIMER);return}
        let profile=self.profile();for s in &state.0{if self.locked.get()||profile.as_ref()!=Some(&s.profile){s.stop.store(true,Ordering::Relaxed);}}
        if self.busy.get()&&!self.locked.get(){return}
        let Some((i,event))=state.0.iter().enumerate().find_map(|(i,s)|match s.events.try_recv(){Ok(v)=>Some((i,v)),Err(mpsc::TryRecvError::Disconnected)=>Some((i,Event::Closed(Err(())))),Err(mpsc::TryRecvError::Empty)=>None})else{return};
        let s=&state.0[i];let valid=self.profile().as_ref()==Some(&s.profile)&&!self.locked.get()&&!s.stop.load(Ordering::Relaxed);
        let link_valid=valid&&s.active.load(Ordering::Acquire);
        let original=valid&&self.model.borrow().current_id().unwrap_or_default()==s.chat&&self.current_topic()==s.topic;
        let result=match event{
            Event::Link(url)=>{drop(state);if link_valid{ShowWindow(self.hwnd,SW_RESTORE);SetForegroundWindow(self.hwnd);self.telegram_deep_link(&url);}return},
            Event::External(url)=>{drop(state);if link_valid{if let Some((url,_))=crate::fix_data::mini_external_url(&url){let result=windows_sys::Win32::UI::Shell::ShellExecuteW(self.hwnd,w!("open"),accounts::wide(&url).as_ptr(),null(),null(),SW_SHOWNORMAL);if result as isize<=32{self.alert("Не удалось открыть браузер.");}}}return},
            Event::Closed(result)=>result,
        };
        let s=state.0.remove(i);let empty=state.0.is_empty();drop(state);if empty{KillTimer(self.hwnd,TIMER);}
        if self.profile().as_ref()!=Some(&s.profile){return}
        if s.launch!=0{self.send(json!({"@type":"closeWebApp","web_app_launch_id":s.launch.to_string()}));}
        if self.locked.get(){return}
        match result{
            Err(())=>self.alert("Не удалось запустить встроенное Mini App. Проверьте наличие Microsoft Edge WebView2 Runtime. Внешний браузер не открывался."),
            Ok(Some(Outcome::Data(data))) if original&&self.approve("Отправить данные боту?","Mini App запросило передачу результата в Telegram.","Отправить")=>{
                if self.profile().as_ref()==Some(&s.profile)&&self.model.borrow().current_id().unwrap_or_default()==s.chat&&self.current_topic()==s.topic&&!self.locked.get(){
                    if !self.send(json!({"@type":"sendWebAppData","bot_user_id":s.bot,"button_text":s.label,"data":data,"@extra":{"op":"miniapp_data","chat":s.chat,"topic":s.topic}})){self.alert("Данные Mini App не отправлены: Telegram недоступен.");}
                }
            },
            Ok(Some(Outcome::Inline(request))) if valid=>{
                ShowWindow(self.hwnd,SW_RESTORE);SetForegroundWindow(self.hwnd);
                if !original{
                    let idx=self.model.borrow().ids.get(&s.chat).copied();
                    if let Some(idx)=idx{if self.approve("Вернуться к чату Mini App?","Чтобы вставить inline-запрос, вернись в исходный чат приложения.","Вернуться"){self.select(idx);if s.topic>0&&self.current_topic()!=s.topic{self.switch_topic(s.topic);}}else{return}}else{return}
                }
                if self.profile().as_ref()==Some(&s.profile)&&self.model.borrow().current_id().unwrap_or_default()==s.chat&&self.current_topic()==s.topic&&!self.locked.get(){self.miniapp_inline_return(s.bot,request);}
            },_=>{}
        }
    }
}
