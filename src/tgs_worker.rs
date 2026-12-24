//! Dedicated no-UI process: only pinned vector decoder, stdin/stdout protocol,
//! no TDLib, accounts, profile DB, URLs or renderer resources. The parent
//! uses a memory-limited job object and kills a hung/crashed decoder.
use crate::tgs_data::{self,Mode};
use std::{
    collections::VecDeque,
    ffi::{c_char,c_void,CString},
    fs::{File,OpenOptions},
    io::{self,Read,Write},
    os::windows::{ffi::OsStrExt,fs::{MetadataExt,OpenOptionsExt}},
    path::{Path,PathBuf},
    ptr::{null_mut},
};
use windows_sys::{core::w,Win32::{
    Security::Cryptography::{BCryptCreateHash,BCryptDestroyHash,BCryptFinishHash,BCryptHashData,BCRYPT_HASH_HANDLE,BCRYPT_SHA256_ALG_HANDLE},
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_BACKUP_SEMANTICS,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,FILE_SHARE_WRITE},
    System::LibraryLoader::{GetModuleHandleW,GetProcAddress,LoadLibraryExW,LOAD_LIBRARY_SEARCH_SYSTEM32},
}};
const DIGEST:&str=include_str!("../native/rlottie.sha256");
const SIZE:&str=include_str!("../native/rlottie.size");

struct Hash(BCRYPT_HASH_HANDLE);
impl Drop for Hash{fn drop(&mut self){unsafe{BCryptDestroyHash(self.0);}}}
pub(crate) fn hash(file:&mut File)->Option<[u8;32]>{
    let mut state=null_mut();
    unsafe{if BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE,&mut state,null_mut(),0,null_mut(),0,0)<0{return None}}
    let h=Hash(state);
    let mut b=[0u8;64*1024];
    loop{
        let n=file.read(&mut b).ok()?;if n==0{break}
        if unsafe{BCryptHashData(h.0,b.as_ptr(),n as u32,0)}<0{return None}
    }
    let mut result=[0u8;32];
    (unsafe{BCryptFinishHash(h.0,result.as_mut_ptr(),32,0)}>=0).then_some(result)
}
pub(crate) fn lock_dirs(dir:&Path)->Option<Vec<File>>{
    let mut prefix=PathBuf::new();let mut locks=Vec::new();
    for component in dir.components(){
        prefix.push(component);
        if !matches!(component,std::path::Component::Normal(_)){continue}
        let f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ|FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT|FILE_FLAG_BACKUP_SEMANTICS).open(&prefix).ok()?;
        let m=f.metadata().ok()?;
        if !m.is_dir()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0{return None}
        locks.push(f);
    }Some(locks)
}
type Lifecycle=unsafe extern "C" fn();
type Inflate=unsafe extern "C" fn(*const u8,usize,*mut u8,usize,u32)->i32;
type Create=unsafe extern "C" fn(*const c_char,*const c_char,*const c_char)->*mut c_void;
type Destroy=unsafe extern "C" fn(*mut c_void);
type Frames=unsafe extern "C" fn(*const c_void)->usize;
type Rate=unsafe extern "C" fn(*const c_void)->f64;
type Render=unsafe extern "C" fn(*mut c_void,usize,*mut u32,usize,usize,usize);
struct Api{inflate:Inflate,create:Create,destroy:Destroy,frames:Frames,rate:Rate,render:Render,shutdown:Lifecycle}
impl Drop for Api{fn drop(&mut self){unsafe{(self.shutdown)();}}}
fn load()->Option<Api>{
    let exe=std::env::current_exe().ok()?;
    let dir=exe.parent()?;let locks=lock_dirs(dir)?;
    let path=dir.join("rlottie.dll");
    let mut file=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path).ok()?;
    let m=file.metadata().ok()?;
    if !m.is_file() || m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0 || m.len()!=SIZE.trim().parse::<u64>().ok()?{return None}
    let actual=hash(&mut file)?;
    let actual=actual.iter().map(|b|format!("{b:02x}")).collect::<String>();
    if actual!=DIGEST.trim(){return None}
    let wide:Vec<_>=path.as_os_str().encode_wide().chain([0]).collect();
    unsafe{
        if !GetModuleHandleW(w!("rlottie.dll")).is_null(){return None}
        let module=LoadLibraryExW(wide.as_ptr(),null_mut(),LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null(){return None}
        macro_rules! fun{($name:literal,$ty:ty)=>{{
            let raw=GetProcAddress(module,concat!($name,"\0").as_ptr())?;
            std::mem::transmute::<unsafe extern "system" fn()->isize,$ty>(raw)
        }};}
        let init=fun!("lottie_init",Lifecycle);
        let api=Api{inflate:fun!("hadal_tgs_inflate",Inflate),create:fun!("lottie_animation_from_data",Create),
            destroy:fun!("lottie_animation_destroy",Destroy),frames:fun!("lottie_animation_get_totalframe",Frames),
            rate:fun!("lottie_animation_get_framerate",Rate),render:fun!("lottie_animation_render",Render),shutdown:fun!("lottie_shutdown",Lifecycle)};
        init();
        drop(file);drop(locks);
        // Keep module for this short-lived renderer process.
        Some(api)
    }
}
struct Model {
    compressed:Vec<u8>,ptr:*mut c_void,destroy:Destroy,frames:usize,rate:f64,
}
impl Drop for Model{fn drop(&mut self){if !self.ptr.is_null(){unsafe{(self.destroy)(self.ptr);}}}}
impl Model{
    fn new(api:&Api,compressed:Vec<u8>)->Option<Self>{
        let gzip=tgs_data::gzip(&compressed)?;
        let mut bytes=vec![0u8;gzip.size];
        if unsafe{(api.inflate)(gzip.deflate.as_ptr(),gzip.deflate.len(),bytes.as_mut_ptr(),bytes.len(),gzip.crc)}!=1{return None}
        let meta=tgs_data::validated_json(&bytes)?;
        let json=CString::new(bytes).ok()?;
        // Rlottie global model-cache disabled in build config; blank resource
        // directory plus dedicated image loader hard-disable prevents file I/O.
        let ptr=unsafe{(api.create)(json.as_ptr(),c"hadal-tgs".as_ptr(),c"".as_ptr())};
        if ptr.is_null(){return None}
        let frames=unsafe{(api.frames)(ptr)};
        let rate=unsafe{(api.rate)(ptr)};
        let visible_frames=frames.min(meta.frames); // root op is exclusive; rlottie may include one empty frame
        let model=Self{compressed,ptr,destroy:api.destroy,frames:visible_frames,rate};
        // Check real decoder metrics independently of JSON validation.
        if frames>meta.frames+1 || (rate-meta.rate).abs()>1.0 ||
            tgs_data::frame(visible_frames,rate,Mode::First,0).is_none() || visible_frames as f64/rate>6.05{return None}
        Some(model)
    }
}
pub fn run()->io::Result<()>{
    let Some(api)=load()else{return Err(io::Error::other("decoder not available"))};
    let mut input=io::stdin().lock();let mut output=io::stdout().lock();
    output.write_all(b"TGS1")?;output.flush()?;
    let mut cache:VecDeque<Model>=VecDeque::new();
    loop{
        let mut head=[0u8;11];
        if let Err(e)=input.read_exact(&mut head){return if e.kind()==io::ErrorKind::UnexpectedEof{Ok(())}else{Err(e)}}
        let size=u16::from_le_bytes(head[..2].try_into().unwrap())as usize;
        let mode=Mode::from_code(head[2]);
        let time=u32::from_le_bytes(head[3..7].try_into().unwrap());
        let len=u32::from_le_bytes(head[7..11].try_into().unwrap())as usize;
        if !(1..=tgs_data::MAX_SIDE).contains(&size)||!(18..=tgs_data::MAX_COMPRESSED).contains(&len)||mode.is_none(){
            return Err(io::Error::other("invalid decoder request"));
        }
        let mut data=vec![0u8;len];input.read_exact(&mut data)?;
        let found=cache.iter().position(|m|m.compressed==data);
        let model=if let Some(i)=found{cache.remove(i)}
            else{Model::new(&api,data)};
        let Some(model)=model else{output.write_all(&[0])?;output.flush()?;continue};
        let frame=tgs_data::frame(model.frames,model.rate,mode.unwrap(),time);
        let Some(frame)=frame else{output.write_all(&[0])?;output.flush()?;continue};
        let mut pixels=vec![0u32;size*size];
        unsafe{(api.render)(model.ptr,frame,pixels.as_mut_ptr(),size,size,size*4);}
        // Premultiplied BGRA, exact output size. Clamp malformed alpha from
        // native renderer before any parent GDI blit.
        for pixel in &mut pixels{
            let [b,g,r,a]=pixel.to_le_bytes();*pixel=u32::from_le_bytes([b.min(a),g.min(a),r.min(a),a]);
        }
        cache.push_front(model);while cache.len()>4{cache.pop_back();}
        output.write_all(&[1])?;
        // Windows x64 little-endian ARGB32 memory is BGRA byte order.
        let bytes=unsafe{std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(),size*size*4)};
        output.write_all(bytes)?;output.flush()?;
    }
}
