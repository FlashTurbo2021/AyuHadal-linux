//! Native calendar/time chooser and rendering for TDLib date entities.
use crate::{date_data::{self,DateEntity,Parts,Precision,Style},gdi,App};
use serde_json::Value;
use std::{cell::Cell,mem::{size_of,zeroed},ptr::{null,null_mut},time::{SystemTime,UNIX_EPOCH}};
use windows_sys::{core::w,Win32::{
    Foundation::*,
    Graphics::{Dwm::*,Gdi::*},
    System::{LibraryLoader::GetModuleHandleW,SystemInformation::GetLocalTime,Time::*},
    UI::{Controls::*,HiDpi::{AdjustWindowRectExForDpi,GetDpiForWindow},Input::KeyboardAndMouse::{EnableWindow,IsWindowEnabled,SetFocus,GetFocus},WindowsAndMessaging::*},
}};
pub fn now()->i64{
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0,|t|t.as_secs().min(i64::MAX as u64)as i64)
}
fn local_time(ts:i32,local:bool)->Option<SYSTEMTIME>{
    if ts<=0{return None}
    let file=(ts as u64+11_644_473_600)*10_000_000;
    let ft=FILETIME{dwLowDateTime:file as u32,dwHighDateTime:(file>>32)as u32};
    unsafe{
        let mut utc=zeroed();
        if FileTimeToSystemTime(&ft,&mut utc)==0{return None}
        if !local{return Some(utc)}
        let mut wall=zeroed();
        (SystemTimeToTzSpecificLocalTimeEx(null(),&utc,&mut wall)!=0).then_some(wall)
    }
}
pub fn local_date_time(ts:i64)->String{let Some(st)=i32::try_from(ts).ok().and_then(|ts|local_time(ts,true))else{return format!("Unix {ts}")};format!("{:02}.{:02}.{:04} {:02}:{:02}:{:02}",st.wDay,st.wMonth,st.wYear,st.wHour,st.wMinute,st.wSecond)}
fn parts(st:SYSTEMTIME)->Parts{
    Parts{year:st.wYear,month:st.wMonth,day:st.wDay,weekday:st.wDayOfWeek,hour:st.wHour,minute:st.wMinute,second:st.wSecond}
}
fn timestamp(st:&SYSTEMTIME)->Option<i32>{
    unsafe{
        let mut utc=zeroed();let mut file=zeroed();
        if TzSpecificLocalTimeToSystemTimeEx(null(),st,&mut utc)==0||SystemTimeToFileTime(&utc,&mut file)==0{return None}
        let ticks=(u64::from(file.dwHighDateTime)<<32)|u64::from(file.dwLowDateTime);
        let ts=i32::try_from(ticks.checked_div(10_000_000)?.checked_sub(11_644_473_600)?).ok().filter(|n|*n>0)?;
        // Nonexistent local times during DST transitions must not silently shift.
        let back=local_time(ts,true)?;
        let same=st.wYear==back.wYear&&st.wMonth==back.wMonth&&st.wDay==back.wDay&&st.wHour==back.wHour&&st.wMinute==back.wMinute&&st.wSecond==back.wSecond;
        same.then_some(ts)
    }
}
pub fn formatted(d:DateEntity)->Option<String>{
    match d.style{
        Style::Original=>None,
        Style::Relative=>Some(date_data::relative(d.unix_time,now())),
        Style::Absolute{date,time,weekday}=>date_data::absolute(parts(local_time(d.unix_time,true)?),date,time,weekday),
    }
}
pub fn cache_stamp(fmt:&Value)->u64{
    use std::hash::{Hash,Hasher};
    let mut stamp=std::collections::hash_map::DefaultHasher::new();
    for entity in fmt["entities"].as_array().into_iter().flatten(){
        if let Some(d)=DateEntity::parse(&entity["type"]).filter(|d|d.style==Style::Relative){
            date_data::relative(d.unix_time,now()).hash(&mut stamp);
        }
    }
    stamp.finish()
}
#[derive(Clone)]
pub struct Hit {pub rect:RECT,pub date:DateEntity,pub label:Option<String>,pub copyable:bool}
impl Hit{
    pub fn changed(&self)->bool { self.date.style==Style::Relative&&self.label!=formatted(self.date) }
}
impl App{
    pub unsafe fn inspect_date(&self,hit:Hit){
        let Some(local)=local_time(hit.date.unix_time,true)else{return};
        let Some(utc)=local_time(hit.date.unix_time,false)else{return};
        let local=date_data::absolute(parts(local),Precision::Long,Precision::Long,true).unwrap_or_default();
        let utc=date_data::absolute(parts(utc),Precision::Long,Precision::Long,true).unwrap_or_default();
        let text=format!("Местное время: {local}\nUTC: {utc}\nUnix: {}",hit.date.unix_time);
        if self.approve("Дата и время",&text,if hit.copyable{"Копировать"}else{"Закрыть"})&&hit.copyable{
            if let Err(e)=crate::file_ui::clipboard(self.hwnd,&text){self.alert(&e);}
        }
    }
}

const DATE:i32=201;const TIME:i32=202;const MODE:i32=203;const DATE_STYLE:i32=204;const TIME_STYLE:i32=205;const WEEKDAY:i32=206;
const PREVIEW:i32=207;const REMOVE:i32=208;const DESCRIPTION:i32=209;
const DATE_LABEL:i32=210;const TIME_LABEL:i32=211;const MODE_LABEL:i32=212;
const DATE_STYLE_LABEL:i32=213;const TIME_STYLE_LABEL:i32=214;const PREVIEW_LABEL:i32=215;
const STYLE:u32=WS_POPUP|WS_CAPTION|WS_SYSMENU|WS_CLIPCHILDREN|DS_MODALFRAME as u32;
#[derive(Clone,Copy,PartialEq,Eq)]
enum Purpose{Format,Schedule,History}
struct Chooser{
    purpose:Purpose,
    existing:Option<DateEntity>,
    result:Cell<Option<Option<DateEntity>>>,
    font:Cell<HFONT>,
    brush:HBRUSH,
}
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain([0]).collect()}
/// Some(None) explicitly removes an existing date; None is cancellation.
pub unsafe fn choose(parent:HWND,existing:Option<DateEntity>)->Option<Option<DateEntity>>{
    choose_mode(parent,existing,Purpose::Format)
}
pub unsafe fn choose_schedule(parent:HWND)->Option<i32>{
    choose_mode(parent,None,Purpose::Schedule)?.map(|d|d.unix_time)
}
pub unsafe fn choose_history(parent:HWND,day:(u16,u16,u16))->Option<i32>{
    let mut t:SYSTEMTIME=zeroed();t.wYear=day.0;t.wMonth=day.1;t.wDay=day.2;t.wHour=23;t.wMinute=59;t.wSecond=59;
    let preset=timestamp(&t).map(|unix_time|DateEntity{unix_time,style:Style::Original});
    choose_mode(parent,preset,Purpose::History)?.map(|d|d.unix_time)
}
unsafe fn choose_mode(parent:HWND,existing:Option<DateEntity>,purpose:Purpose)->Option<Option<DateEntity>>{
    let init=INITCOMMONCONTROLSEX{dwSize:size_of::<INITCOMMONCONTROLSEX>()as u32,dwICC:ICC_DATE_CLASSES};
    if InitCommonControlsEx(&init)==0{return None}
    let data=Chooser{purpose,existing,result:Cell::new(None),font:Cell::new(null_mut()),brush:CreateSolidBrush(gdi::rgb(0x191919))};
    let template=[STYLE,0,0,0,0,0];
    let enabled=IsWindowEnabled(parent)!=0;
    let result=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),parent,Some(procedure),(&data as *const Chooser)as isize);
    if enabled&&IsWindow(parent)!=0&&IsWindowEnabled(parent)==0{EnableWindow(parent,1);}
    if !data.font.get().is_null(){DeleteObject(data.font.get());}
    DeleteObject(data.brush);
    if result==IDOK as isize {data.result.take()}else{None}
}
unsafe fn child(hwnd:HWND,class:*const u16,id:i32,text:&str,style:u32)->HWND{
    CreateWindowExW(0,class,wide(text).as_ptr(),WS_CHILD|WS_VISIBLE|style,0,0,1,1,hwnd,id as HMENU,GetModuleHandleW(null()),null())
}
unsafe fn combo(hwnd:HWND,id:i32,labels:&[&str],index:usize)->bool{
    let c=child(hwnd,w!("COMBOBOX"),id,"",WS_TABSTOP|WS_VSCROLL|CBS_DROPDOWNLIST as u32);
    if c.is_null(){return false}
    for l in labels {SendMessageW(c,CB_ADDSTRING,0,wide(l).as_ptr()as isize);}
    SendMessageW(c,CB_SETCURSEL,index,0);
    true
}
impl Chooser{
    unsafe fn init(&self,hwnd:HWND)->bool{
        SetWindowTextW(hwnd,match self.purpose{Purpose::Format=>w!("Дата и время"),Purpose::Schedule=>w!("Отложить отправку"),Purpose::History=>w!("Перейти к дате")});
        let dark=u32::from(crate::visual_system::wallpaper_allowed());
        DwmSetWindowAttribute(hwnd,DWMWA_USE_IMMERSIVE_DARK_MODE as u32,(&dark as *const u32).cast(),4);
        for (id,label) in [(DESCRIPTION,"Часовой пояс этого компьютера. Получатель увидит дату в своём часовом поясе."),
            (DATE_LABEL,"Дата"),(TIME_LABEL,"Время"),(MODE_LABEL,"Отображение"),(DATE_STYLE_LABEL,"Дата"),(TIME_STYLE_LABEL,"Время"),(PREVIEW_LABEL,"Предпросмотр"),(PREVIEW,"")]{
            if child(hwnd,w!("STATIC"),id,label,0x80).is_null(){return false}
        }
        let date=child(hwnd,w!("SysDateTimePick32"),DATE,"",WS_TABSTOP|DTS_SHORTDATEFORMAT);
        let time=child(hwnd,w!("SysDateTimePick32"),TIME,"",WS_TABSTOP|DTS_TIMEFORMAT|DTS_UPDOWN);
        if date.is_null()||time.is_null(){return false}
        SendMessageW(date,DTM_SETFORMATW,0,w!("dd.MM.yyyy")as isize);
        SendMessageW(time,DTM_SETFORMATW,0,w!("HH:mm:ss")as isize);
        let mut st=zeroed();
        if let Some(v)=self.existing.and_then(|d|local_time(d.unix_time,true)){st=v;}
        else if self.purpose==Purpose::Schedule {if let Some(v)=i32::try_from(now()+300).ok().and_then(|n|local_time(n,true)){st=v;}else{GetLocalTime(&mut st);}}
        else{GetLocalTime(&mut st);}
        st.wMilliseconds=0;
        for c in [date,time]{SendMessageW(c,DTM_SETSYSTEMTIME,GDT_VALID as usize,(&st as *const SYSTEMTIME)as isize);}
        let style=self.existing.map_or(Style::Absolute{date:Precision::Long,time:Precision::Short,weekday:false},|d|d.style);
        let (mode,d,t,weekday)=match style{
            Style::Original=>(0,Precision::Long,Precision::Short,false),
            Style::Relative=>(1,Precision::Long,Precision::Short,false),
            Style::Absolute{date,time,weekday}=>(2,date,time,weekday),
        };
        if !combo(hwnd,MODE,&["Оставить исходный текст","Относительное время","Дата и время"],mode)||
           !combo(hwnd,DATE_STYLE,&["Не показывать","Кратко (24.12.26)","Полностью (24 декабря 2026)"],d.index())||
           !combo(hwnd,TIME_STYLE,&["Не показывать","Кратко (15:30)","Полностью (15:30:45)"],t.index()){return false}
        let checkbox=child(hwnd,w!("BUTTON"),WEEKDAY,"Добавить день недели",WS_TABSTOP|BS_AUTOCHECKBOX as u32);
        if checkbox.is_null(){return false}
        SendMessageW(checkbox,BM_SETCHECK,if weekday{BST_CHECKED as usize}else{BST_UNCHECKED as usize},0);
        for (id,label,style) in [(IDOK,"Применить",BS_DEFPUSHBUTTON),(IDCANCEL,"Отмена",BS_PUSHBUTTON),(REMOVE,"Убрать дату",BS_PUSHBUTTON)]{
            if child(hwnd,w!("BUTTON"),id,label,WS_TABSTOP|style as u32).is_null(){return false}
        }
        if self.existing.is_none()||self.purpose!=Purpose::Format{ShowWindow(GetDlgItem(hwnd,REMOVE),SW_HIDE);}
        if self.purpose!=Purpose::Format {
            for id in [MODE_LABEL,MODE,DATE_STYLE_LABEL,TIME_STYLE_LABEL,DATE_STYLE,TIME_STYLE,WEEKDAY]{ShowWindow(GetDlgItem(hwnd,id),SW_HIDE);}
            if self.purpose==Purpose::History{for id in [TIME_LABEL,TIME]{ShowWindow(GetDlgItem(hwnd,id),SW_HIDE);}}
            SetWindowTextW(GetDlgItem(hwnd,DESCRIPTION),if self.purpose==Purpose::History{w!("Выбери день в местном часовом поясе.")}else{w!("Сообщение отправит Telegram в выбранное время, даже если приложение закрыто.")});
            SetWindowTextW(GetDlgItem(hwnd,IDOK),if self.purpose==Purpose::History{w!("Перейти")}else{w!("Запланировать")});
        }
        self.layout(hwnd,None);
        crate::visual_system::dialog_theme(hwnd);
        self.update(hwnd);
        SetFocus(date);
        if self.purpose==Purpose::History{PostMessageW(date,WM_KEYDOWN,0x73,0);}
        true
    }
    unsafe fn layout(&self,hwnd:HWND,suggested:Option<RECT>){
        let owner=GetWindow(hwnd,GW_OWNER);
        let anchor=if suggested.is_some()||owner.is_null(){hwnd}else{owner};
        let dpi=GetDpiForWindow(anchor).max(96)as i32;
        let s=|v:i32|gdi::scale(v,dpi);
        let font=CreateFontW(-s((15*i32::from(crate::visual_system::text_scale())+50)/100),0,0,0,400,0,0,0,DEFAULT_CHARSET as u32,0,0,CLEARTYPE_QUALITY as u32,0,crate::gdi::text_face());
        let old=self.font.replace(font);
        let move_ =|id,x,y,w,h| {
            let c=GetDlgItem(hwnd,id);SendMessageW(c,WM_SETFONT,font as usize,1);
            MoveWindow(c,s(x),s(y),s(w),s(h),1);
        };
        move_(DESCRIPTION,18,16,450,42);
        move_(DATE_LABEL,18,67,210,20);move_(TIME_LABEL,256,67,210,20);
        move_(DATE,18,90,218,30);move_(TIME,256,90,212,30);
        move_(MODE_LABEL,18,132,450,20);move_(MODE,18,155,450,120);
        move_(DATE_STYLE_LABEL,18,195,210,20);move_(TIME_STYLE_LABEL,256,195,210,20);
        move_(DATE_STYLE,18,218,218,120);move_(TIME_STYLE,256,218,212,120);
        move_(WEEKDAY,18,254,450,28);
        move_(PREVIEW_LABEL,18,299,450,20);move_(PREVIEW,18,323,450,47);
        move_(REMOVE,18,381,138,35);move_(IDCANCEL,216,381,118,35);move_(IDOK,348,381,120,35);
        if !old.is_null(){DeleteObject(old);}
        if self.purpose!=Purpose::Format{
            move_(PREVIEW_LABEL,18,132,450,20);move_(PREVIEW,18,154,450,42);
            move_(IDCANCEL,216,205,118,35);move_(IDOK,348,205,120,35);
        }
        let (width,height)=(s(486),s(if self.purpose==Purpose::Format{434}else{256}));let mut frame:RECT=zeroed();
        AdjustWindowRectExForDpi(&mut frame,STYLE,0,WS_EX_DLGMODALFRAME,dpi as u32);
        let (width,height)=(width+frame.right-frame.left,height+frame.bottom-frame.top);
        let mut bounds=suggested.unwrap_or_else(||zeroed());
        if suggested.is_none(){GetWindowRect(anchor,&mut bounds);bounds.left=(bounds.left+bounds.right-width)/2;bounds.top=(bounds.top+bounds.bottom-height)/2;}
        let mut info:MONITORINFO=zeroed();info.cbSize=size_of::<MONITORINFO>()as u32;
        GetMonitorInfoW(MonitorFromWindow(anchor,MONITOR_DEFAULTTONEAREST),&mut info);
        let r=info.rcWork;
        SetWindowPos(hwnd,null_mut(),bounds.left.min(r.right-width).max(r.left),bounds.top.min(r.bottom-height).max(r.top),width,height,SWP_NOZORDER|SWP_NOACTIVATE);
    }
    unsafe fn read(&self,hwnd:HWND)->Option<DateEntity>{
        let mut d:SYSTEMTIME=zeroed();let mut t:SYSTEMTIME=zeroed();
        for (id,st) in [(DATE,&mut d),(TIME,&mut t)]{
            if SendMessageW(GetDlgItem(hwnd,id),DTM_GETSYSTEMTIME,0,(st as *mut SYSTEMTIME)as isize)!=GDT_VALID as isize{return None}
        }
        d.wHour=t.wHour;d.wMinute=t.wMinute;d.wSecond=t.wSecond;d.wMilliseconds=0;
        if self.purpose==Purpose::History{d.wHour=23;d.wMinute=59;d.wSecond=59;}
        if self.purpose!=Purpose::Format{
            let unix_time=timestamp(&d)?;
            if self.purpose==Purpose::Schedule && !crate::text_data::SendMode::At(unix_time).valid_at(now()){return None}
            return Some(DateEntity{unix_time,style:Style::Original});
        }
        let selected=|id|SendMessageW(GetDlgItem(hwnd,id),CB_GETCURSEL,0,0)as i32;
        let style=match selected(MODE){
            0=>Style::Original,1=>Style::Relative,2=>Style::Absolute{date:Precision::from_index(selected(DATE_STYLE)),time:Precision::from_index(selected(TIME_STYLE)),weekday:SendMessageW(GetDlgItem(hwnd,WEEKDAY),BM_GETCHECK,0,0)==BST_CHECKED as isize},
            _=>return None,
        };
        Some(DateEntity{unix_time:timestamp(&d)?,style})
    }
    unsafe fn update(&self,hwnd:HWND){
        let absolute=SendMessageW(GetDlgItem(hwnd,MODE),CB_GETCURSEL,0,0)==2;
        for id in [DATE_STYLE,TIME_STYLE,WEEKDAY]{EnableWindow(GetDlgItem(hwnd,id),i32::from(absolute));}
        let date=self.read(hwnd);
        EnableWindow(GetDlgItem(hwnd,IDOK),i32::from(date.is_some()));
        let preview=match date{
            Some(date) if self.purpose!=Purpose::Format=>local_time(date.unix_time,true)
                .and_then(|st|date_data::absolute(parts(st),Precision::Long,if self.purpose==Purpose::History{Precision::None}else{Precision::Long},true)).unwrap_or_default(),
            Some(date)=>formatted(date).unwrap_or_else(||"Исходный текст не изменится".into()),
            None=>if self.purpose==Purpose::Schedule{"Выбери будущее время, не позднее 367 дней."}else{"Некорректная дата (Unix 1970–2038) или недоступное местное время."}.into(),
        };
        SetWindowTextW(GetDlgItem(hwnd,PREVIEW),wide(&preview).as_ptr());
    }
}
unsafe extern "system" fn procedure(hwnd:HWND,msg:u32,wp:usize,lp:isize)->isize{
    if msg==WM_INITDIALOG{
        SetWindowLongPtrW(hwnd,GWLP_USERDATA,lp);
        if !(*(lp as *const Chooser)).init(hwnd){EndDialog(hwnd,IDCANCEL as isize);}
        return 0
    }
    let Some(c)=(GetWindowLongPtrW(hwnd,GWLP_USERDATA)as *const Chooser).as_ref()else{return 0};
    match msg{
        WM_COMMAND=>{
            match (wp&0xffff)as i32{
                IDOK=> {
                    if GetFocus()==GetDlgItem(hwnd,IDCANCEL){EndDialog(hwnd,IDCANCEL as isize);}
                    else if let Some(date)=c.read(hwnd){c.result.set(Some(Some(date)));EndDialog(hwnd,IDOK as isize);}
                    else{c.update(hwnd);}
                },
                IDCANCEL=>{EndDialog(hwnd,IDCANCEL as isize);},
                REMOVE=>if c.existing.is_some()&&c.purpose==Purpose::Format{c.result.set(Some(None));EndDialog(hwnd,IDOK as isize);},
                _=>c.update(hwnd),
            }
        },
        WM_NOTIFY=>c.update(hwnd),
        WM_CLOSE=>{EndDialog(hwnd,IDCANCEL as isize);},
        WM_CTLCOLORDLG=>return c.brush as isize,
        WM_CTLCOLORSTATIC|WM_CTLCOLORBTN=>{
            SetTextColor(wp as HDC,gdi::rgb(0xdcdcdc));SetBkColor(wp as HDC,gdi::rgb(0x191919));return c.brush as isize
        },
        WM_DPICHANGED=>c.layout(hwnd,Some(*(lp as *const RECT))),
        WM_NCDESTROY=>{SetWindowLongPtrW(hwnd,GWLP_USERDATA,0);return 0},
        _=>return 0,
    }
    1
}
