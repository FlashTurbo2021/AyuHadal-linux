//! An accepted durable write cannot safely be abandoned: a late disk write
//! could otherwise contradict the caller's rollback. Wait visibly with a
//! responsive native status window, no unrelated app commands or Telegram
//! events dispatched during the transaction.
use super::*;
use std::time::{Duration,Instant};
unsafe extern "system" fn status_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
 match msg{
   WM_ERASEBKGND=>1,
   WM_NCHITTEST=>HTTRANSPARENT as LRESULT,
   WM_PAINT=>{let mut ps:PAINTSTRUCT=zeroed();let dc=BeginPaint(hwnd,&mut ps);let mut rect:RECT=zeroed();GetClientRect(hwnd,&mut rect);let t=view::theme();let brush=GetStockObject(DC_BRUSH);SetDCBrushColor(dc,gdi::rgb(t.base));FillRect(dc,&rect,brush);let pad=scale(14,GetDpiForWindow(hwnd).max(96)as i32);rect.left+=pad;rect.right-=pad;rect.top+=pad;rect.bottom-=pad;SetBkMode(dc,TRANSPARENT as i32);SetTextColor(dc,gdi::rgb(t.ink));let font=GetStockObject(DEFAULT_GUI_FONT);let old=SelectObject(dc,font);let mut text=[0u16;512];let len=GetWindowTextW(hwnd,text.as_mut_ptr(),text.len()as i32);DrawTextW(dc,text.as_ptr(),len,&mut rect,DT_CENTER|DT_WORDBREAK|DT_NOPREFIX);SelectObject(dc,old);EndPaint(hwnd,&ps);0},
   _=>DefWindowProcW(hwnd,msg,wp,lp)
 }
}
struct StatusWindow{h:HWND}
impl StatusWindow{
 unsafe fn show(owner:HWND)->Option<Self>{
  let mut r:RECT=zeroed();if GetWindowRect(owner,&mut r)==0{return None}
  let dpi=GetDpiForWindow(owner).max(96)as i32;let width=scale(480,dpi);let height=scale(106,dpi);
  let instance=GetModuleHandleW(null());let class=WNDCLASSW{lpfnWndProc:Some(status_proc),hInstance:instance,lpszClassName:w!("HadalSaveStatus"),hCursor:LoadCursorW(null_mut(),IDC_ARROW),..zeroed()};if RegisterClassW(&class)==0&&GetLastError()!=ERROR_CLASS_ALREADY_EXISTS{return None}
  let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,w!("HadalSaveStatus"),w!("Сохраняю локальные данные…"),WS_POPUP|WS_BORDER,(r.left+r.right-width)/2,(r.top+r.bottom-height)/2,width,height,owner,null_mut(),instance,null());if hwnd.is_null(){return None}
  // It is an informational native control, not an interactive confirmation.
  ShowWindow(hwnd,SW_SHOWNOACTIVATE);UpdateWindow(hwnd);Some(Self{h:hwnd})
 }
 unsafe fn paint(&mut self,elapsed:u64){if IsWindow(self.h)==0{return}let message=if elapsed>=5{format!("Сохранение локальных данных · {elapsed} с.\r\nДиск отвечает медленно. Ожидаю завершения принятой записи,\r\nчтобы не потерять черновики или не восстановить удалённые данные.")}else{format!("Сохранение локальных данных · {elapsed} с.\r\nОжидаю подтверждения записи на диск.")};SetWindowTextW(self.h,accounts::wide(&message).as_ptr());InvalidateRect(self.h,null(),0);UpdateWindow(self.h);}
}
impl Drop for StatusWindow{fn drop(&mut self){unsafe{if IsWindow(self.h)!=0{DestroyWindow(self.h);}}}}
impl App{
 pub(crate) unsafe fn wait_durable_checkpoint(&self,mut ticket:crate::resume_writer::Ticket)->Result<(),String>{
  // Fast path: no window or pixel churn when a small save already completed.
  if let Some(result)=ticket.poll(){return result}
  let started=Instant::now();while started.elapsed()<Duration::from_millis(24){if let Some(result)=ticket.poll(){return result}std::thread::sleep(Duration::from_millis(2));}let old_busy=self.busy.replace(true);let old_waiting=self.saving_ui.replace(true);
  let active=GetActiveWindow();let mut disabled=vec![];for hwnd in [self.hwnd,active]{if !hwnd.is_null()&&IsWindow(hwnd)!=0&&IsWindowEnabled(hwnd)!=0&&!disabled.contains(&hwnd){EnableWindow(hwnd,0);disabled.push(hwnd)}}
  let mut surface=None;let mut surface_attempted=false;let mut shown_second=u64::MAX;let was_visible=IsWindowVisible(self.hwnd)!=0;let mut hidden_for_lock=false;
  let result=loop{
   if let Some(result)=ticket.poll(){break result}
   let elapsed=started.elapsed();
   #[cfg(test)]let may_show=!crate::check::headless_popup_guard();
   #[cfg(not(test))]let may_show=true;
   if may_show&&elapsed>=Duration::from_millis(180)&&!surface_attempted&&!self.locked.get()&&IsWindowVisible(self.hwnd)!=0&&IsIconic(self.hwnd)==0{surface_attempted=true;surface=StatusWindow::show(self.hwnd)}
   if let Some(w)=&mut surface{if elapsed.as_secs()!=shown_second{shown_second=elapsed.as_secs();w.paint(shown_second)}}
   // Do not call main paint while an invoking UI action may retain a borrow.
   // Preserve the last frame; it is invalidated as soon as the save finishes.
   let mut msg:MSG=zeroed();while PeekMessageW(&mut msg,self.hwnd,WM_PAINT,WM_PAINT,PM_REMOVE)!=0{if msg.message==WM_QUIT{PostQuitMessage(msg.wParam as i32);break}ValidateRect(msg.hwnd,null());}
   if let Some(w)=surface.as_ref().filter(|w|IsWindow(w.h)!=0){while PeekMessageW(&mut msg,w.h,0,0,PM_REMOVE)!=0{if msg.message==WM_QUIT{PostQuitMessage(msg.wParam as i32);break}TranslateMessage(&msg);DispatchMessageW(&msg);}}
   // A local/OS privacy lock must still stop calls, close sensitive views and
   // hide previews promptly, even if an antivirus delays disk I/O.
   while PeekMessageW(&mut msg,self.hwnd,privacy::SESSION_CHANGE,privacy::SESSION_CHANGE,PM_REMOVE)!=0{if msg.message==WM_QUIT{PostQuitMessage(msg.wParam as i32);break}DispatchMessageW(&msg);}
   if was_visible&&!hidden_for_lock&&(self.locked.get()||self.banner.session_locked.get()){ShowWindow(self.hwnd,SW_HIDE);hidden_for_lock=true;drop(surface.take());}
   std::thread::sleep(Duration::from_millis(15));
  };
  drop(surface);self.saving_ui.set(old_waiting);self.busy.set(old_busy||self.locked.get());for hwnd in disabled{if IsWindow(hwnd)!=0{EnableWindow(hwnd,1);}}if hidden_for_lock&&IsWindow(self.hwnd)!=0{ShowWindow(self.hwnd,SW_SHOWNOACTIVATE);}InvalidateRect(self.hwnd,null(),0);result
 }
}
