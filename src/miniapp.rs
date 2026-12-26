//! WebView2 Mini Apps. Dedicated STA and isolated temporary browser profile;
//! no host objects, external navigation, permissions or unsolicited pop-ups.
use super::*;
use std::{sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering},mpsc},time::Duration};
use serde_json::{Value,json};
use windows::{core::{PCWSTR,PWSTR,Interface},Win32::{Foundation::{HWND as Wh,RECT as Wr},System::{Com::*,WinRT::EventRegistrationToken}}};
use webview2_com::{*,Microsoft::Web::WebView2::Win32::*};
#[path="miniapp_download.rs"] mod download;
#[path="miniapp_launch.rs"] mod launch;
use launch::Failure as LaunchFailure;
pub const TIMER:usize=crate::timer_ids::MINI_APP;
const CHECK_TIMER:usize=crate::timer_ids::MINI_APP_WINDOW;
const REQUEST_CLOSE:u32=WM_APP+16;
const POPUP:u32=WM_APP+17;
const TG_LINK:u32=WM_APP+18;
const FULLSCREEN:u32=WM_APP+19;
const EXIT_FULLSCREEN:i32=454;
const CANCEL_DOWNLOAD:i32=455;
static NEXT_SESSION:AtomicU64=AtomicU64::new(1);static NEXT_PERMISSION:AtomicU64=AtomicU64::new(1);
#[derive(Clone,Copy,PartialEq,Eq)]enum PermissionStep{Check,Prompt,Allow}
struct Permission{request:u64,epoch:u64,step:PermissionStep,until:std::time::Instant}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum WriteResponse{Allowed,Ask,Denied,Ignore}
fn write_response(step:PermissionStep,v:&Value)->WriteResponse{
 if !matches!((step,v["@extra"]["step"].as_str()),(PermissionStep::Check,Some("check"))|(PermissionStep::Allow,Some("allow"))){return WriteResponse::Ignore}
 if v["@type"]=="ok"{return WriteResponse::Allowed}
 if step==PermissionStep::Check&&v["@type"]=="error"&&live::number(&v["code"])==404{WriteResponse::Ask}else{WriteResponse::Denied}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]enum PhoneStep{Bot,Chat,Prompt,Recheck,Unblock,Me,Send,Await}
impl PhoneStep{fn tag(self)->&'static str{match self{Self::Bot=>"bot",Self::Chat=>"chat",Self::Prompt=>"prompt",Self::Recheck=>"recheck",Self::Unblock=>"unblock",Self::Me=>"me",Self::Send=>"send",Self::Await=>"await"}}}
struct PhoneRequest{request:u64,epoch:u64,until:std::time::Instant,step:PhoneStep,name:String,chat:i64,me:i64,blocked:bool,temp:i64,early:Vec<(i64,bool)>}
#[derive(Clone,Copy,PartialEq,Eq)]enum DownloadStep{Check,Prompt}
struct DownloadRequest{request:u64,epoch:u64,until:std::time::Instant,step:DownloadStep,spec:download::Spec}
type PendingUi=(u64,std::time::Instant,u64);
struct Custom{req_id:String,method:String,params:String}
impl Drop for Custom{fn drop(&mut self){config::wipe(&mut self.params);}}
impl Custom{fn parse(v:&Value)->Option<Self>{
    let id=v["req_id"].as_str()?;let method=v["method"].as_str()?;let params=&v["params"];
    if id.is_empty()||id.len()>128||id.chars().any(|c|c.is_control())||method.is_empty()||method.len()>128||!method.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'.'|b'-'))||!params.is_object(){return None}
    let params=params.to_string();if params.len()>8192{return None}Some(Self{req_id:id.into(),method:method.into(),params})
}}
struct CustomWait{epoch:u64,req_id:String,until:std::time::Instant}
struct PrivateJson(Value);
impl Drop for PrivateJson{fn drop(&mut self){config::clear_value(&mut self.0);}}
fn custom_result(v:&Value,req:&str)->PrivateJson{
    let response=if v["@type"]=="customRequestResult"{
        v["result"].as_str().filter(|s|s.len()<=256*1024).and_then(|s|serde_json::from_str::<Value>(s).ok()).map(|result|json!({"req_id":req,"result":result})).unwrap_or_else(||json!({"req_id":req,"error":"INVALID_RESULT"}))
    }else if v["@type"]=="error"{json!({"req_id":req,"error":notice_data::safe_text(v["message"].as_str().unwrap_or("SERVER_ERROR"),256)})}
    else{json!({"req_id":req,"error":"SERVER_ERROR"})};PrivateJson(response)
}
enum Delivery{
    WriteResult(u64,bool),AskWrite(u64,String),PhoneResult(u64,bool),AskPhone(u64,String,bool),
    DownloadResult(u64),AskDownload(u64,download::Spec,String),BeginDownload(u64,download::Spec,std::path::PathBuf),CustomResult(u64,PrivateJson),Theme(Value)
}
struct PrivateData { value:String, document:u64 }
impl Drop for PrivateData { fn drop(&mut self) { config::wipe(&mut self.value); } }
enum Outcome{Data(PrivateData),Inline(crate::bot_social_data::MiniSwitch)}
enum Event{Closed(std::result::Result<Option<Outcome>,LaunchFailure>),Link(String),External(String),
    WriteAccess(u64,u64),WriteDecision(u64,bool),PhoneAccess(u64,u64),PhoneDecision(u64,bool),
    DownloadAccess(u64,u64,download::Spec),DownloadDecision(u64,Option<std::path::PathBuf>),CustomAccess(u64,u64,Custom)
}
#[derive(Default)]
pub struct State(Vec<Session>);
struct Session{sid:u64,account_epoch:u64,host:String,epoch:Arc<AtomicU64>,permission:Option<Permission>,phone:Option<PhoneRequest>,phone_unknown:bool,phone_shared_epoch:Option<u64>,download:Option<DownloadRequest>,custom:std::collections::BTreeMap<u64,CustomWait>,custom_rate:std::collections::VecDeque<std::time::Instant>,delivery:mpsc::SyncSender<Delivery>,theme:Value,stop:Arc<AtomicBool>,active:Arc<AtomicBool>,events:mpsc::Receiver<Event>,profile:profiles::Profile,chat:i64,topic:i32,launch:i64,bot:i64,label:String}
impl Drop for Session{fn drop(&mut self){self.stop.store(true,Ordering::Relaxed);}}
use crate::fix_data::mini_origin as origin;
const BRIDGE:&str=r#"(()=>{if(window.top!==window)return;
 const recv=(type,data)=>{if(window.Telegram?.WebView?.receiveEvent)window.Telegram.WebView.receiveEvent(type,data);};
 const send=(type,data)=>window.chrome.webview.postMessage({type,data});
 let theme=__HADAL_THEME__;let chromeColors={};
 const cfg={main:{},secondary:{},back:{},settings:{}};let controls,header,lastArea='';
 const available=()=>({top:cfg.back.is_visible||cfg.settings.is_visible?40:0,bottom:cfg.main.is_visible&&cfg.secondary.is_visible&&['top','bottom'].includes(cfg.secondary.position)?102:cfg.main.is_visible||cfg.secondary.is_visible?54:0,left:0,right:0});
 const vp=()=>{recv('viewport_changed',{height:innerHeight,is_expanded:true,is_state_stable:true});recv('safe_area_changed',{top:0,bottom:0,left:0,right:0});const a=available(),s=JSON.stringify(a);if(lastArea!==s){lastArea=s;recv('content_safe_area_changed',a);}};
 const color=(x,fallback)=>typeof x==='string'&&/^#[a-f\d]{6}$/i.test(x)?x:fallback;
 const button=(event,label,data)=>{const b=document.createElement('button');b.type='button';b.textContent=String(data.text||label).slice(0,128);b.disabled=data.is_active===false;b.style.cssText='font:600 16px system-ui;border:0;border-radius:8px;min-width:0;padding:8px 12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;cursor:pointer';b.style.background=color(data.color,theme.button_color);b.style.color=color(data.text_color,theme.button_text_color);b.addEventListener('click',()=>recv(event,{}));return b;};
 const mount=()=>{if(!document.body)return;
 if(!controls){controls=document.createElement('div');controls.style.cssText='all:initial;position:fixed;bottom:0;left:0;right:0;z-index:2147483647;display:flex;padding:5px 8px;gap:6px;min-height:44px;background:'+theme.bottom_bar_bg_color;document.body.appendChild(controls);}
 if(!header){header=document.createElement('div');header.style.cssText='all:initial;position:fixed;top:0;left:0;right:0;z-index:2147483647;display:flex;justify-content:space-between;padding:4px;box-sizing:border-box;pointer-events:none';document.body.appendChild(header);}
 controls.replaceChildren();header.replaceChildren();controls.style.background=chromeColors.bottom||theme.bottom_bar_bg_color;header.style.background=chromeColors.header||'transparent';
 const m=cfg.main,s=cfg.secondary,stack=['top','bottom'].includes(s.position);controls.style.flexDirection=stack?'column':'row';
 const main=m.is_visible?button('main_button_pressed','OK',m):null,secondary=s.is_visible?button('secondary_button_pressed','Назад',s):null;
 for(const b of ((s.position==='left'||s.position==='top')?[secondary,main]:[main,secondary]))if(b){b.style.flex='1';controls.appendChild(b);}
 if(cfg.back.is_visible){const b=button('back_button_pressed','‹ Назад',{});b.style.pointerEvents='auto';header.appendChild(b);}
 if(cfg.settings.is_visible){const b=button('settings_button_pressed','⋯',{});b.style.marginLeft='auto';b.style.pointerEvents='auto';header.appendChild(b);}
 controls.style.display=controls.children.length?'flex':'none';header.style.display=header.children.length?'flex':'none';vp();};
 window.__hadalApplyTheme=(t)=>{theme=t;mount();recv('theme_changed',{theme_params:theme});};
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
 case 'web_app_set_header_color':chromeColors.header=color(d.color,theme[d.color_key]||theme.header_bg_color);mount();break;
 case 'web_app_set_bottom_bar_color':chromeColors.bottom=color(d.color,theme[d.color_key]||theme.bottom_bar_bg_color);mount();break;
 case 'web_app_set_background_color':{const c=color(d.color,theme[d.color_key]||theme.bg_color);if(document.documentElement)document.documentElement.style.backgroundColor=c;break;}
 case 'web_app_request_fullscreen':case 'web_app_exit_fullscreen':case 'web_app_request_write_access':case 'web_app_request_phone':case 'web_app_request_file_download':case 'web_app_invoke_custom_method':send(type,d);break;
 case 'web_app_read_text_from_clipboard':recv('clipboard_text_received',{req_id:d.req_id});break;
 case 'web_app_check_location':recv('location_checked',{available:false});break;
 case 'web_app_request_location':recv('location_requested',{available:false});break;
 case 'web_app_biometry_get_info':case 'web_app_biometry_request_access':recv('biometry_info_received',{available:false,access_requested:false,access_granted:false,token_saved:false,device_id:''});break;
 case 'web_app_biometry_update_token':recv('biometry_token_updated',{status:'failed'});break;
 case 'web_app_biometry_request_auth':recv('biometry_auth_requested',{status:'failed'});break;
 case 'web_app_open_scan_qr_popup':recv('scan_qr_popup_closed',{});break;
 case 'web_app_device_storage_save_key':case 'web_app_device_storage_get_key':case 'web_app_device_storage_clear':recv('device_storage_failed',{req_id:d.req_id,error:'UNSUPPORTED'});break;
 case 'web_app_secure_storage_save_key':case 'web_app_secure_storage_get_key':case 'web_app_secure_storage_restore_key':case 'web_app_secure_storage_clear':recv('secure_storage_failed',{req_id:d.req_id,error:'UNSUPPORTED'});break;
 case 'web_app_check_home_screen':recv('home_screen_checked',{status:'unsupported'});break;
 case 'web_app_add_to_home_screen':recv('home_screen_failed',{error:'UNSUPPORTED'});break;
 case 'web_app_request_emoji_status_access':recv('emoji_status_access_requested',{status:'cancelled'});break;
 case 'web_app_set_emoji_status':recv('emoji_status_failed',{error:'UNSUPPORTED'});break;
 case 'web_app_ready':recv('theme_changed',{theme_params:theme});mount();break;
 }}};window.addEventListener('resize',vp);window.addEventListener('DOMContentLoaded',mount,{once:true});
 document.addEventListener('visibilitychange',()=>recv('visibility_changed',{is_visible:!document.hidden}));
})();"#;
unsafe extern "system" fn wnd(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
    match msg{WM_CLOSE=>{PostMessageW(hwnd,REQUEST_CLOSE,0,0);0},WM_DESTROY=>{PostQuitMessage(0);0},_=>DefWindowProcW(hwnd,msg,wp,lp)}
}
/// Same actual application colours used by the TDLib launch and the Web API.
pub fn theme_parameters()->Value{
    let t=view::theme();let mut result=json!({"@type":"themeParameters","background_color":t.base,"secondary_background_color":t.field,
        "header_background_color":t.base,"bottom_bar_background_color":t.field,"section_background_color":t.field,
        "section_separator_color":t.line,"text_color":t.ink,"accent_text_color":0x78b9ff,"section_header_text_color":0x78b9ff,
        "subtitle_text_color":t.secondary,"destructive_text_color":0xff9292,"hint_color":t.secondary,"link_color":0x78b9ff,
        "button_color":0x4584c7,"button_text_color":0xffffff});
    if let Some(fields)=result.as_object_mut(){for (key,v) in fields{if key!="@type"{if let Some(c)=v.as_u64(){*v=json!(crate::visual_system::resolve(c as u32));}}}}result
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
unsafe fn receive_private(web:&ICoreWebView2,kind:&str,data:&Value){
    let mut js=format!("window.Telegram?.WebView?.receiveEvent({},{});",json!(kind),data);
    let mut wide=accounts::wide(&js);let _=web.ExecuteScript(PCWSTR(wide.as_ptr()),None);for u in &mut wide{std::ptr::write_volatile(u,0);}config::wipe(&mut js);
}
unsafe fn text_param(read:impl FnOnce(*mut PWSTR)->windows::core::Result<()>)->String{
    let mut p=PWSTR::null();if read(&mut p).is_err(){return String::new()}CoTaskMemPWSTR::from(p).to_string()
}
struct Fullscreen{style:isize,placement:WINDOWPLACEMENT}
unsafe fn enter_fullscreen(hwnd:HWND)->Option<Fullscreen>{
 let mut placement:WINDOWPLACEMENT=zeroed();placement.length=size_of::<WINDOWPLACEMENT>()as u32;if GetWindowPlacement(hwnd,&mut placement)==0{return None}
 let mut monitor:MONITORINFO=zeroed();monitor.cbSize=size_of::<MONITORINFO>()as u32;if GetMonitorInfoW(MonitorFromWindow(hwnd,MONITOR_DEFAULTTONEAREST),&mut monitor)==0{return None}
 let style=GetWindowLongPtrW(hwnd,GWL_STYLE);let prior=Fullscreen{style,placement};SetLastError(0);let r=SetWindowLongPtrW(hwnd,GWL_STYLE,(WS_POPUP|WS_VISIBLE|WS_CLIPCHILDREN)as isize);if r==0&&GetLastError()!=0{return None}
 let rect=monitor.rcMonitor;let ok=SetWindowPos(hwnd,HWND_TOP,rect.left,rect.top,rect.right-rect.left,rect.bottom-rect.top,SWP_FRAMECHANGED|SWP_NOOWNERZORDER)!=0;
 let mut actual:RECT=zeroed();if !ok||GetWindowRect(hwnd,&mut actual)==0||actual.left!=rect.left||actual.top!=rect.top||actual.right!=rect.right||actual.bottom!=rect.bottom{leave_fullscreen(hwnd,&prior);return None}Some(prior)
}
unsafe fn leave_fullscreen(hwnd:HWND,s:&Fullscreen)->bool{SetLastError(0);let r=SetWindowLongPtrW(hwnd,GWL_STYLE,s.style);if r==0&&GetLastError()!=0{return false}SetWindowPos(hwnd,null_mut(),0,0,0,0,SWP_FRAMECHANGED|SWP_NOMOVE|SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE)!=0&&SetWindowPlacement(hwnd,&s.placement)!=0}
unsafe fn run(url:String,host:String,dir:std::path::PathBuf,stop:Arc<AtomicBool>,allow_data:bool,allow_inline:bool,events:mpsc::SyncSender<Event>,reply:mpsc::Receiver<Delivery>,initial_theme:Value,document_epoch:Arc<AtomicU64>)->std::result::Result<Option<Outcome>,LaunchFailure>{
    let _=CoInitializeEx(None,COINIT_APARTMENTTHREADED).ok().map_err(|_|LaunchFailure::Initialize)?;
    struct Com;impl Drop for Com{fn drop(&mut self){unsafe{CoUninitialize();}}}let _com=Com;
    let instance=GetModuleHandleW(null());let cls=w!("HadalMiniAppWindow");
    let wc=WNDCLASSW{lpfnWndProc:Some(wnd),hInstance:instance,lpszClassName:cls,hCursor:LoadCursorW(null_mut(),IDC_ARROW),hbrBackground:GetStockObject(BLACK_BRUSH)as HBRUSH,..zeroed()};RegisterClassW(&wc);
    let title=accounts::wide(&format!("Hadal · Mini App · {host}"));let hwnd=CreateWindowExW(0,cls,title.as_ptr(),WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN,CW_USEDEFAULT,CW_USEDEFAULT,540,760,null_mut(),null_mut(),instance,null());if hwnd.is_null(){return Err(LaunchFailure::Initialize)}
    struct Frame(HWND);impl Drop for Frame{fn drop(&mut self){unsafe{if IsWindow(self.0)!=0{DestroyWindow(self.0);}}}}let _frame=Frame(hwnd);
    let safety=CreateWindowExW(0,w!("STATIC"),title.as_ptr(),WS_CHILD,0,0,0,0,hwnd,null_mut(),instance,null());
    let exit=CreateWindowExW(0,w!("BUTTON"),w!("Выйти из полноэкранного (Esc)"),WS_CHILD|WS_TABSTOP|BS_PUSHBUTTON as u32,0,0,0,0,hwnd,EXIT_FULLSCREEN as HMENU,instance,null());
    let download_status=CreateWindowExW(0,w!("STATIC"),null(),WS_CHILD|0x000c|0x4000,0,0,0,0,hwnd,null_mut(),instance,null());
    let download_cancel=CreateWindowExW(0,w!("BUTTON"),w!("Отменить все"),WS_CHILD|WS_TABSTOP|BS_PUSHBUTTON as u32,0,0,0,0,hwnd,CANCEL_DOWNLOAD as HMENU,instance,null());
    if safety.is_null()||exit.is_null()||download_status.is_null()||download_cancel.is_null(){return Err(LaunchFailure::Initialize)}for h in [safety,exit,download_status,download_cancel]{SendMessageW(h,WM_SETFONT,GetStockObject(DEFAULT_GUI_FONT)as usize,1);}
    let parent=Wh(hwnd);
    let (_loader,env)=launch::Loader::environment(&dir)?;
    if stop.load(Ordering::Relaxed){return Ok(None)}
    let (tx,rx)=mpsc::channel();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(Box::new(move|h|env.CreateCoreWebView2Controller(parent,&h).map_err(webview2_com::Error::from)),Box::new(move|e,controller|{e?;let _=tx.send(controller);Ok(())})).map_err(|_|LaunchFailure::Initialize)?;
    let controller=rx.recv().map_err(|_|LaunchFailure::Initialize)?.ok_or(LaunchFailure::Initialize)?;
    struct Ctrl(ICoreWebView2Controller);impl Drop for Ctrl{fn drop(&mut self){unsafe{let _=self.0.Close();}}}let _ctrl=Ctrl(controller.clone());
    let web=controller.CoreWebView2().map_err(|_|LaunchFailure::Initialize)?;
    let settings=web.Settings().map_err(|_|LaunchFailure::Initialize)?;settings.SetAreDevToolsEnabled(false).map_err(|_|LaunchFailure::Initialize)?;settings.SetAreHostObjectsAllowed(false).map_err(|_|LaunchFailure::Initialize)?;settings.SetAreDefaultContextMenusEnabled(false).map_err(|_|LaunchFailure::Initialize)?;settings.SetIsWebMessageEnabled(true).map_err(|_|LaunchFailure::Initialize)?;
    let mut tok=EventRegistrationToken::default();let permitted=host.clone();let nav_epoch=document_epoch.clone();
    web.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move|_,args|{if let Some(a)=args{let uri=text_param(|p|a.Uri(p));if origin(&uri).as_deref()!=Some(&permitted){a.SetCancel(true)?;}else{nav_epoch.fetch_add(1,Ordering::AcqRel);}}Ok(())})),&mut tok).map_err(|_|LaunchFailure::Initialize)?;
    // Registration is mandatory: a custom scheme must not bypass the
    // bridge's explicit native confirmation by requesting an OS handler.
    let w18=web.cast::<ICoreWebView2_18>().map_err(|_|LaunchFailure::UpdateRuntime)?;
    w18.add_LaunchingExternalUriScheme(&LaunchingExternalUriSchemeEventHandler::create(Box::new(|_,args|{if let Some(a)=args{a.SetCancel(true)?;}Ok(())})),&mut tok).map_err(|_|LaunchFailure::Initialize)?;
    let frame_origin=host.clone();
    web.add_FrameNavigationStarting(&NavigationStartingEventHandler::create(Box::new(move|_,args|{if let Some(a)=args{
        let uri=text_param(|p|a.Uri(p));if origin(&uri).as_deref()!=Some(&frame_origin){a.SetCancel(true)?;}
    }Ok(())})),&mut tok).map_err(|_|LaunchFailure::Initialize)?;
    web.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|_,args|{if let Some(a)=args{a.SetHandled(true)?;}Ok(())})),&mut tok).map_err(|_|LaunchFailure::Initialize)?;
    web.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(|_,args|{if let Some(a)=args{a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;}Ok(())})),&mut tok).map_err(|_|LaunchFailure::Initialize)?;
    let w4=web.cast::<ICoreWebView2_4>().map_err(|_|LaunchFailure::UpdateRuntime)?;
    w4.add_DownloadStarting(&DownloadStartingEventHandler::create(Box::new(|_,args|{if let Some(a)=args{a.SetCancel(true)?;}Ok(())})),&mut tok).map_err(|_|LaunchFailure::Initialize)?;
    let fullscreen_flag=std::rc::Rc::new(Cell::new(false));let key_flag=fullscreen_flag.clone();let full_pending=std::rc::Rc::new(Cell::new(false));let full_cb=full_pending.clone();let full_denied=std::rc::Rc::new(Cell::new(false));let denied_cb=full_denied.clone();
    controller.add_AcceleratorKeyPressed(&AcceleratorKeyPressedEventHandler::create(Box::new(move|_,args|{if let Some(a)=args{let mut key=0;let mut kind=COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;a.VirtualKey(&mut key)?;a.KeyEventKind(&mut kind)?;if key_flag.get()&&key==27&&kind==COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN{a.SetHandled(true)?;PostMessageW(hwnd,FULLSCREEN,0,0);}}Ok(())})),&mut tok).map_err(|_|LaunchFailure::Initialize)?;
    let pending_permission=std::rc::Rc::new(Cell::new(None::<PendingUi>));let permission_cb=pending_permission.clone();
    let pending_phone=std::rc::Rc::new(Cell::new(None::<PendingUi>));let phone_cb=pending_phone.clone();
    let pending_download=std::rc::Rc::new(Cell::new(None::<PendingUi>));let download_cb=pending_download.clone();
    let pending_custom=std::rc::Rc::new(RefCell::new(std::collections::BTreeMap::<u64,(String,std::time::Instant,u64)>::new()));let custom_cb=pending_custom.clone();
    let download_running=std::rc::Rc::new(Cell::new(false));
    let request_epoch=document_epoch.clone();let event_cb=events.clone();let reply_web=web.clone();
    let output=std::rc::Rc::new(RefCell::new(None));let result=output.clone();let source=host.clone();
    let closing=std::rc::Rc::new(Cell::new(false));let closing_cb=closing.clone();
    let popup=std::rc::Rc::new(RefCell::new(None));let popup_cb=popup.clone();let popup_busy=std::rc::Rc::new(Cell::new(false));let busy_cb=popup_busy.clone();
    let stop_cb=stop.clone();let link_pending=std::rc::Rc::new(RefCell::new(None));let link_cb=link_pending.clone();let link_busy=std::rc::Rc::new(Cell::new(false));let link_busy_cb=link_busy.clone();
    web.add_WebMessageReceived(&WebMessageReceivedEventHandler::create(Box::new(move|_,args|{if let Some(a)=args{
        if stop_cb.load(Ordering::Relaxed){return Ok(())}
        let src=text_param(|p|a.Source(p));if origin(&src).as_deref()!=Some(&source){return Ok(())}
        let mut raw=text_param(|p|a.WebMessageAsJson(p));if raw.len()>8192{config::wipe(&mut raw);return Ok(())}
        if let Ok(mut v)=serde_json::from_str::<Value>(&raw){match v["type"].as_str(){
            Some("web_app_request_fullscreen")=>{if permission_cb.get().is_some()||phone_cb.get().is_some()||download_cb.get().is_some(){receive(&reply_web,"fullscreen_failed",&json!({"error":"UNSUPPORTED"}));}else if denied_cb.get(){receive(&reply_web,"fullscreen_failed",&json!({"error":"UNSUPPORTED"}));}else if !full_cb.replace(true){if PostMessageW(hwnd,FULLSCREEN,1,0)==0{full_cb.set(false);receive(&reply_web,"fullscreen_failed",&json!({"error":"UNSUPPORTED"}));}}},
            Some("web_app_exit_fullscreen")=>{if !full_cb.replace(true){if PostMessageW(hwnd,FULLSCREEN,0,0)==0{full_cb.set(false);}}},
            Some("web_app_request_write_access")=>{if permission_cb.get().is_none()&&phone_cb.get().is_none()&&download_cb.get().is_none(){let id=NEXT_PERMISSION.fetch_add(1,Ordering::Relaxed);let epoch=request_epoch.load(Ordering::Acquire);permission_cb.set(Some((id,std::time::Instant::now(),epoch)));if event_cb.try_send(Event::WriteAccess(id,epoch)).is_err(){permission_cb.set(None);receive(&reply_web,"write_access_requested",&json!({"status":"cancelled"}));}}else if permission_cb.get().is_none(){receive(&reply_web,"write_access_requested",&json!({"status":"cancelled"}));}},
            Some("web_app_request_phone")=>{if phone_cb.get().is_none()&&permission_cb.get().is_none()&&download_cb.get().is_none(){let id=NEXT_PERMISSION.fetch_add(1,Ordering::Relaxed);let epoch=request_epoch.load(Ordering::Acquire);phone_cb.set(Some((id,std::time::Instant::now(),epoch)));if event_cb.try_send(Event::PhoneAccess(id,epoch)).is_err(){phone_cb.set(None);receive(&reply_web,"phone_requested",&json!({"status":"cancelled"}));}}else if phone_cb.get().is_none(){receive(&reply_web,"phone_requested",&json!({"status":"cancelled"}));}},
            Some("web_app_request_file_download")=>{if download_cb.get().is_none(){if phone_cb.get().is_some()||permission_cb.get().is_some(){receive(&reply_web,"file_download_requested",&json!({"status":"cancelled"}));}
                else if let Some(spec)=download::spec(&v["data"]){let id=NEXT_PERMISSION.fetch_add(1,Ordering::Relaxed);let epoch=request_epoch.load(Ordering::Acquire);download_cb.set(Some((id,std::time::Instant::now(),epoch)));if event_cb.try_send(Event::DownloadAccess(id,epoch,spec)).is_err(){download_cb.set(None);receive(&reply_web,"file_download_requested",&json!({"status":"cancelled"}));}}
                else{receive(&reply_web,"file_download_requested",&json!({"status":"cancelled"}));}}},
            Some("web_app_invoke_custom_method")=>{
                let mut pending=custom_cb.borrow_mut();let epoch=request_epoch.load(Ordering::Acquire);
                if let Some(custom)=Custom::parse(&v["data"]){
                    if !pending.values().any(|(id,_,ep)|*ep==epoch&&id==&custom.req_id){
                        let req=custom.req_id.clone();
                        if pending.len()>=8{receive(&reply_web,"custom_method_invoked",&json!({"req_id":req,"error":"TOO_MANY_REQUESTS"}));}
                        else{let id=NEXT_PERMISSION.fetch_add(1,Ordering::Relaxed);pending.insert(id,(req.clone(),std::time::Instant::now(),epoch));if event_cb.try_send(Event::CustomAccess(id,epoch,custom)).is_err(){pending.remove(&id);receive(&reply_web,"custom_method_invoked",&json!({"req_id":req,"error":"UNAVAILABLE"}));}}
                    }
                }else if let Some(req)=v["data"]["req_id"].as_str().filter(|x|!x.is_empty()&&x.len()<=128&&!x.chars().any(|c|c.is_control())){receive(&reply_web,"custom_method_invoked",&json!({"req_id":req,"error":"INVALID_REQUEST"}));}
            },
            Some("web_app_close")=>{PostMessageW(hwnd,REQUEST_CLOSE,1,0);},
            Some("web_app_data_send") if allow_data=>{if let Some(s)=v["data"]["data"].as_str().filter(|v|!v.is_empty()&&v.len()<=4096){
                let mut out=result.borrow_mut();if out.is_none(){*out=Some(Outcome::Data(PrivateData{value:s.to_owned(),document:request_epoch.load(Ordering::Acquire)}));PostMessageW(hwnd,REQUEST_CLOSE,1,0);}
            }},
            Some("web_app_switch_inline_query") if allow_inline=>{if let Some(request)=crate::bot_social_data::mini_switch(&v["data"]){let mut out=result.borrow_mut();if out.is_none(){*out=Some(Outcome::Inline(request));PostMessageW(hwnd,REQUEST_CLOSE,1,0);}}},
            Some("web_app_open_tg_link") if permission_cb.get().is_none()&&phone_cb.get().is_none()&&download_cb.get().is_none()&&!link_busy_cb.get()=>{if let Some(link)=crate::bot_social_data::mini_tg_url(&v["data"]){link_busy_cb.set(true);*link_cb.borrow_mut()=Some((link,false));PostMessageW(hwnd,TG_LINK,0,0);}},
            Some("web_app_open_link") if permission_cb.get().is_none()&&phone_cb.get().is_none()&&download_cb.get().is_none()&&!link_busy_cb.get()=>{if let Some((link,_))=v["data"]["url"].as_str().and_then(crate::fix_data::mini_external_url){link_busy_cb.set(true);*link_cb.borrow_mut()=Some((link,true));PostMessageW(hwnd,TG_LINK,0,0);}},
            Some("web_app_setup_closing_behavior")=>closing_cb.set(v["data"]["need_confirmation"]==true),
            Some("web_app_open_popup") if permission_cb.get().is_none()&&phone_cb.get().is_none()&&download_cb.get().is_none()&&!busy_cb.replace(true)=>{*popup_cb.borrow_mut()=popup_data(&v["data"]);PostMessageW(hwnd,POPUP,0,0);},
            _=>{}
        }config::clear_value(&mut v);}
        config::wipe(&mut raw);
    }Ok(())})),&mut tok).map_err(|_|LaunchFailure::Initialize)?;
    let w=web.clone();let script=BRIDGE.replace("__HADAL_THEME__",&initial_theme.to_string());
    AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(Box::new(move|h|w.AddScriptToExecuteOnDocumentCreated(PCWSTR(accounts::wide(&script).as_ptr()),&h).map_err(webview2_com::Error::from)),Box::new(|e,_|e)).map_err(|_|LaunchFailure::Initialize)?;
    if stop.load(Ordering::Relaxed){return Ok(None)}
    let download_bar=Cell::new(false);let last_bounds=Cell::new(None);let resize=||{let mut rect:RECT=zeroed();GetClientRect(hwnd,&mut rect);let dpi=windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96)as i32;let top=if fullscreen_flag.get(){crate::gdi::scale(34,dpi)}else{0};let bottom=if download_bar.get(){crate::gdi::scale(34,dpi)}else{0};let stamp=(rect.right,rect.bottom,top,bottom,dpi,download_running.get());if last_bounds.get()==Some(stamp){return}last_bounds.set(Some(stamp));let width=crate::gdi::scale(230,dpi).min(rect.right/2).max(1);if top>0{MoveWindow(safety,8,2,(rect.right-width-18).max(1),top-4,1);MoveWindow(exit,rect.right-width-4,2,width,top-4,1);}ShowWindow(safety,if top>0{SW_SHOWNA}else{SW_HIDE});ShowWindow(exit,if top>0{SW_SHOWNA}else{SW_HIDE});if bottom>0{let width=crate::gdi::scale(100,dpi).min(rect.right/3).max(1);MoveWindow(download_status,6,rect.bottom-bottom+4,(rect.right-width-18).max(1),bottom-8,1);MoveWindow(download_cancel,rect.right-width-4,rect.bottom-bottom+2,width,bottom-4,1);}
    ShowWindow(download_status,if bottom>0{SW_SHOWNA}else{SW_HIDE});ShowWindow(download_cancel,if bottom>0&&download_running.get(){SW_SHOWNA}else{SW_HIDE});let _=controller.SetBounds(Wr{left:0,top,right:rect.right,bottom:(rect.bottom-bottom).max(top)});};
    resize();controller.SetIsVisible(true).map_err(|_|LaunchFailure::Initialize)?;web.Navigate(PCWSTR(accounts::wide(&url).as_ptr())).map_err(|_|LaunchFailure::Initialize)?;
    if SetTimer(hwnd,CHECK_TIMER,250,None)==0{return Err(LaunchFailure::Initialize)}ShowWindow(hwnd,SW_SHOWNORMAL);
    let mut jobs:Vec<download::Job>=Vec::new();let mut done_queue=std::collections::VecDeque::new();let mut download_done:Option<std::time::Instant>=None;let mut last_download_label=String::new();let current=|p:&Cell<Option<PendingUi>>,id|p.get().is_some_and(|(request,_,epoch)|request==id&&epoch==document_epoch.load(Ordering::Acquire));
    let mut fullscreen:Option<Fullscreen>=None;let mut msg:MSG=zeroed();while GetMessageW(&mut msg,null_mut(),0,0)>0{
        if stop.load(Ordering::Relaxed){break}
        if msg.hwnd==hwnd{match msg.message{
            WM_TIMER if msg.wParam==CHECK_TIMER=>{
                // No permission result may be delivered to a newly navigated
                // document, even on the same origin.
                for (p,event) in [(&pending_permission,"write_access_requested"),(&pending_phone,"phone_requested"),(&pending_download,"file_download_requested")]{
                    if let Some((_,at,epoch))=p.get(){if epoch!=document_epoch.load(Ordering::Acquire){p.set(None);}else if at.elapsed()>Duration::from_secs(90){p.set(None);receive(&web,event,&json!({"status":"cancelled"}));}}
                }
                pending_custom.borrow_mut().retain(|_,(req,at,epoch)|{if *epoch!=document_epoch.load(Ordering::Acquire){false}else if at.elapsed()>Duration::from_secs(30){receive(&web,"custom_method_invoked",&json!({"req_id":req,"error":"TIMEOUT"}));false}else{true}});
                while let Ok(event)=reply.try_recv(){match event{
                    Delivery::WriteResult(id,allowed)=>{if current(&pending_permission,id){pending_permission.set(None);receive(&web,"write_access_requested",&json!({"status":if allowed{"allowed"}else{"cancelled"}}));}},
                    Delivery::AskWrite(id,name)=>{if current(&pending_permission,id)&&!stop.load(Ordering::Acquire){let buttons=[("allow".into(),"Разрешить".into()),("cancel".into(),"Отмена".into())];let approved=native_popup(hwnd,"Разрешить боту писать тебе?",&format!("{} · {}. Telegram разрешит этому боту отправлять сообщения в личный чат.",name,host),&buttons,&stop).as_deref()==Some("allow")&&!stop.load(Ordering::Acquire)&&current(&pending_permission,id);if events.try_send(Event::WriteDecision(id,approved)).is_err(){pending_permission.set(None);receive(&web,"write_access_requested",&json!({"status":"cancelled"}));}}},
                    Delivery::PhoneResult(id,allowed)=>{if current(&pending_phone,id){pending_phone.set(None);receive(&web,"phone_requested",&json!({"status":if allowed{"sent"}else{"cancelled"}}));}},
                    Delivery::AskPhone(id,name,blocked)=>{if current(&pending_phone,id)&&!stop.load(Ordering::Acquire){let buttons=[("allow".into(),if blocked{"Разблокировать и отправить".into()}else{"Отправить контакт".into()}),("cancel".into(),"Отмена".into())];let body=format!("Бот {} · {} просит твой номер телефона. Будет отправлена карточка твоего контакта в личный чат именно этому боту; Это Mini App сможет получить подтверждённый контакт через Telegram.{}",name,host,if blocked{" Бот также будет разблокирован."}else{""});let approved=native_popup(hwnd,"Отправить свой номер телефона?", &body,&buttons,&stop).as_deref()==Some("allow")&&!stop.load(Ordering::Acquire)&&current(&pending_phone,id);if events.try_send(Event::PhoneDecision(id,approved)).is_err(){pending_phone.set(None);receive(&web,"phone_requested",&json!({"status":"cancelled"}));}}},
                    Delivery::DownloadResult(id)=>{if current(&pending_download,id){pending_download.set(None);receive(&web,"file_download_requested",&json!({"status":"cancelled"}));}},
                    Delivery::AskDownload(id,spec,name)=>{if current(&pending_download,id)&&!stop.load(Ordering::Acquire){
                        let buttons=[("download".into(),"Выбрать место".into()),("cancel".into(),"Отмена".into())];let body=format!("Бот {} · {} просит скачать файл «{}» с {}. Файл будет сохранён в выбранное место с меткой Internet, без автоматического открытия и перезаписи. До 4 ГБ.",name,host,spec.name,spec.origin);
                        let path=if native_popup(hwnd,"Скачать файл Mini App?",&body,&buttons,&stop).as_deref()==Some("download")&&!stop.load(Ordering::Acquire)&&current(&pending_download,id){download::choose(hwnd,&spec.name,&stop)}else{None};
                        let path=path.filter(|_|!stop.load(Ordering::Acquire)&&current(&pending_download,id));
                        if events.try_send(Event::DownloadDecision(id,path)).is_err(){pending_download.set(None);receive(&web,"file_download_requested",&json!({"status":"cancelled"}));}
                    }},
                    Delivery::BeginDownload(id,spec,path)=>{if current(&pending_download,id)&&!stop.load(Ordering::Acquire){pending_download.set(None);
                        if let Some(j)=download::Job::start(spec,path,stop.clone()){jobs.push(j);download_running.set(true);download_bar.set(true);receive(&web,"file_download_requested",&json!({"status":"downloading"}));}
                        else{receive(&web,"file_download_requested",&json!({"status":"cancelled"}));done_queue.push_back("Не удалось начать загрузку (до четырёх одновременно).".into());}
                    }},
                    Delivery::CustomResult(id,response)=>{if let Some((req,_,epoch))=pending_custom.borrow_mut().remove(&id){if epoch==document_epoch.load(Ordering::Acquire)&&response.0["req_id"]==req{receive_private(&web,"custom_method_invoked",&response.0);}}},
                    Delivery::Theme(t)=>{let js=format!("window.__hadalApplyTheme?.({});",t);let _=web.ExecuteScript(PCWSTR(accounts::wide(&js).as_ptr()),None);}
                }}
                let mut i=0;while i<jobs.len(){if let Some(result)=jobs[i].result(){let j=jobs.remove(i);done_queue.push_back(match result{Ok(())=>format!("Сохранён файл: {}",j.name),Err(reason)=>format!("{}: {reason}",j.name)});}else{i+=1;}}
                download_running.set(!jobs.is_empty());if jobs.is_empty(){ShowWindow(download_cancel,SW_HIDE);}
                if download_done.is_some_and(|at|at.elapsed()>Duration::from_secs(8)){download_done=None;}
                let label=if download_done.is_none(){if let Some(message)=done_queue.pop_front(){download_done=Some(std::time::Instant::now());Some(message)}else if let Some(j)=jobs.first(){Some(if jobs.len()==1{format!("{} · {:.1} МБ",j.name,j.progress.load(Ordering::Acquire)as f64/1048576.0)}else{format!("Загрузок: {} · {:.1} МБ",jobs.len(),jobs.iter().map(|j|j.progress.load(Ordering::Acquire)).sum::<u64>()as f64/1048576.0)})}else{None}}else{Some(last_download_label.clone())};
                download_bar.set(label.is_some());if let Some(label)=label{if last_download_label!=label{SetWindowTextW(download_status,accounts::wide(&label).as_ptr());last_download_label=label;}}
                resize();continue
            },
            WM_SIZE=>{resize();continue},
            WM_COMMAND if (msg.wParam&0xffff)==CANCEL_DOWNLOAD as usize=>{for j in &jobs{j.cancel.store(true,Ordering::Release);}continue},
            WM_COMMAND if (msg.wParam&0xffff)==EXIT_FULLSCREEN as usize=>{PostMessageW(hwnd,FULLSCREEN,0,0);continue},
            FULLSCREEN=>{if msg.wParam==0{if let Some(old)=fullscreen.take(){if !leave_fullscreen(hwnd,&old){return Err(LaunchFailure::Initialize)}}fullscreen_flag.set(false);resize();receive(&web,"fullscreen_changed",&json!({"is_fullscreen":false}));}
                else if fullscreen.is_some(){receive(&web,"fullscreen_failed",&json!({"error":"ALREADY_FULLSCREEN"}));}
                else{let buttons=[("yes".into(),"На весь экран".into()),("no".into(),"Оставить окно".into())];if native_popup(hwnd,"Полноэкранный Mini App?",&host,&buttons,&stop).as_deref()==Some("yes")&&!stop.load(Ordering::Relaxed){fullscreen=enter_fullscreen(hwnd);}if fullscreen.is_some(){fullscreen_flag.set(true);resize();receive(&web,"fullscreen_changed",&json!({"is_fullscreen":true,"blur_enabled":false}));}else{full_denied.set(true);receive(&web,"fullscreen_failed",&json!({"error":"UNSUPPORTED"}));}}full_pending.set(false);continue},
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
fn private_bot_chat(v:&Value,bot:i64)->Option<(i64,bool)>{
    let chat=live::number(&v["id"]);if v["@type"]!="chat"||chat<=0||v["type"]["@type"]!="chatTypePrivate"||live::number(&v["type"]["user_id"])!=bot{return None}
    let blocked=if v["block_list"].is_null()||v["block_list"]["@type"]=="blockListStories"{false}else if v["block_list"]["@type"]=="blockListMain"{true}else{return None};
    Some((chat,blocked))
}
fn phone_content(v:&Value,me:i64)->Option<Value>{
    if v["@type"]!="user"||live::number(&v["id"])!=me||me<=0||v["type"]["@type"]!="userTypeRegular"{return None}
    let phone=v["phone_number"].as_str()?;let digits=phone.strip_prefix('+').unwrap_or(phone);
    if digits.is_empty()||digits.len()>32||!digits.bytes().all(|b|b.is_ascii_digit()){return None}
    let first=v["first_name"].as_str()?;let last=v["last_name"].as_str().unwrap_or_default();
    if first.is_empty()||first.chars().count()>128||last.chars().count()>128{return None}
    Some(json!({"@type":"inputMessageContact","contact":{"@type":"contact","phone_number":phone,"first_name":first,"last_name":last,"vcard":"","user_id":me}}))
}
fn phone_message(v:&Value,chat:i64,me:i64)->bool{
    live::number(&v["chat_id"])==chat&&live::number(&v["id"])>0&&v["is_outgoing"]==true&&v["content"]["@type"]=="messageContact"&&live::number(&v["content"]["contact"]["user_id"])==me
}
fn permission_extra(op:&str,sid:u64,req:u64,bot:i64,step:&str)->Value{json!({"op":op,"session":sid,"request":req,"bot":bot,"step":step})}
fn result_details(bot:i64, name:Option<&str>, host:&str, bytes:usize) -> String {
    let name = notice_data::safe_text(name.unwrap_or_default(),60).replace(['\u{2028}','\u{2029}']," ");
    let title = match name.trim() {
        "" => format!("ID бота · {bot}"),
        text => format!("Бот · {text}\nID бота · {bot}"),
    };
    let units = match (bytes % 100,bytes % 10) {
        (11..=14,_) => "байт",
        (_,1) => "байт",
        (_,2..=4) => "байта",
        _ => "байт",
    };
    let domain = host.strip_prefix("https://").unwrap_or(host);
    format!("{title}\nСайт · {domain}\nОбъём данных · {bytes} {units}\n\nTelegram передаст этому боту результат работы мини-приложения.")
}
impl App{
    /// The WebView is already closed when it returns a keyboard result. Bind
    /// the review to the original document, account, chat and forum topic.
    unsafe fn miniapp_result(&self,s:&Session,mut data:PrivateData,confirm:impl FnOnce(&str,&dyn Fn()->bool)->bool) {
        let bytes = data.value.len();
        if !(1..=4096).contains(&bytes) || s.launch != 0 || s.bot <= 0 || s.label.is_empty() ||
            origin(&s.host).as_deref() != Some(s.host.as_str()) { return; }
        let allowed = || {
            let m = self.model.borrow();
            !self.locked.get() && !m.stream && !m.demo && !m.bot && m.ready && m.me > 0 &&
                m.current_id() == Some(s.chat) && self.current_topic() == s.topic &&
                self.account_ui.session_epoch() == s.account_epoch && self.profile().as_ref() == Some(&s.profile) &&
                !s.stop.load(Ordering::Acquire) && data.document == s.epoch.load(Ordering::Acquire)
        };
        if !allowed() { return; }
        let details = {
            let m = self.model.borrow();
            let name = m.users.get(&s.bot).filter(|_|m.bot_users.contains(&s.bot)).map(String::as_str);
            result_details(s.bot,name,&s.host,bytes)
        };
        if !confirm(&details,&allowed) || !allowed() { return; }
        let mut command = json!({"@type":"sendWebAppData","bot_user_id":s.bot,"button_text":s.label,
            "@extra":{"op":"miniapp_data","chat":s.chat,"topic":s.topic}});
        command["data"] = Value::String(std::mem::take(&mut data.value));
        if !self.send(command) { self.alert("Данные мини-приложения не отправлены. Проверь подключение к Telegram."); }
    }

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
        let stop=Arc::new(AtomicBool::new(false));let thread_stop=stop.clone();let active=Arc::new(AtomicBool::new(true));let thread_active=active.clone();let (tx,rx)=mpsc::sync_channel(8);let (delivery,reply)=mpsc::sync_channel(8);let theme=js_theme();let initial_theme=theme.clone();let session_host=host.clone();let sid=NEXT_SESSION.fetch_add(1,Ordering::Relaxed);let epoch=Arc::new(AtomicU64::new(0));let thread_epoch=epoch.clone();let url=url.to_owned();let allow_data=launch==0&&bot>0&&!label.is_empty();
        let dir=std::env::temp_dir().join(format!("Hadal-WebView-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()));
        if std::thread::Builder::new().name("hadal-miniapp".into()).spawn(move||{let result=unsafe{run(url,host,dir.clone(),thread_stop,allow_data,allow_inline,tx.clone(),reply,initial_theme,thread_epoch)};thread_active.store(false,Ordering::Release);let _=tx.send(Event::Closed(result));for _ in 0..8{if std::fs::remove_dir_all(&dir).is_ok()||!dir.exists(){break}std::thread::sleep(Duration::from_millis(250));}}).is_err(){return false}
        if SetTimer(self.hwnd,TIMER,500,None)==0{stop.store(true,Ordering::Relaxed);return false}
        self.miniapp.borrow_mut().0.push(Session{sid,account_epoch:self.account_ui.session_epoch(),host:session_host,epoch,permission:None,phone:None,phone_unknown:false,phone_shared_epoch:None,download:None,custom:Default::default(),custom_rate:Default::default(),delivery,theme,stop,active,events:rx,profile,chat,topic:self.current_topic(),launch,bot,label:label.to_owned()});true
    }
    fn finish_mini_write(&self,sid:u64,request:u64,allowed:bool){if let Some(s)=self.miniapp.borrow_mut().0.iter_mut().find(|s|s.sid==sid&&s.permission.as_ref().is_some_and(|p|p.request==request)){s.permission=None;let _=s.delivery.try_send(Delivery::WriteResult(request,allowed));}}
    fn miniapp_sensitive_valid(&self,s:&Session)->bool{
        let m=self.model.borrow();m.ready&&!m.bot&&!m.stream&&!m.demo&&m.me>0&&!self.locked.get()&&self.profile().as_ref()==Some(&s.profile)&&s.bot>0&&s.active.load(Ordering::Acquire)&&!s.stop.load(Ordering::Acquire)
    }
    fn finish_mini_phone(&self,sid:u64,request:u64,sent:bool,unknown:bool){
        if let Some(s)=self.miniapp.borrow_mut().0.iter_mut().find(|s|s.sid==sid&&s.phone.as_ref().is_some_and(|p|p.request==request)){
            if sent{s.phone_shared_epoch=s.phone.as_ref().map(|p|p.epoch);}s.phone=None;if unknown{s.phone_unknown=true;}let _=s.delivery.try_send(Delivery::PhoneResult(request,sent));
        }
    }
    fn finish_mini_download(&self,sid:u64,request:u64){
        if let Some(s)=self.miniapp.borrow_mut().0.iter_mut().find(|s|s.sid==sid&&s.download.as_ref().is_some_and(|p|p.request==request)){
            s.download=None;let _=s.delivery.try_send(Delivery::DownloadResult(request));
        }
    }
    fn miniapp_phone_update(&self,v:&Value){
        let sent=match v["@type"].as_str(){Some("updateMessageSendSucceeded")=>true,Some("updateMessageSendFailed")=>false,_=>return};
        let old=live::number(&v["old_message_id"]);if old<=0{return}
        let mut state=self.miniapp.borrow_mut();
        for s in &mut state.0{if !self.miniapp_sensitive_valid(s){continue}
            let Some(p)=s.phone.as_mut()else{continue};if p.epoch!=s.epoch.load(Ordering::Acquire)||std::time::Instant::now()>=p.until||!phone_message(&v["message"],p.chat,p.me){continue}
            if p.step==PhoneStep::Await&&p.temp==old{let request=p.request;if sent{s.phone_shared_epoch=Some(p.epoch);}s.phone=None;let _=s.delivery.try_send(Delivery::PhoneResult(request,sent));}
            else if p.step==PhoneStep::Send&&p.early.len()<32{p.early.push((old,sent));}
        }
    }
    unsafe fn miniapp_phone_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];if ex["op"]!="miniapp_phone"{return false}
        let sid=ex["session"].as_u64().unwrap_or_default();let request=ex["request"].as_u64().unwrap_or_default();let bot=live::number(&ex["bot"]);
        let mut state=self.miniapp.borrow_mut();let Some(s)=state.0.iter_mut().find(|s|s.sid==sid&&s.bot==bot&&s.phone.as_ref().is_some_and(|p|p.request==request))else{return true};
        let scope=self.miniapp_sensitive_valid(s);let p=s.phone.as_mut().unwrap();
        if !scope||std::time::Instant::now()>=p.until||p.epoch!=s.epoch.load(Ordering::Acquire){let unknown=matches!(p.step,PhoneStep::Send|PhoneStep::Await);drop(state);self.finish_mini_phone(sid,request,false,unknown);return true}
        if ex["step"]!=p.step.tag(){return true}
        let ty=v["@type"].as_str().unwrap_or_default();let mut next:Option<(PhoneStep,Value)>=None;let mut result:Option<bool>=None;let mut unknown=false;
        if ty=="error"{result=Some(false)}else{match p.step{
            PhoneStep::Bot=>{if ty=="user"&&live::number(&v["id"])==bot&&v["type"]["@type"]=="userTypeBot"{
                let name=format!("{} {}",v["first_name"].as_str().unwrap_or_default(),v["last_name"].as_str().unwrap_or_default());
                p.name=notice_data::safe_text(name.trim(),100);if p.name.is_empty(){p.name="Бот Mini App".into();}p.name.push_str(&format!(" (ID {bot})"));
                next=Some((PhoneStep::Chat,json!({"@type":"createPrivateChat","user_id":bot,"force":false})));
            }else{result=Some(false)}},
            PhoneStep::Chat=>{if let Some((chat,blocked))=private_bot_chat(v,bot){p.chat=chat;p.blocked=blocked;p.step=PhoneStep::Prompt;if s.delivery.try_send(Delivery::AskPhone(request,p.name.clone(),blocked)).is_err(){result=Some(false);}}else{result=Some(false)}},
            PhoneStep::Recheck=>{if private_bot_chat(v,bot)==Some((p.chat,p.blocked)){
                if p.blocked{next=Some((PhoneStep::Unblock,json!({"@type":"setMessageSenderBlockList","sender_id":{"@type":"messageSenderUser","user_id":bot},"block_list":null})))}
                else{next=Some((PhoneStep::Me,json!({"@type":"getMe"})))}
            }else{result=Some(false)}},
            PhoneStep::Unblock=>{if ty=="ok"{next=Some((PhoneStep::Me,json!({"@type":"getMe"})))}else{result=Some(false)}},
            PhoneStep::Me=>{if self.model.borrow().me!=p.me{result=Some(false)}else if let Some(content)=phone_content(v,p.me){
                next=Some((PhoneStep::Send,json!({"@type":"sendMessage","chat_id":p.chat,"topic_id":null,"reply_to":null,"reply_markup":null,
                    "options":{"@type":"messageSendOptions","allow_paid_broadcast":false,"paid_message_star_count":0,"only_preview":false},"input_message_content":content})));
            }else{result=Some(false)}},
            PhoneStep::Send=>{if ty=="message"&&phone_message(v,p.chat,p.me){
                if v["sending_state"].is_null(){result=Some(true)}else if v["sending_state"]["@type"]=="messageSendingStatePending"{
                    let temp=live::number(&v["id"]);if let Some((_,sent))=p.early.iter().find(|(old,_)|*old==temp){result=Some(*sent);}else{p.temp=temp;p.step=PhoneStep::Await;}
                }else{result=Some(false);unknown=true;}
            }else{result=Some(false);unknown=true;}},
            PhoneStep::Prompt|PhoneStep::Await=>return true
        }}
        if let Some((step,mut command))=next{p.step=step;command["@extra"]=permission_extra("miniapp_phone",sid,request,bot,step.tag());drop(state);if !self.send(command){self.finish_mini_phone(sid,request,false,false);}return true}
        if let Some(sent)=result{drop(state);self.finish_mini_phone(sid,request,sent,unknown);}true
    }
    unsafe fn miniapp_download_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];if ex["op"]!="miniapp_download"{return false}
        let sid=ex["session"].as_u64().unwrap_or_default();let request=ex["request"].as_u64().unwrap_or_default();let bot=live::number(&ex["bot"]);
        let mut state=self.miniapp.borrow_mut();let Some(s)=state.0.iter_mut().find(|s|s.sid==sid&&s.bot==bot&&s.download.as_ref().is_some_and(|p|p.request==request))else{return true};
        let scope=self.miniapp_sensitive_valid(s);let p=s.download.as_mut().unwrap();
        if ex["step"]!="check"||p.step!=DownloadStep::Check{return true}
        if !scope||p.epoch!=s.epoch.load(Ordering::Acquire)||std::time::Instant::now()>=p.until||v["@type"]!="ok"{drop(state);self.finish_mini_download(sid,request);return true}
        let name=self.model.borrow().users.get(&bot).cloned().unwrap_or_else(||"Бот Mini App".into());
        p.step=DownloadStep::Prompt;let delivered=s.delivery.try_send(Delivery::AskDownload(request,p.spec.clone(),format!("{} (ID {bot})",notice_data::safe_text(&name,100)))).is_ok();
        if !delivered{drop(state);self.finish_mini_download(sid,request);}true
    }
    fn miniapp_custom_event(&self,v:&Value)->bool{
        let ex=&v["@extra"];if ex["op"]!="miniapp_custom"{return false}
        let sid=ex["session"].as_u64().unwrap_or_default();let request=ex["request"].as_u64().unwrap_or_default();let bot=live::number(&ex["bot"]);
        let mut state=self.miniapp.borrow_mut();let Some(s)=state.0.iter_mut().find(|s|s.sid==sid&&s.bot==bot)else{return true};
        let scope=self.miniapp_sensitive_valid(s);if let Some(p)=s.custom.remove(&request){
            if scope&&p.epoch==s.epoch.load(Ordering::Acquire)&&std::time::Instant::now()<p.until{let _=s.delivery.try_send(Delivery::CustomResult(request,custom_result(v,&p.req_id)));}
        }true
    }
    pub(crate) unsafe fn miniapp_permission_event(&self,v:&Value)->bool{
        self.miniapp_phone_update(v);if self.miniapp_phone_event(v)||self.miniapp_download_event(v)||self.miniapp_custom_event(v){return true}
        let ex=&v["@extra"];if ex["op"]!="miniapp_write"{return false}let sid=ex["session"].as_u64().unwrap_or_default();let req=ex["request"].as_u64().unwrap_or_default();
        let current=self.profile();let info={let state=self.miniapp.borrow();state.0.iter().find(|s|s.sid==sid&&s.bot==live::number(&ex["bot"])&&current.as_ref()==Some(&s.profile)&&self.miniapp_sensitive_valid(s)).and_then(|s|{let p=s.permission.as_ref()?;(p.request==req&&p.epoch==s.epoch.load(Ordering::Acquire)&&std::time::Instant::now()<p.until).then_some((s.bot,s.host.clone(),s.profile.clone(),p.step))})};
        let Some((bot,host,profile,step))=info else{self.finish_mini_write(sid,req,false);return true};
        match write_response(step,v){WriteResponse::Allowed=>{self.finish_mini_write(sid,req,true);return true},WriteResponse::Denied=>{self.finish_mini_write(sid,req,false);return true},WriteResponse::Ignore=>return true,WriteResponse::Ask=>{}}
        let name=self.model.borrow().users.get(&bot).cloned().unwrap_or_else(||"Бот Mini App".into());
        let requested={let mut state=self.miniapp.borrow_mut();state.0.iter_mut().find(|s|s.sid==sid&&s.bot==bot&&s.profile==profile&&s.host==host&&s.active.load(Ordering::Acquire)&&!s.stop.load(Ordering::Relaxed)).is_some_and(|s|{if let Some(p)=s.permission.as_mut().filter(|p|p.request==req&&p.step==PermissionStep::Check&&p.epoch==s.epoch.load(Ordering::Acquire)){p.step=PermissionStep::Prompt;s.delivery.try_send(Delivery::AskWrite(req,notice_data::safe_text(&name,100))).is_ok()}else{false}})};
        if !requested{self.finish_mini_write(sid,req,false);}true
    }
    pub unsafe fn miniapp_tick(&self){
        let mut state=self.miniapp.borrow_mut();if state.0.is_empty(){KillTimer(self.hwnd,TIMER);return}
        let profile=self.profile();let theme=js_theme();let stream=self.model.borrow().stream;for s in &mut state.0{
            if self.locked.get()||stream||profile.as_ref()!=Some(&s.profile)||self.account_ui.session_epoch()!=s.account_epoch{s.stop.store(true,Ordering::Release);}
            if s.theme!=theme&&s.delivery.try_send(Delivery::Theme(theme.clone())).is_ok(){s.theme=theme.clone();}
            let epoch=s.epoch.load(Ordering::Acquire);let now=std::time::Instant::now();
            let expired=s.custom.iter().filter(|(_,p)|p.epoch!=epoch||now>=p.until).map(|(id,_)|*id).collect::<Vec<_>>();for id in expired{if let Some(p)=s.custom.remove(&id){if p.epoch==epoch{let _=s.delivery.try_send(Delivery::CustomResult(id,PrivateJson(json!({"req_id":p.req_id,"error":"TIMEOUT"}))));}}}
            while s.custom_rate.front().is_some_and(|at|now.saturating_duration_since(*at)>=Duration::from_secs(10)){s.custom_rate.pop_front();}

            if s.permission.as_ref().is_some_and(|p|now>=p.until||p.epoch!=epoch){if let Some(p)=s.permission.take(){let _=s.delivery.try_send(Delivery::WriteResult(p.request,false));}}
            if s.phone.as_ref().is_some_and(|p|now>=p.until||p.epoch!=epoch){if let Some(p)=s.phone.take(){s.phone_unknown|=matches!(p.step,PhoneStep::Send|PhoneStep::Await);let _=s.delivery.try_send(Delivery::PhoneResult(p.request,false));}}
            if s.download.as_ref().is_some_and(|p|now>=p.until||p.epoch!=epoch){if let Some(p)=s.download.take(){let _=s.delivery.try_send(Delivery::DownloadResult(p.request));}}
        }
        if self.busy.get()&&!self.locked.get(){return}
        let Some((i,event))=state.0.iter().enumerate().find_map(|(i,s)|match s.events.try_recv(){Ok(v)=>Some((i,v)),Err(mpsc::TryRecvError::Disconnected)=>Some((i,Event::Closed(Err(LaunchFailure::Initialize)))),Err(mpsc::TryRecvError::Empty)=>None})else{return};
        let s=&state.0[i];let valid=self.profile().as_ref()==Some(&s.profile)&&!self.locked.get()&&!s.stop.load(Ordering::Relaxed);
        let link_valid=valid&&s.active.load(Ordering::Acquire);
        let original=valid&&self.model.borrow().current_id().unwrap_or_default()==s.chat&&self.current_topic()==s.topic;
        let result=match event{
            Event::Link(url)=>{drop(state);if link_valid{ShowWindow(self.hwnd,SW_RESTORE);SetForegroundWindow(self.hwnd);self.telegram_deep_link(&url);}return},
            Event::External(url)=>{drop(state);if link_valid{if let Some((url,_))=crate::fix_data::mini_external_url(&url){let result=windows_sys::Win32::UI::Shell::ShellExecuteW(self.hwnd,w!("open"),accounts::wide(&url).as_ptr(),null(),null(),SW_SHOWNORMAL);if result as isize<=32{self.alert("Не удалось открыть браузер.");}}}return},
            Event::WriteAccess(request,epoch)=>{let sid=s.sid;let bot=s.bot;let allowed=link_valid&&self.miniapp_sensitive_valid(s)&&s.epoch.load(Ordering::Acquire)==epoch&&s.permission.is_none()&&s.phone.is_none()&&s.download.is_none();if !allowed{let _=s.delivery.try_send(Delivery::WriteResult(request,false));return}state.0[i].permission=Some(Permission{request,epoch,step:PermissionStep::Check,until:std::time::Instant::now()+Duration::from_secs(55)});drop(state);if !self.send(json!({"@type":"canBotSendMessages","bot_user_id":bot,"@extra":{"op":"miniapp_write","session":sid,"request":request,"bot":bot,"step":"check"}})){self.finish_mini_write(sid,request,false);}return},
            Event::WriteDecision(request,allowed)=>{let sid=s.sid;let bot=s.bot;let valid=link_valid&&self.miniapp_sensitive_valid(s)&&allowed&&s.permission.as_ref().is_some_and(|p|p.request==request&&p.step==PermissionStep::Prompt&&p.epoch==s.epoch.load(Ordering::Acquire)&&std::time::Instant::now()<p.until);if !valid{drop(state);self.finish_mini_write(sid,request,false);return}state.0[i].permission.as_mut().unwrap().step=PermissionStep::Allow;drop(state);if !self.send(json!({"@type":"allowBotToSendMessages","bot_user_id":bot,"@extra":{"op":"miniapp_write","session":sid,"request":request,"bot":bot,"step":"allow"}})){self.finish_mini_write(sid,request,false);}return},
            Event::PhoneAccess(request,epoch)=>{
                let sid=s.sid;let bot=s.bot;let me=self.model.borrow().me;let allowed=link_valid&&self.miniapp_sensitive_valid(s)&&s.epoch.load(Ordering::Acquire)==epoch&&!s.phone_unknown&&s.permission.is_none()&&s.phone.is_none()&&s.download.is_none();
                if !allowed{let _=s.delivery.try_send(Delivery::PhoneResult(request,false));return}
                state.0[i].phone=Some(PhoneRequest{request,epoch,until:std::time::Instant::now()+Duration::from_secs(85),step:PhoneStep::Bot,name:String::new(),chat:0,me,blocked:false,temp:0,early:Vec::new()});
                drop(state);if !self.send(json!({"@type":"getUser","user_id":bot,"@extra":permission_extra("miniapp_phone",sid,request,bot,"bot")})){self.finish_mini_phone(sid,request,false,false);}return
            },
            Event::PhoneDecision(request,allowed)=>{
                let sid=s.sid;let bot=s.bot;let p=s.phone.as_ref().filter(|p|p.request==request&&p.step==PhoneStep::Prompt&&p.epoch==s.epoch.load(Ordering::Acquire)&&std::time::Instant::now()<p.until);
                if p.is_none(){return}if !link_valid||!self.miniapp_sensitive_valid(s)||!allowed{drop(state);self.finish_mini_phone(sid,request,false,false);return}
                let chat=p.unwrap().chat;state.0[i].phone.as_mut().unwrap().step=PhoneStep::Recheck;
                drop(state);if !self.send(json!({"@type":"getChat","chat_id":chat,"@extra":permission_extra("miniapp_phone",sid,request,bot,"recheck")})){self.finish_mini_phone(sid,request,false,false);}return
            },
            Event::DownloadAccess(request,epoch,spec)=>{
                let sid=s.sid;let bot=s.bot;let allowed=link_valid&&self.miniapp_sensitive_valid(s)&&s.epoch.load(Ordering::Acquire)==epoch&&s.permission.is_none()&&s.phone.is_none()&&s.download.is_none();
                if !allowed{let _=s.delivery.try_send(Delivery::DownloadResult(request));return}
                let command=json!({"@type":"checkWebAppFileDownload","bot_user_id":bot,"file_name":spec.name,"url":spec.url,"@extra":permission_extra("miniapp_download",sid,request,bot,"check")});
                state.0[i].download=Some(DownloadRequest{request,epoch,until:std::time::Instant::now()+Duration::from_secs(85),step:DownloadStep::Check,spec});
                drop(state);if !self.send(command){self.finish_mini_download(sid,request);}return
            },
            Event::DownloadDecision(request,path)=>{
                let sid=s.sid;let p=s.download.as_ref().filter(|p|p.request==request&&p.step==DownloadStep::Prompt&&p.epoch==s.epoch.load(Ordering::Acquire)&&std::time::Instant::now()<p.until);
                if !link_valid||!self.miniapp_sensitive_valid(s)||path.is_none()||p.is_none(){drop(state);self.finish_mini_download(sid,request);return}
                let spec=p.unwrap().spec.clone();let sent=s.delivery.try_send(Delivery::BeginDownload(request,spec,path.unwrap())).is_ok();if sent{state.0[i].download=None;}else{drop(state);self.finish_mini_download(sid,request);}return
            },
            Event::CustomAccess(request,epoch,custom)=>{
                let sid=s.sid;let bot=s.bot;let error=if !link_valid||!self.miniapp_sensitive_valid(s)||s.epoch.load(Ordering::Acquire)!=epoch{Some("UNAVAILABLE")}
                    else if custom.method.eq_ignore_ascii_case("getRequestedContact")&&s.phone_shared_epoch!=Some(epoch){Some("ACCESS_DENIED")}
                    else if s.custom.len()>=8||s.custom_rate.len()>=16{Some("TOO_MANY_REQUESTS")}else{None};
                if let Some(error)=error{let _=s.delivery.try_send(Delivery::CustomResult(request,PrivateJson(json!({"req_id":custom.req_id,"error":error}))));return}
                let command=json!({"@type":"sendWebAppCustomRequest","bot_user_id":bot,"method":custom.method,"parameters":custom.params,"@extra":permission_extra("miniapp_custom",sid,request,bot,"custom")});
                let now=std::time::Instant::now();state.0[i].custom.insert(request,CustomWait{epoch,req_id:custom.req_id.clone(),until:now+Duration::from_secs(25)});state.0[i].custom_rate.push_back(now);
                drop(state);if !self.send(command){if let Some(s)=self.miniapp.borrow_mut().0.iter_mut().find(|s|s.sid==sid){if let Some(p)=s.custom.remove(&request){let _=s.delivery.try_send(Delivery::CustomResult(request,PrivateJson(json!({"req_id":p.req_id,"error":"UNAVAILABLE"}))));}}}return
            },
            Event::Closed(result)=>result,
        };
        let s=state.0.remove(i);let empty=state.0.is_empty();drop(state);if empty{KillTimer(self.hwnd,TIMER);}
        if self.profile().as_ref()!=Some(&s.profile){return}
        if s.launch!=0{self.send(json!({"@type":"closeWebApp","web_app_launch_id":s.launch.to_string()}));}
        if self.locked.get(){return}
        match result{
            Err(issue) if valid => {
                let (title,details) = issue.explanation();
                self.busy.set(true);
                modal::notice(self.hwnd,title,details);
                self.busy.set(self.locked.get());
            },
            Ok(Some(Outcome::Data(data))) if original => {
                self.miniapp_result(&s,data,|details,allowed| {
                    self.busy.set(true);
                    let approved = modal::guarded_confirm(self.hwnd,"Отправить данные боту?",details,"Отправить",allowed);
                    self.busy.set(self.locked.get());
                    approved
                });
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

#[cfg(test)]mod permission_tests{use super::*;#[test]fn exact_tdlib_write_permissions_fail_closed(){let response=|step:&str,ty:&str,code:i64|json!({"@type":ty,"code":code,"@extra":{"step":step}});assert_eq!(write_response(PermissionStep::Check,&response("check","ok",0)),WriteResponse::Allowed);assert_eq!(write_response(PermissionStep::Check,&response("check","error",404)),WriteResponse::Ask);assert_eq!(write_response(PermissionStep::Check,&response("check","error",500)),WriteResponse::Denied);assert_eq!(write_response(PermissionStep::Prompt,&response("check","ok",0)),WriteResponse::Ignore);assert_eq!(write_response(PermissionStep::Allow,&response("check","ok",0)),WriteResponse::Ignore);assert_eq!(write_response(PermissionStep::Allow,&response("allow","error",404)),WriteResponse::Denied);assert_eq!(write_response(PermissionStep::Allow,&response("allow","ok",0)),WriteResponse::Allowed);}}

#[cfg(test)]
mod sensitive_tests{
 use super::*;
 #[test]
 fn keyboard_data_prompt_is_bound_to_sender_origin_and_document() { unsafe {
    let _apartment = accessibility::Apartment::new();
    let _graphics = rich_layout::ThreadGraphics;
    let app = create().unwrap();
    assert_eq!(IsWindowVisible(app.hwnd),0);
    let (session,commands,_events) = network::memory_session();
    app.session.replace(Some(session));
    {
        let mut m = app.model.borrow_mut();
        m.ready = true;
        m.me = 99;
        m.stream = false;
        m.bot = false;
        m.demo = false;
        m.active = 0;
        m.chats = vec![model::Chat {
            real:Some(dialogs::Dialog { id:4321, title:"Тест".into(),kind:"private".into(),unread:0,
                preview:String::new(), date:0,order:1,can_send:true }),
            ..Default::default()
        }];
        m.users.insert(4321,"Тестовый бот".into());
        m.bot_users.insert(4321);
    }
    let (_tx,events) = mpsc::sync_channel(1);
    let (delivery,_rx) = mpsc::sync_channel(1);
    let mut session = Session {
        sid:13,account_epoch:app.account_ui.session_epoch(),
        host:origin("https://alpha.example:443/a?secret=test#fixture").unwrap(),
        epoch:Arc::new(AtomicU64::new(2)),permission:None,phone:None,phone_unknown:false,
        phone_shared_epoch:None,download:None,custom:Default::default(),custom_rate:Default::default(),
        delivery,theme:Value::Null,stop:Arc::new(AtomicBool::new(false)),active:Arc::new(AtomicBool::new(false)),
        events,profile:app.profile().unwrap(),chat:4321,topic:0,launch:0,bot:4321,label:"Test Button".into()
    };
    let payload = || PrivateData{value:"aβ●".into(),document:2};
    let shown = Cell::new(0);
    app.miniapp_result(&session,payload(),|details,allowed| {
        shown.set(shown.get()+1);
        assert!(allowed() && commands.try_recv().is_err());
        assert!(details.contains("Тестовый бот") && details.contains("4321"));
        assert!(details.contains("alpha.example") && details.contains("6 байт"));
        assert!(!details.contains("aβ●") && !details.contains("secret") && !details.contains("Test Button"));
        false
    });
    assert_eq!(shown.get(),1);
    assert!(commands.try_recv().is_err());
    session.host = "https://beta.example:8443".into();
    session.bot = 6543;
    for mode in 0..=4 {
        app.miniapp_result(&session,payload(),|details,allowed| {
            assert!(allowed() && details.contains("beta.example:8443") && details.contains("6543"));
            assert!(!details.contains("alpha.example") && !details.contains("Тестовый бот"));
            match mode {
                0 => app.locked.set(true),
                1 => app.model.borrow_mut().stream = true,
                2 => app.model.borrow_mut().chats[0].forum.active = 42,
                3 => session.epoch.store(3,Ordering::Release),
                _ => app.model.borrow_mut().active = model::NONE,
            }
            assert!(!allowed());
            shown.set(shown.get()+1);
            true
        });
        assert!(commands.try_recv().is_err());
        app.locked.set(false);
        app.model.borrow_mut().stream = false;
        app.model.borrow_mut().active = 0;
        app.model.borrow_mut().chats[0].forum.active = 0;
        session.epoch.store(2,Ordering::Release);
    }
    assert_eq!(shown.get(),6);
    session.account_epoch = session.account_epoch.wrapping_add(1);
    app.miniapp_result(&session,payload(),|_,_|panic!("outdated account prompted"));
    session.account_epoch = app.account_ui.session_epoch();
    app.miniapp_result(&session,payload(),|_,allowed| allowed());
    let sent = commands.try_recv().unwrap();
    assert_eq!(sent["@type"],"sendWebAppData");
    assert_eq!(sent["bot_user_id"],6543);
    assert_eq!(sent["data"],"aβ●");
    assert_eq!(sent["button_text"],"Test Button");
    assert!(commands.try_recv().is_err());
    app.session.borrow_mut().take();
    DestroyWindow(app.hwnd);
 }}
 #[test]fn phone_payload_is_only_exact_authenticated_self(){
    let me=json!({"@type":"user","id":17,"type":{"@type":"userTypeRegular"},"phone_number":"+1234567890","first_name":"Тест","last_name":"Профиль"});
    let content=phone_content(&me,17).unwrap();
    assert_eq!(content,json!({"@type":"inputMessageContact","contact":{"@type":"contact","phone_number":"+1234567890","first_name":"Тест","last_name":"Профиль","vcard":"","user_id":17}}));
    assert!(phone_content(&me,18).is_none());
    let mut invalid=me.clone();invalid["phone_number"]=json!("bad");assert!(phone_content(&invalid,17).is_none());
    invalid=me;invalid["type"]["@type"]=json!("userTypeBot");assert!(phone_content(&invalid,17).is_none());
 }
 #[test]fn phone_chat_and_receipt_are_exact(){
    let mut chat=json!({"@type":"chat","id":42,"type":{"@type":"chatTypePrivate","user_id":42},"block_list":null});
    assert_eq!(private_bot_chat(&chat,42),Some((42,false)));assert!(private_bot_chat(&chat,43).is_none());
    chat["block_list"]=json!({"@type":"blockListMain"});assert_eq!(private_bot_chat(&chat,42),Some((42,true)));
    chat["block_list"]=json!({"@type":"blockListStories"});assert_eq!(private_bot_chat(&chat,42),Some((42,false)));
    chat["type"]["@type"]=json!("chatTypeSecret");assert!(private_bot_chat(&chat,42).is_none());
    let mut m=json!({"chat_id":42,"id":888,"is_outgoing":true,"content":{"@type":"messageContact","contact":{"user_id":17}}});
    assert!(phone_message(&m,42,17));assert!(!phone_message(&m,41,17));assert!(!phone_message(&m,42,18));
    m["is_outgoing"]=json!(false);assert!(!phone_message(&m,42,17));
 }
 #[test]fn custom_request_and_result_are_bound_and_bounded(){
    let c=Custom::parse(&json!({"req_id":"req-a","method":"getRequestedContact","params":{}})).unwrap();assert_eq!(c.req_id,"req-a");assert_eq!(c.params,"{}");
    assert!(Custom::parse(&json!({"req_id":"r","method":"get/contact","params":{}})).is_none());
    assert!(Custom::parse(&json!({"req_id":"r","method":"send","params":"not an object"})).is_none());
    let result=custom_result(&json!({"@type":"customRequestResult","result":"{\"status\":\"ok\"}"}),"req-a");assert_eq!(result.0,json!({"req_id":"req-a","result":{"status":"ok"}}));
    assert_eq!(custom_result(&json!({"@type":"customRequestResult","result":"garbage"}),"req-b").0["error"],"INVALID_RESULT");
 }
 /// Real App::miniapp_tick/TDLib command routing against synthetic in-memory
 /// session. Never create a WebView, visible window or real network session;
 /// run this individually on a Windows test process.
 #[test]#[ignore="explicit hidden native protocol fixture, no real account"]
 fn native_protocol_fixture(){unsafe{
    let _apartment=accessibility::Apartment::new();let _graphics=rich_layout::ThreadGraphics;let a=create().unwrap();
    assert_eq!(IsWindowVisible(a.hwnd),0);let (session,commands,_events)=network::memory_session();a.session.replace(Some(session));
    {let mut m=a.model.borrow_mut();m.ready=true;m.me=111;m.stream=false;m.bot=false;m.demo=false;}
    let profile=a.profile().unwrap();let (events,source)=mpsc::sync_channel(16);let (delivery,replies)=mpsc::sync_channel(16);
    let doc=Arc::new(AtomicU64::new(1));a.miniapp.borrow_mut().0.push(Session{sid:987,account_epoch:a.account_ui.session_epoch(),host:"https://fixture.example".into(),epoch:doc.clone(),permission:None,phone:None,phone_unknown:false,phone_shared_epoch:None,download:None,custom:Default::default(),custom_rate:Default::default(),delivery,theme:js_theme(),stop:Arc::new(AtomicBool::new(false)),active:Arc::new(AtomicBool::new(true)),events:source,profile,chat:4321,topic:0,launch:0,bot:4321,label:String::new()});
    let request=|event:Event|{events.send(event).unwrap();a.miniapp_tick();};
    let respond=|cmd:Value,mut reply:Value|{reply["@extra"]=cmd["@extra"].clone();assert!(a.miniapp_permission_event(&reply));};
    let custom=||Custom::parse(&json!({"req_id":"contact","method":"getRequestedContact","params":{}})).unwrap();
    request(Event::CustomAccess(99,1,custom()));match replies.try_recv().unwrap(){Delivery::CustomResult(99,v)=>assert_eq!(v.0["error"],"ACCESS_DENIED"),_=>panic!("expected no implicit contact access")}
    assert!(commands.try_recv().is_err());
    request(Event::PhoneAccess(10,1));let cmd=commands.try_recv().unwrap();assert_eq!(cmd["@type"],"getUser");assert_eq!(cmd["user_id"],4321);
    respond(cmd,json!({"@type":"user","id":4321,"first_name":"Тестовый бот","type":{"@type":"userTypeBot"}}));
    let cmd=commands.try_recv().unwrap();assert_eq!(cmd["@type"],"createPrivateChat");assert_eq!(cmd["user_id"],4321);
    let blocked=json!({"@type":"chat","id":4321,"type":{"@type":"chatTypePrivate","user_id":4321},"block_list":{"@type":"blockListMain"}});
    respond(cmd,blocked.clone());assert!(matches!(replies.try_recv().unwrap(),Delivery::AskPhone(10,_,true)));assert!(commands.try_recv().is_err());
    request(Event::PhoneDecision(10,true));let cmd=commands.try_recv().unwrap();assert_eq!(cmd["@type"],"getChat");respond(cmd,blocked);
    let cmd=commands.try_recv().unwrap();assert_eq!(cmd["@type"],"setMessageSenderBlockList");assert_eq!(cmd["sender_id"]["user_id"],4321);assert!(cmd["block_list"].is_null());respond(cmd,json!({"@type":"ok"}));
    let cmd=commands.try_recv().unwrap();assert_eq!(cmd["@type"],"getMe");respond(cmd,json!({"@type":"user","id":111,"type":{"@type":"userTypeRegular"},"phone_number":"+10000000000","first_name":"Fixture","last_name":""}));
    let cmd=commands.try_recv().unwrap();assert_eq!(cmd["@type"],"sendMessage");assert_eq!(cmd["chat_id"],4321);assert_eq!(cmd["input_message_content"]["contact"]["phone_number"],"+10000000000");assert_eq!(cmd["input_message_content"]["contact"]["user_id"],111);
    let message=json!({"@type":"message","id":700,"chat_id":4321,"is_outgoing":true,"content":{"@type":"messageContact","contact":{"user_id":111}},"sending_state":{"@type":"messageSendingStatePending"}});
    respond(cmd,message.clone());assert!(replies.try_recv().is_err());
    let mut sent=message;sent["id"]=json!(701);sent["sending_state"]=Value::Null;
    let mut wrong=sent.clone();wrong["chat_id"]=json!(4322);
    assert!(!a.miniapp_permission_event(&json!({"@type":"updateMessageSendSucceeded","old_message_id":700,"message":wrong})));assert!(replies.try_recv().is_err());
    assert!(!a.miniapp_permission_event(&json!({"@type":"updateMessageSendSucceeded","old_message_id":700,"message":sent})));assert!(matches!(replies.try_recv().unwrap(),Delivery::PhoneResult(10,true)));
    request(Event::CustomAccess(11,1,custom()));let cmd=commands.try_recv().unwrap();assert_eq!(cmd["@type"],"sendWebAppCustomRequest");assert_eq!(cmd["bot_user_id"],4321);assert_eq!(cmd["method"],"getRequestedContact");assert_eq!(cmd["parameters"],"{}");
    respond(cmd,json!({"@type":"customRequestResult","result":"{\"contact\":\"confirmed\"}"}));match replies.try_recv().unwrap(){Delivery::CustomResult(11,v)=>assert_eq!(v.0["result"]["contact"],"confirmed"),_=>panic!("wrong custom result")}
    doc.store(2,Ordering::Release);request(Event::CustomAccess(12,2,custom()));match replies.try_recv().unwrap(){Delivery::CustomResult(12,v)=>assert_eq!(v.0["error"],"ACCESS_DENIED"),_=>panic!("stale document leaked")};assert!(commands.try_recv().is_err());
    let file=||download::spec(&json!({"url":"https://example.org/a.pdf","file_name":"a.pdf"})).unwrap();
    request(Event::DownloadAccess(13,2,file()));let cmd=commands.try_recv().unwrap();assert_eq!(cmd["@type"],"checkWebAppFileDownload");assert_eq!(cmd["url"],"https://example.org/a.pdf");assert_eq!(cmd["file_name"],"a.pdf");assert_eq!(cmd["bot_user_id"],4321);
    respond(cmd,json!({"@type":"error","code":400}));assert!(matches!(replies.try_recv().unwrap(),Delivery::DownloadResult(13)));
    request(Event::DownloadAccess(14,2,file()));respond(commands.try_recv().unwrap(),json!({"@type":"ok"}));assert!(matches!(replies.try_recv().unwrap(),Delivery::AskDownload(14,_,_)));assert!(commands.try_recv().is_err());
    request(Event::DownloadDecision(14,None));assert!(matches!(replies.try_recv().unwrap(),Delivery::DownloadResult(14)));assert!(commands.try_recv().is_err());
    request(Event::DownloadAccess(15,2,file()));respond(commands.try_recv().unwrap(),json!({"@type":"ok"}));assert!(matches!(replies.try_recv().unwrap(),Delivery::AskDownload(15,_,_)));
    let chosen=std::env::temp_dir().join("not-written-by-fixture.pdf");request(Event::DownloadDecision(15,Some(chosen.clone())));match replies.try_recv().unwrap(){Delivery::BeginDownload(15,spec,path)=>{assert_eq!(spec.url,"https://example.org/a.pdf");assert_eq!(path,chosen);},_=>panic!("download did not bind exact server-approved request")}
    assert!(!chosen.exists());assert!(commands.try_recv().is_err());
    a.miniapp.borrow_mut().0.clear();a.session.borrow_mut().take();assert_ne!(DestroyWindow(a.hwnd),0);
 }}

}
