//! Animated GIF playback only in the explicitly opened media viewer.
//! Bounded preflight runs before GDI+; no GIF decoder on history paint.
use std::{io::{Read,Seek,SeekFrom},time::{Duration,Instant}};
use windows::{core::HSTRING,Win32::Graphics::{Gdi::HDC,GdiPlus::*}};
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
fn preflight<R:Read+Seek>(r:&mut R,end:u64)->Option<(u32,u32,u32)>{
    if !(14..=16*1024*1024).contains(&end){return None}
    let mut h=[0;13];r.read_exact(&mut h).ok()?;
    if !matches!(&h[..6],b"GIF87a"|b"GIF89a"){return None}
    let w=u16::from_le_bytes([h[6],h[7]]) as u32;let hgt=u16::from_le_bytes([h[8],h[9]]) as u32;
    if !(1..=2048).contains(&w)||!(1..=2048).contains(&hgt){return None}
    if h[10]&0x80!=0{skip(r,3u64<<(1+(h[10]&7)),end)?;}
    let mut frames=0u32;let mut work=100_000;
    loop{
        if work==0{return None}
        work-=1;
        match byte(r)?{
            0x3b=>return (frames>0).then_some((w,hgt,frames)),
            0x21=>{byte(r)?;subblocks(r,end,&mut work)?;}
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
    let std::result::Result::Ok(mut f)=std::fs::File::open(path)else{return false};
    let mut header=[0;6];f.read_exact(&mut header).is_ok()&&matches!(&header,b"GIF87a"|b"GIF89a")
}
pub struct GifPlayer{
    token:usize,image:*mut GpImage,frames:u32,at:u32,delays:Vec<u32>,playing:bool,next:Instant,
}
impl GifPlayer{
    pub unsafe fn open(path:&str,playing:bool)->Result<Self,String>{
        let p=std::path::Path::new(path);
        if path.starts_with(r"\\")||path.starts_with("//")||!p.is_absolute()||p.is_symlink(){return Err("Недопустимый GIF.".into())}
        let mut f=std::fs::File::open(p).map_err(|_|"GIF недоступен.")?;
        let size=f.metadata().map_err(|_|"GIF недоступен.")?.len();
        let (_,_,frames)=preflight(&mut f,size).ok_or("GIF слишком большой или повреждён.")?;
        drop(f);
        let mut token=0usize;
        let params=GdiplusStartupInput{GdiplusVersion:1,SuppressExternalCodecs:true.into(),..Default::default()};
        if GdiplusStartup(&mut token,&params,std::ptr::null_mut())!=Ok{return Err("Windows не запустила GIF-декодер.".into())}
        let mut gif=Self{token,image:std::ptr::null_mut(),frames,at:0,delays:vec![100;frames as usize],playing,next:Instant::now()};
        if GdipLoadImageFromFile(&HSTRING::from(path),&mut gif.image)!=Ok||gif.image.is_null(){return Err("Windows не открыла GIF.".into())}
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
    pub fn toggle(&mut self){self.playing=!self.playing;self.next=Instant::now()+Duration::from_millis(self.delays[self.at as usize] as u64);}
    pub unsafe fn tick(&mut self)->bool{
        if !self.playing||self.frames<=1||Instant::now()<self.next{return false}
        let next=(self.at+1)%self.frames;
        if GdipImageSelectActiveFrame(self.image,&FrameDimensionTime,next)!=Ok{self.playing=false;return false}
        self.at=next;self.next=Instant::now()+Duration::from_millis(self.delays[next as usize] as u64);true
    }
    pub unsafe fn draw(&self,dc:windows_sys::Win32::Graphics::Gdi::HDC,r:RECT)->bool{
        let mut g=std::ptr::null_mut();
        if GdipCreateFromHDC(HDC(dc.cast()),&mut g)!=Ok||g.is_null(){return false}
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
    let mut f=std::fs::File::open(path).ok()?;let len=f.metadata().ok()?.len();let (width,height,_)=preflight(&mut f,len)?;drop(f);
    let gif=GifPlayer::open(path,false).ok()?;let millis:u64=gif.delays.iter().map(|x|u64::from(*x)).sum();let seconds=millis.div_ceil(1000).min(86400)as i32;
    Some(crate::media_input::Info{width:width as i32,height:height as i32,duration:seconds,h264:false})
}
