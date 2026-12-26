//! Animated GIF playback only in the explicitly opened media viewer.
//! Bounded preflight runs before GDI+; no GIF decoder on history paint.
use std::{io::{Read,Seek,SeekFrom},time::{Duration,Instant}};
use windows::{core::Interface,Win32::{Graphics::{Gdi::HDC,GdiPlus::*},System::Com::IStream}};
use windows_sys::Win32::UI::Shell::SHCreateMemStream;
use windows_sys::Win32::Foundation::RECT;
fn skip<R:Read+Seek>(r:&mut R,n:u64,end:u64)->Option<()>{
    let at=r.stream_position().ok()?.checked_add(n)?;
    if at>end{return None}r.seek(SeekFrom::Start(at)).ok()?;Some(())
}
fn byte<R:Read>(r:&mut R)->Option<u8>{let mut b=[0];r.read_exact(&mut b).ok()?;Some(b[0])}
fn subblocks<R:Read+Seek>(r:&mut R,end:u64,work:&mut usize)->Option<()>{
    loop{
        if *work==0{return None}
        *work-=1;let n=byte(r)?;if n==0{return Some(())}skip(r,n as u64,end)?;
    }
}
fn preflight<R:Read+Seek>(r:&mut R,end:u64)->Option<(u32,u32,u32,Option<u32>)>{
    if !(14..=16*1024*1024).contains(&end){return None}
    let mut h=[0;13];r.read_exact(&mut h).ok()?;
    if !matches!(&h[..6],b"GIF87a"|b"GIF89a"){return None}
    let w=u16::from_le_bytes([h[6],h[7]]) as u32;let hgt=u16::from_le_bytes([h[8],h[9]]) as u32;
    if !(1..=2048).contains(&w)||!(1..=2048).contains(&hgt){return None}
    if h[10]&0x80!=0{skip(r,3u64<<(1+(h[10]&7)),end)?;}
    let mut frames=0u32;let mut loops=None;let mut work=100_000;
    loop{
        if work==0{return None}
        work-=1;
        match byte(r)?{
            0x3b=>return (frames>0).then_some((w,hgt,frames,loops)),
            0x21=>{let label=byte(r)?;if label==0xff{let n=byte(r)?;let mut app=vec![0;n as usize];r.read_exact(&mut app).ok()?;if matches!(app.as_slice(),b"NETSCAPE2.0"|b"ANIMEXTS1.0"){let sz=byte(r)?;if sz==3{let mut v=[0;3];r.read_exact(&mut v).ok()?;if v[0]==1{loops=Some(u16::from_le_bytes([v[1],v[2]])as u32);}subblocks(r,end,&mut work)?;}else if sz!=0{skip(r,sz as u64,end)?;subblocks(r,end,&mut work)?;}}else{subblocks(r,end,&mut work)?;}}else{subblocks(r,end,&mut work)?;}}
            0x2c=>{
                let mut b=[0;9];r.read_exact(&mut b).ok()?;
                let x=u16::from_le_bytes([b[0],b[1]]) as u32;let y=u16::from_le_bytes([b[2],b[3]]) as u32;
                let iw=u16::from_le_bytes([b[4],b[5]]) as u32;let ih=u16::from_le_bytes([b[6],b[7]]) as u32;
                if iw==0||ih==0||x+iw>w||y+ih>hgt{return None}
                frames+=1;
                if frames>600||u64::from(w)*u64::from(hgt)*u64::from(frames)>24_000_000{return None}
                if b[8]&0x80!=0{skip(r,3u64<<(1+(b[8]&7)),end)?;}
                byte(r)?;subblocks(r,end,&mut work)?;
            }
            _=>return None,
        }
    }
}
pub fn is_gif(path:&str)->bool{
    let Some(mut f)=crate::tgs::codec::lock_local(std::path::Path::new(path),u64::MAX)else{return false};
    let mut header=[0;6];f._file.read_exact(&mut header).is_ok()&&matches!(&header,b"GIF87a"|b"GIF89a")
}
pub struct GifPlayer{
    token:usize,image:*mut GpImage,_stream:IStream,width:u32,height:u32,frames:u32,at:u32,delays:Vec<u32>,playing:bool,next:Instant,loops:Option<u32>,completed:u32,finished:bool,
}
impl GifPlayer{
    pub unsafe fn open(path:&str,playing:bool)->Result<Self,String>{
        let mut guard=crate::tgs::codec::lock_local(std::path::Path::new(path),16*1024*1024).ok_or("GIF недоступен или превышает лимит.")?;
        let mut bytes=Vec::new();(&mut guard._file).take(16*1024*1024+1).read_to_end(&mut bytes).map_err(|_|"GIF недоступен.")?;
        let (width,height,frames,loops)=preflight(&mut std::io::Cursor::new(&bytes),bytes.len()as u64).ok_or("GIF слишком большой или повреждён.")?;
        let raw=SHCreateMemStream(bytes.as_ptr(),bytes.len()as u32);if raw.is_null(){return Err("Не удалось открыть поток GIF.".into())}
        let stream=IStream::from_raw(raw);
        let mut token=0usize;
        let params=GdiplusStartupInput{GdiplusVersion:1,SuppressExternalCodecs:true.into(),..Default::default()};
        if GdiplusStartup(&mut token,&params,std::ptr::null_mut())!=Ok{return Err("Windows не запустила GIF-декодер.".into())}
        let mut gif=Self{token,image:std::ptr::null_mut(),_stream:stream,width,height,frames,at:0,delays:vec![100;frames as usize],playing:playing&&frames>1,next:Instant::now(),loops,completed:0,finished:false};
        if GdipLoadImageFromStream(&gif._stream,&mut gif.image)!=Ok||gif.image.is_null(){return Err("Windows не открыла GIF.".into())}
        let mut n=0;
        if GdipImageGetFrameCount(gif.image,&FrameDimensionTime,&mut n)!=Ok||n!=frames{return Err("Неподдерживаемая структура GIF.".into())}
        let mut len=0u32;
        if GdipGetPropertyItemSize(gif.image,PropertyTagFrameDelay,&mut len)==Ok&&(std::mem::size_of::<PropertyItem>() as u32..=16384).contains(&len){
            let mut storage=vec![0usize;(len as usize).div_ceil(std::mem::size_of::<usize>())];
            let item=storage.as_mut_ptr().cast::<PropertyItem>();
            if GdipGetPropertyItem(gif.image,PropertyTagFrameDelay,len,item)==Ok{
                let b=&*item;let start=storage.as_ptr() as usize;let end=start+len as usize;let ptr=b.value as usize;
                if b.r#type==4&&ptr>=start&&ptr.checked_add(b.length as usize).is_some_and(|last|last<=end){
                    let data=std::slice::from_raw_parts(b.value.cast::<u8>(),b.length as usize);
                    for (dst,word) in gif.delays.iter_mut().zip(data.chunks_exact(4)){
                        *dst=u32::from_le_bytes(word.try_into().unwrap()).saturating_mul(10).clamp(20,30000);
                    }
                }
            }
        }
        gif.next=Instant::now()+Duration::from_millis(gif.delays[0] as u64);
        std::result::Result::Ok(gif)
    }
    pub fn playing(&self)->bool{self.playing}
    pub(crate) fn frames(&self)->(u32,u32){(self.at,self.frames)}
    pub(crate) fn delay(&self)->u32 {
        self.next.saturating_duration_since(Instant::now()).as_millis().clamp(10,30_000) as u32
    }
    pub(crate) fn seek(&mut self,position:u32)->bool{
        let frame=position.min(self.frames-1);
        if unsafe{GdipImageSelectActiveFrame(self.image,&FrameDimensionTime,frame)}!=Ok{return false}
        self.finished=false;
        self.completed=0;
        self.at=frame;
        self.next=Instant::now()+Duration::from_millis(self.delays[frame as usize] as u64);
        true
    }
    pub fn toggle(&mut self){if self.frames<=1{return}if self.finished{if unsafe{GdipImageSelectActiveFrame(self.image,&FrameDimensionTime,0)}!=Ok{return}self.at=0;self.completed=0;self.finished=false;}self.playing=!self.playing;self.next=Instant::now()+Duration::from_millis(self.delays[self.at as usize] as u64);}
    pub unsafe fn tick(&mut self)->bool{
        if !self.playing||self.frames<=1||Instant::now()<self.next{return false}
        let next=(self.at+1)%self.frames;if next==0{self.completed=self.completed.saturating_add(1);if self.loops.is_none()||self.loops.is_some_and(|n|n!=0&&self.completed>n){self.playing=false;self.finished=true;return true}}
        if GdipImageSelectActiveFrame(self.image,&FrameDimensionTime,next)!=Ok{self.playing=false;return false}
        self.at=next;self.next=Instant::now()+Duration::from_millis(self.delays[next as usize] as u64);true
    }
    pub unsafe fn draw(&self,dc:windows_sys::Win32::Graphics::Gdi::HDC,r:RECT)->bool{
        let mut g=std::ptr::null_mut();
        if GdipCreateFromHDC(HDC(dc.cast()),&mut g)!=Ok||g.is_null(){return false}
        if (r.right-r.left)>self.width as i32*2 || (r.bottom-r.top)>self.height as i32*2{
            // Tiny animations are pixel art. Sampling at pixel centres keeps
            // GDI+ from blending the outermost pixels with transparent black.
            GdipSetInterpolationMode(g,InterpolationModeNearestNeighbor);
            GdipSetPixelOffsetMode(g,PixelOffsetModeHalf);
        }
        let result=GdipDrawImageRectI(g,self.image,r.left,r.top,r.right-r.left,r.bottom-r.top)==Ok;
        GdipDeleteGraphics(g);result
    }
}
impl Drop for GifPlayer{
    fn drop(&mut self){unsafe{
        if !self.image.is_null(){GdipDisposeImage(self.image);}
        if self.token!=0{GdiplusShutdown(self.token);}
    }}
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn rejects_truncated_and_oversized_gif(){
        let mut b=std::io::Cursor::new(b"GIF89a\xff\xff\xff\xff\x00\x00\x00\x3b");
        assert!(preflight(&mut b,14).is_none());
    }
}
/// Secret attachment dimensional preflight: validate local GIF structure
/// without creating a thumbnail or temporary copy. Delay metadata is taken
/// from the GDI+ image used by the same native player.
pub(crate) unsafe fn attachment_info(path:&str)->Option<crate::media_input::Info>{
    let gif=GifPlayer::open(path,false).ok()?;let (width,height)=(gif.width,gif.height);let millis:u64=gif.delays.iter().map(|x|u64::from(*x)).sum();let seconds=millis.div_ceil(1000).min(86400)as i32;
    Some(crate::media_input::Info{width:width as i32,height:height as i32,duration:seconds,h264:false,..Default::default()})
}
#[cfg(test)]mod loop_tests{use super::*;#[test]fn gif_application_extension_and_truncation(){let mut b=b"GIF89a\x01\x00\x01\x00\x00\x00\x00\x21\xff\x0bNETSCAPE2.0\x03\x01\x02\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b".to_vec();assert_eq!(preflight(&mut std::io::Cursor::new(&b),b.len()as u64),Some((1,1,1,Some(2))));b.pop();assert!(preflight(&mut std::io::Cursor::new(&b),b.len()as u64).is_none());}}
