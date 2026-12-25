//! Explicit Windows Graphics Capture. Never falls back to another source;
//! Windows compositor honors display-affinity exclusion and uses its native
//! capture indicator. The selected handle is tied to its owner or monitor ID.
use std::{sync::{Arc,atomic::{AtomicBool,Ordering}},time::{Instant,Duration}};
use windows::{core::Interface, Graphics::{Capture::{GraphicsCaptureItem,GraphicsCaptureSession,Direct3D11CaptureFramePool},DirectX::{DirectXPixelFormat,Direct3D11::IDirect3DDevice},SizeInt32},Win32::{Foundation::{HWND as WHWND, HMODULE},Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE,Direct3D11::*,Dxgi::{IDXGIDevice,Common::*},Gdi::HMONITOR as WHMONITOR},System::WinRT::{self,Graphics::Capture::IGraphicsCaptureItemInterop,Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice,IDirect3DDxgiInterfaceAccess}}}};
use windows_sys::Win32::{Foundation::{HWND,RECT,BOOL,LPARAM},Graphics::{Gdi::*,Dwm::{DwmGetWindowAttribute,DWMWA_CLOAKED}},System::Threading::GetCurrentProcessId,UI::WindowsAndMessaging::*};
#[path="calls_capture_data.rs"] mod data;
pub use data::{WIDTH,HEIGHT,FPS};
const ERR:&str="Windows Graphics Capture: не удалось захватывать выбранный источник.";
#[derive(Clone,Debug,PartialEq,Eq)]
pub enum Source{Window{handle:usize,pid:u32,title:String},Monitor{handle:usize,name:String}}
impl Source{
 pub fn label(&self)->String{match self{Self::Window{title,..}=>format!("Окно · {title}"),Self::Monitor{name,..}=>format!("Монитор · {name}")}}
 pub fn valid_for_open(&self)->bool{if !self.valid(){return false}if let Self::Window{handle,title,..}=self{unsafe{let mut buf=[0u16;256];let n=GetWindowTextW(*handle as HWND,buf.as_mut_ptr(),buf.len()as i32);return n>0&&crate::notice_data::safe_text(&String::from_utf16_lossy(&buf[..n as usize]),80)==*title}}true}
 pub fn monitor(&self)->bool{matches!(self,Self::Monitor{..})}
 pub fn valid(&self)->bool{unsafe{match self{
  Self::Window{handle,pid,..}=>{let h=*handle as HWND;let mut current=0;GetWindowThreadProcessId(h,&mut current);let mut affinity=0;current==*pid&&current!=0&&current!=GetCurrentProcessId()&&IsWindow(h)!=0&&IsWindowVisible(h)!=0&&IsIconic(h)==0&&!(GetWindowDisplayAffinity(h,&mut affinity)!=0&&affinity!=0)},
  Self::Monitor{handle,name}=>monitor_name(*handle)==Some(name.clone())
 }}}
}
unsafe fn monitor_name(handle:usize)->Option<String>{let mut m:MONITORINFOEXW=std::mem::zeroed();m.monitorInfo.cbSize=std::mem::size_of::<MONITORINFOEXW>()as u32;if GetMonitorInfoW(handle as HMONITOR,&mut m.monitorInfo)==0{return None}let size=m.szDevice.iter().position(|v|*v==0).unwrap_or(m.szDevice.len());if size==0{return None}Some(String::from_utf16_lossy(&m.szDevice[..size]))}
unsafe extern "system" fn windows_list(h:HWND,lp:LPARAM)->BOOL{
 let rows=&mut*(lp as *mut Vec<Source>);if rows.len()>=128{return 0}
 let mut pid=0;GetWindowThreadProcessId(h,&mut pid);let mut cloaked=0u32;let _=DwmGetWindowAttribute(h,DWMWA_CLOAKED as u32,(&mut cloaked as *mut u32).cast(),4);if pid==0||pid==GetCurrentProcessId()||IsWindowVisible(h)==0||IsIconic(h)!=0||cloaked!=0{return 1}
 let mut text=[0u16;256];let n=GetWindowTextW(h,text.as_mut_ptr(),text.len()as i32);if n<=0{return 1}
 let source=Source::Window{handle:h as usize,pid,title:crate::notice_data::safe_text(&String::from_utf16_lossy(&text[..n as usize]),80)};
 if source.valid(){rows.push(source)}1
}
unsafe extern "system" fn monitors_list(h:HMONITOR,_:HDC,_:*mut RECT,lp:LPARAM)->BOOL{let rows=&mut*(lp as *mut Vec<Source>);if rows.len()>=32{return 0}if let Some(name)=monitor_name(h as usize){rows.push(Source::Monitor{handle:h as usize,name})}1}
pub fn catalog()->Vec<Source>{unsafe{let mut rows=Vec::new();EnumDisplayMonitors(std::ptr::null_mut(),std::ptr::null(),Some(monitors_list),(&mut rows as *mut Vec<Source>)as isize);EnumWindows(Some(windows_list),(&mut rows as *mut Vec<Source>)as isize);rows}}
// Monitor sharing must not transmit Hadal's main window, even while the
// selected chat changes. Protect the current set of process windows first;
// all protected/secret viewers already enforce exclusion at creation.
#[derive(Default)]pub struct PrivacyGuard{rows:Vec<(HWND,u32)>}
unsafe extern "system" fn own_windows(h:HWND,lp:LPARAM)->BOOL{let mut pid=0;GetWindowThreadProcessId(h,&mut pid);if pid==GetCurrentProcessId(){(&mut*(lp as *mut Vec<HWND>)).push(h)}1}
fn privacy_ok()->bool{unsafe{let mut rows=Vec::new();if EnumWindows(Some(own_windows),(&mut rows as *mut Vec<HWND>)as isize)==0{return false}rows.into_iter().filter(|h|IsWindowVisible(*h)!=0).all(|h|{let mut affinity=0;GetWindowDisplayAffinity(h,&mut affinity)!=0&&affinity==WDA_EXCLUDEFROMCAPTURE})}}
impl PrivacyGuard{
 pub fn new()->Result<Self,&'static str>{let mut g=Self::default();g.refresh()?;Ok(g)}
 pub fn refresh(&mut self)->Result<(),&'static str>{unsafe{let mut windows=Vec::new();if EnumWindows(Some(own_windows),(&mut windows as *mut Vec<HWND>)as isize)==0{return Err(ERR)}for h in windows{let mut current=0;if GetWindowDisplayAffinity(h,&mut current)==0{if IsWindowVisible(h)!=0{return Err(ERR)}else{continue}}if GetPropW(h,windows_sys::core::w!("HadalShareAffinity")) .is_null(){if SetPropW(h,windows_sys::core::w!("HadalShareAffinity"),1usize as _)==0{return Err(ERR)}self.rows.retain(|(old,_)|*old!=h);self.rows.push((h,current));}if current!=WDA_EXCLUDEFROMCAPTURE&&(SetWindowDisplayAffinity(h,WDA_EXCLUDEFROMCAPTURE)==0||GetWindowDisplayAffinity(h,&mut current)==0||current!=WDA_EXCLUDEFROMCAPTURE){if IsWindowVisible(h)!=0{return Err(ERR)}}}Ok(())}}
}
impl Drop for PrivacyGuard{fn drop(&mut self){unsafe{for &(h,old) in &self.rows{let mut pid=0;GetWindowThreadProcessId(h,&mut pid);let mut current=0;if pid==GetCurrentProcessId()&&!RemovePropW(h,windows_sys::core::w!("HadalShareAffinity")).is_null()&&GetWindowDisplayAffinity(h,&mut current)!=0&&current==WDA_EXCLUDEFROMCAPTURE&&old!=current{let _=SetWindowDisplayAffinity(h,old);}}}}}
struct Apartment;
impl Drop for Apartment{fn drop(&mut self){unsafe{WinRT::RoUninitialize();}}}
pub struct Capture{source:Source,stop:Arc<AtomicBool>,item:GraphicsCaptureItem,closed:windows::Foundation::EventRegistrationToken,session:GraphicsCaptureSession,pool:Direct3D11CaptureFramePool,device:ID3D11Device,context:ID3D11DeviceContext,rt:IDirect3DDevice,size:SizeInt32,staging:Option<(u32,u32,ID3D11Texture2D)>,last:Instant,output:Vec<u8>,_apartment:Apartment}
fn size_valid(s:SizeInt32)->bool{s.Width>0&&s.Height>0&&s.Width<=8192&&s.Height<=8192&&(s.Width as u64)*(s.Height as u64)<=32*1024*1024}
impl Capture{
 pub fn open(source:Source,stop:Arc<AtomicBool>)->Result<Self,&'static str>{unsafe{
 if stop.load(Ordering::Acquire)||!source.valid_for_open(){return Err(ERR)}WinRT::RoInitialize(WinRT::RO_INIT_MULTITHREADED).map_err(|_|ERR)?;let apartment=Apartment;
 if !GraphicsCaptureSession::IsSupported().unwrap_or(false){return Err("Windows не поддерживает Graphics Capture.")}
 let interop=windows::core::factory::<GraphicsCaptureItem,IGraphicsCaptureItemInterop>().map_err(|_|ERR)?;
 let item:GraphicsCaptureItem=match &source{Source::Window{handle,..}=>interop.CreateForWindow(WHWND(*handle as *mut _)),Source::Monitor{handle,..}=>interop.CreateForMonitor(WHMONITOR(*handle as *mut _))}.map_err(|_|ERR)?;
 let size=item.Size().map_err(|_|ERR)?;if !size_valid(size){return Err(ERR)}
 let mut dev=None;let mut ctx=None;D3D11CreateDevice(None::<&windows::Win32::Graphics::Dxgi::IDXGIAdapter>,D3D_DRIVER_TYPE_HARDWARE,HMODULE::default(),D3D11_CREATE_DEVICE_BGRA_SUPPORT,None,D3D11_SDK_VERSION,Some(&mut dev),None,Some(&mut ctx)).map_err(|_|ERR)?;
 let device=dev.ok_or(ERR)?;let context=ctx.ok_or(ERR)?;let dxgi:IDXGIDevice=device.cast().map_err(|_|ERR)?;let rt:IDirect3DDevice=CreateDirect3D11DeviceFromDXGIDevice(&dxgi).and_then(|d|d.cast()).map_err(|_|ERR)?;
 let pool=Direct3D11CaptureFramePool::CreateFreeThreaded(&rt,DirectXPixelFormat::B8G8R8A8UIntNormalized,2,size).map_err(|_|ERR)?;let session=pool.CreateCaptureSession(&item).map_err(|_|ERR)?;if stop.load(Ordering::Acquire)||!source.valid_for_open(){return Err(ERR)}let cancel=stop.clone();let closed=item.Closed(&windows::Foundation::TypedEventHandler::<GraphicsCaptureItem,windows::core::IInspectable>::new(move|_,_|{cancel.store(true,Ordering::Release);Ok(())})).map_err(|_|ERR)?;if let Err(_)=session.StartCapture(){let _=item.RemoveClosed(closed);return Err(ERR)}
 Ok(Self{source,stop,item,closed,session,pool,device,context,rt,size,staging:None,last:Instant::now()-Duration::from_secs(1),output:Vec::new(),_apartment:apartment})
 }}
 pub fn frame(&mut self)->Result<Option<(i64,&[u8])>,&'static str>{unsafe{
 if self.stop.load(Ordering::Acquire)||!self.source.valid()||self.source.monitor()&&!privacy_ok(){return Err(ERR)}
 if self.last.elapsed()<Duration::from_millis(1000/u64::from(FPS)){return Ok(None)}
 let Ok(frame)=self.pool.TryGetNextFrame()else{return Ok(None)};self.last=Instant::now();let timestamp=frame.SystemRelativeTime().map(|t|t.Duration/10_000).unwrap_or_else(|_|windows_sys::Win32::System::SystemInformation::GetTickCount64()as i64);let size=frame.ContentSize().map_err(|_|ERR)?;if !size_valid(size){let _=frame.Close();return Err(ERR)}
 if self.size!=size{let _=frame.Close();drop(frame);self.pool.Recreate(&self.rt,DirectXPixelFormat::B8G8R8A8UIntNormalized,2,size).map_err(|_|ERR)?;self.size=size;self.staging=None;return Ok(None)}
 let tex:ID3D11Texture2D=frame.Surface().and_then(|s|s.cast::<IDirect3DDxgiInterfaceAccess>()).and_then(|s|s.GetInterface()).map_err(|_|ERR)?;
 let mut d=D3D11_TEXTURE2D_DESC::default();tex.GetDesc(&mut d);if d.Width<size.Width as u32||d.Height<size.Height as u32||d.Format!=DXGI_FORMAT_B8G8R8A8_UNORM{return Err(ERR)}
 if self.staging.as_ref().is_none_or(|(w,h,_)|*w!=d.Width||*h!=d.Height){d.BindFlags=0;d.MiscFlags=0;d.CPUAccessFlags=D3D11_CPU_ACCESS_READ.0 as u32;d.Usage=D3D11_USAGE_STAGING;let mut t=None;self.device.CreateTexture2D(&d,None,Some(&mut t)).map_err(|_|ERR)?;self.staging=Some((d.Width,d.Height,t.ok_or(ERR)?));}
 let staging=&self.staging.as_ref().ok_or(ERR)?.2;self.context.CopyResource(staging,&tex);let mut mapped=D3D11_MAPPED_SUBRESOURCE::default();self.context.Map(staging,0,D3D11_MAP_READ,0,Some(&mut mapped)).map_err(|_|ERR)?;
 let len=(mapped.RowPitch as usize).checked_mul(size.Height as usize).filter(|n|*n<=256*1024*1024);
 let valid=!mapped.pData.is_null()&&len.is_some_and(|n|data::i420(std::slice::from_raw_parts(mapped.pData.cast::<u8>(),n),mapped.RowPitch as usize,size.Width as usize,size.Height as usize,&mut self.output));
 self.context.Unmap(staging,0);let _=frame.Close();
 if !valid||self.stop.load(Ordering::Acquire)||!self.source.valid()||self.source.monitor()&&!privacy_ok(){return Err(ERR)}Ok(Some((timestamp,&self.output)))
 }}
}
impl Drop for Capture{fn drop(&mut self){let _=self.item.RemoveClosed(self.closed);let _=self.session.Close();let _=self.pool.Close();for b in &mut self.output{unsafe{std::ptr::write_volatile(b,0)}}}}
#[cfg(test)]mod tests{use super::*;#[test]fn dimensions_limit(){assert!(!size_valid(SizeInt32{Width:9000,Height:9000}));assert!(!size_valid(SizeInt32{Width:0,Height:720}));assert!(size_valid(SizeInt32{Width:1920,Height:1080}));}}
