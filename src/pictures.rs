//! Local TDLib thumbnails. Window painting never performs disk I/O or waits for WIC.
use std::{
    collections::VecDeque,
    ffi::c_void,
    fs::OpenOptions,
    io::Read,
    mem::{size_of, zeroed},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{sync_channel, Receiver},
        Arc, Mutex, Condvar,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::{GlobalFree, HWND, RECT},
        Graphics::Gdi::*,
        Storage::FileSystem::*,
        System::{DataExchange::*, Memory::*},
        UI::{Shell::SHCreateMemStream, WindowsAndMessaging::PostMessageW},
    },
};

pub const READY: u32 = 0x8000 + 140;
mod viewer;
pub(crate) use viewer::{GalleryImage, PhotoError};
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_PIXELS: u32 = 16 * 1024 * 1024;
const MAX_COPY: u32 = 8 * 1024 * 1024;
const CACHE_BYTES: usize = 12 * 1024 * 1024;
const ARCHIVE_CACHE_BYTES:usize=24*1024*1024;
const MAX_QUEUE: usize = 24;
const MAX_ITEMS: usize = 144;

struct Pixels {
    w: u32,
    h: u32,
    bgra: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Image(i32),
    /// Album thumbnails fill the assigned tile without distortion.
    Tile(i32),
    Avatar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    size: (u32, u32),
    shape: Shape,
}

fn fit_inside((w, h): (u32, u32), (bw, bh): (u32, u32)) -> (u32, u32) {
    // Both the codec and GDI bounds are checked before reaching this point.
    if w * bh >= h * bw {
        (bw, ((bw * h + w / 2) / w).max(1))
    } else {
        (((bh * w + h / 2) / h).max(1), bh)
    }
}

// Reject UNC paths, streams, DOS devices, relative paths and reparse points
// (including cloud placeholders). Do not ask a codec to resolve a filename.
pub(crate) fn local_name(path: &str) -> Option<String> {
    if path.len() > 8192 || path.contains('\0') {
        return None;
    }
    let path = path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .replace('/', "\\");
    let b = path.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" {
        return None;
    }
    for part in path[3..].split('\\') {
        if part.is_empty() || part.ends_with(['.', ' ']) || part.contains([':', '*', '?']) {
            return None;
        }
        let name = part.split('.').next()?.trim().to_ascii_uppercase();
        if matches!(
            name.as_str(),
            "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
        ) || (name.starts_with("COM") || name.starts_with("LPT"))
            && matches!(
                &name[3..],
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        {
            return None;
        }
    }
    Some(path)
}

fn local_bytes(path: &str) -> Option<Vec<u8>> { local_bytes_bounded(path,MAX_FILE) }
pub(crate) fn local_bytes_bounded(path: &str,max:u64) -> Option<Vec<u8>> {
    let path = local_name(path)?;
    let root = [path.as_bytes()[0] as u16, 58, 92, 0];
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 3 | 6) {
        return None;
    }
    let mut full = std::path::PathBuf::from(format!(r"\\?\{}", &path[..3]));
    for part in path[3..].split('\\') {
        full.push(part);
        let p: Vec<_> = full.to_str()?.encode_utf16().chain([0]).collect();
        let attr = unsafe { GetFileAttributesW(p.as_ptr()) };
        if attr & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE | FILE_ATTRIBUTE_OFFLINE)
            != 0
        {
            return None;
        }
    }
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&full)
        .ok()?;
    let h = file.as_raw_handle();
    let mut resolved = vec![0u16; full.as_os_str().len() + 8];
    let n = unsafe { GetFinalPathNameByHandleW(h, resolved.as_mut_ptr(), resolved.len() as u32, 0) }
        as usize;
    if n == 0
        || n >= resolved.len()
        || unsafe { GetFileType(h) } != FILE_TYPE_DISK
        || !String::from_utf16(&resolved[..n])
            .ok()?
            .eq_ignore_ascii_case(full.to_str()?)
    {
        return None;
    }
    let len = file.metadata().ok()?.len();
    if !(16..=max.min(MAX_FILE)).contains(&len) {
        return None;
    }
    let mut data = vec![0; len as usize];
    file.read_exact(&mut data).ok()?;
    Some(data)
}

// Minimal WIC ABI from wincodec.h. Each pointer owns one COM reference and
// stays on its current COM apartment thread. Only built-in bitmap codecs are accepted.
mod wic {
    use super::*;
    type Raw = *mut c_void;
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: Raw, flags: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            class: *const GUID,
            outer: Raw,
            context: u32,
            iid: *const GUID,
            out: *mut Raw,
        ) -> i32;
    }
    struct Apartment(bool);
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 { unsafe { CoUninitialize() } }
        }
    }
    struct Object(Raw);
    impl Object {
        unsafe fn slot<T: Copy>(&self, i: usize) -> T {
            let vtable = *self.0.cast::<*const Raw>();
            std::mem::transmute_copy(&*vtable.add(i))
        }
        fn make(f: impl FnOnce(*mut Raw) -> i32) -> Option<Self> {
            let mut out = null_mut();
            if f(&mut out) < 0 || out.is_null() {
                return None;
            }
            Some(Self(out))
        }
        unsafe fn instance(class: u128, iid: u128) -> Option<Self> {
            Self::make(|out| {
                CoCreateInstance(
                    &GUID::from_u128(class),
                    null_mut(),
                    1,
                    &GUID::from_u128(iid),
                    out,
                )
            })
        }
        unsafe fn factory_item(&self, index: usize) -> Option<Self> {
            let create: unsafe extern "system" fn(Raw, *mut Raw) -> i32 = self.slot(index);
            Self::make(|out| create(self.0, out))
        }
    }
    impl Drop for Object {
        fn drop(&mut self) {
            unsafe {
                let release: unsafe extern "system" fn(Raw) -> u32 = self.slot(2);
                release(self.0);
            }
        }
    }
    const JPEG: u128 = 0x9456a480_e88b_43ea_9e73_0b2d9b71b1ca;
    const PNG: u128 = 0x389ea17b_5078_4cde_b6ef_25c15175c751;
    const BMP: u128 = 0x6b462062_7cbf_400d_9fdb_813dd10f2778;
    const WEBP: u128 = 0x7693e886_51c9_4070_8419_9f70738ec8fa;
    const DECODER: u128 = 0x9edde9e7_8dee_47ea_99df_e6faf2ed44bf;
    const FACTORY: u128 = 0xcacaf262_9370_4615_a13b_9f5539da4c0a;
    const IFACTORY: u128 = 0xec5ec8a9_c395_4314_9c77_54d7a935ff70;
    const PBGRA: GUID = GUID::from_u128(0x6fddc324_4e03_4bfe_b185_3d77768dc910);

    pub(super) fn decode(bytes: &[u8], target: Option<Target>) -> Option<Pixels> {
        decode_inner(bytes,target,None,&mut (0,0),&mut PhotoError::Damaged,false)
    }
    pub(super) fn decode_part(bytes: &[u8], target: Option<Target>, crop:Option<[u32;4]>,
                              source_size:&mut (u32,u32), error:&mut PhotoError) -> Option<Pixels> {
        decode_inner(bytes,target,crop,source_size,error,true)
    }
    fn decode_inner(bytes: &[u8],target:Option<Target>,crop:Option<[u32;4]>,
                    source_size:&mut (u32,u32),error:&mut PhotoError,viewer:bool)->Option<Pixels>{
        *error = PhotoError::Codec;
        let codec = if bytes.starts_with(b"\xff\xd8\xff") {
            JPEG
        } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            PNG
        } else if bytes.starts_with(b"BM") {
            BMP
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            WEBP
        } else {
            *error = PhotoError::Unsupported;
            return None;
        };
        unsafe {
            let hr = CoInitializeEx(null_mut(), 0);
            // RPC_E_CHANGED_MODE means this thread is already initialized in
            // another valid apartment (e.g. STA for the native UI). Use it,
            // without balancing an unsuccessful initialization call.
            if hr < 0 && hr as u32 != 0x80010106 { return None; }
            let _apartment = Apartment(hr >= 0);
            let stream = SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32);
            if stream.is_null() {
                return None;
            }
            let stream = Object(stream);
            let decoder = Object::instance(codec, DECODER)?;
            *error = PhotoError::Damaged;
            // IWICBitmapDecoder::Initialize and GetFrame(0)
            let init: unsafe extern "system" fn(Raw, Raw, i32) -> i32 = decoder.slot(4);
            if init(decoder.0, stream.0, 0) < 0 {
                return None;
            }
            let get: unsafe extern "system" fn(Raw, u32, *mut Raw) -> i32 = decoder.slot(13);
            let frame = Object::make(|out| get(decoder.0, 0, out))?;
            let size: unsafe extern "system" fn(Raw, *mut u32, *mut u32) -> i32 = frame.slot(3);
            let (mut width, mut height) = (0, 0);
            if size(frame.0, &mut width, &mut height) < 0 || width==0 || height==0 {return None}
            *source_size = (width,height);
            if width>8192 || height>8192
                || width * height
                    > if target.is_some() {
                        MAX_PIXELS
                    } else {
                        MAX_COPY
                    }
            {
                *error = PhotoError::PixelLimit(width,height);
                return None;
            }
            if let Some([x,y,w,h])=crop {
                if w==0 || h==0 || x.checked_add(w)?>width || y.checked_add(h)?>height {return None}
                width=w;
                height=h;
            }
            let (w, h) = match target {
                None => (width, height),
                Some(Target {
                    size,
                    shape: Shape::Avatar | Shape::Tile(_),
                }) => size,
                Some(t) if viewer=>fit_inside((width,height),(t.size.0.min(width),t.size.1.min(height))),
                Some(t) => fit_inside((width, height), t.size),
            };
            let factory = Object::instance(FACTORY, IFACTORY)?;
            let mut source = frame.0;
            let clipper;
            let scaler;
            if let Some(rect) = crop {
                // Clip in source coordinates before scaling. A zoomed screenshot
                // never allocates a bitmap as large as its virtual destination.
                clipper = factory.factory_item(12)?;
                let clip: unsafe extern "system" fn(Raw, Raw, *const u32) -> i32 = clipper.slot(8);
                if clip(clipper.0, source, rect.as_ptr()) < 0 {return None}
                source=clipper.0;
            } else if target.is_some_and(|t| matches!(t.shape,Shape::Avatar|Shape::Tile(_))) && width * h != height * w {
                // IWICImagingFactory::CreateBitmapClipper, WICRect = x, y, width, height.
                let cw = ((height * w + h / 2) / h).clamp(1, width);
                let ch = ((width * h + w / 2) / w).clamp(1, height);
                let box_ = [(width - cw) / 2, (height - ch) / 2, cw, ch];
                clipper = factory.factory_item(12)?;
                let clip: unsafe extern "system" fn(Raw, Raw, *const u32) -> i32 = clipper.slot(8);
                if clip(clipper.0, source, box_.as_ptr()) < 0 {
                    return None;
                }
                source = clipper.0;
            }
            if target.is_some() && (width, height) != (w, h) {
                // IWICImagingFactory::CreateBitmapScaler, area filter for minification.
                scaler = factory.factory_item(11)?;
                let scale: unsafe extern "system" fn(Raw, Raw, u32, u32, i32) -> i32 =
                    scaler.slot(8);
                let mode = if w <= width && h <= height { 3 } else { 2 };
                if scale(scaler.0, source, w, h, mode) < 0 {
                    return None;
                }
                source = scaler.0;
            }
            // IWICImagingFactory::CreateFormatConverter, IWICBitmapSource::CopyPixels.
            let converter = factory.factory_item(10)?;
            let convert: unsafe extern "system" fn(
                Raw,
                Raw,
                *const GUID,
                i32,
                Raw,
                f64,
                i32,
            ) -> i32 = converter.slot(8);
            if convert(converter.0, source, &PBGRA, 0, null_mut(), 0.0, 0) < 0 {
                return None;
            }
            let copy: unsafe extern "system" fn(Raw, *const i32, u32, u32, *mut u8) -> i32 =
                converter.slot(7);
            let mut bgra = vec![0; (w * h * 4) as usize];
            if copy(
                converter.0,
                null(),
                w * 4,
                bgra.len() as u32,
                bgra.as_mut_ptr(),
            ) < 0
            {
                return None;
            }
            Some(Pixels { w, h, bgra })
        }
    }
}

impl Pixels {
    fn round(&mut self, r: u32) {
        // Approximate one-pixel coverage and premultiply both color and alpha.
        for y in 0..r {
            for x in 0..r {
                let d = ((r - x) as f32 - 0.5).hypot((r - y) as f32 - 0.5);
                let amount = (r as f32 + 0.5 - d).clamp(0.0, 1.0);
                if amount >= 1.0 {
                    continue;
                }
                for row in [y, self.h - y - 1] {
                    for col in [x, self.w - x - 1] {
                        let i = ((row * self.w + col) * 4) as usize;
                        for c in &mut self.bgra[i..i + 4] {
                            *c = (*c as f32 * amount + 0.5) as u8;
                        }
                    }
                }
            }
        }
    }
    fn header(&self) -> BITMAPINFOHEADER {
        BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: self.w as i32,
            biHeight: -(self.h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: self.bgra.len() as u32,
            ..unsafe { zeroed() }
        }
    }
}

// A damaged file must never hold the window thread or the queue indefinitely.
// The OS decoder cannot be interrupted safely. Keep at most two decoder calls
// alive, including timed-out calls, and let a late result drop on its own thread.
fn bounded_decode(path: String, target: Option<Target>) -> Option<Pixels> {bounded_decode_source(path,target,None)}
fn bounded_decode_source(path:String,target:Option<Target>,memory:Option<MemorySource>)->Option<Pixels>{
    bounded_wic(move || match memory{
        Some(MemorySource::Text(data))=>crate::calls_data::b64_decode(&data,crate::archive_data::MAX_IMAGE_BYTES).filter(|b|crate::archive_data::image_bytes_valid(b)).and_then(|b|wic::decode(&b,target)),
        Some(MemorySource::Bytes(data))=>crate::archive_data::image_bytes_valid(&data).then(||wic::decode(&data,target)).flatten(),
        None=>local_bytes(&path).and_then(|b|wic::decode(&b,target))
    }).ok()?
}
fn bounded_wic<T:Send+'static>(work:impl FnOnce()->T+Send+'static)->Result<T,PhotoError>{
    static ACTIVE: AtomicUsize = AtomicUsize::new(0);
    struct Slot;
    impl Drop for Slot {
        fn drop(&mut self) {
            ACTIVE.fetch_sub(1, Ordering::Release);
        }
    }
    ACTIVE
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < 2).then_some(n + 1)
        })
        .map_err(|_|PhotoError::Busy)?;
    let slot = Slot;
    let (tx, rx) = sync_channel(1);
    thread::Builder::new()
        .name("Hadal WIC".into())
        .spawn(move || {
            let decoded = work();
            drop(slot);
            let _ = tx.send(decoded);
        })
        .map_err(|_|PhotoError::Busy)?;
    rx.recv_timeout(Duration::from_secs(2)).map_err(|_|PhotoError::Timeout)
}

pub(crate) struct Bitmap(HBITMAP, (u32, u32));
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}
impl Bitmap {
    // Unlike decoded image files, these pixels are already premultiplied and
    // clipped by the video producer. They never enter either thumbnail cache.
    pub(crate) unsafe fn video(w:u32, h:u32, bgra:Vec<u8>) -> Option<Self> {
        if w==0 || h==0 || w>2048 || h>2048 || bgra.len()!=(w*h*4) as usize { return None; }
        Self::make(Pixels {w,h,bgra})
    }
    pub(crate) unsafe fn draw_video(&self, dc:HDC, area:RECT) -> bool {
        self.paint(dc, area, Target {size:self.1,shape:Shape::Image(0)})
    }
    unsafe fn make(pixels: Pixels) -> Option<Self> {
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = pixels.header();
        let mut dest = null_mut();
        let bmp = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut dest, null_mut(), 0);
        if bmp.is_null() {
            return None;
        }
        let bitmap = Bitmap(bmp, (pixels.w, pixels.h));
        if dest.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(pixels.bgra.as_ptr(), dest.cast(), pixels.bgra.len());
        Some(bitmap)
    }
    unsafe fn paint(&self, dc: HDC, area: RECT, target: Target) -> bool {
        let mem = CreateCompatibleDC(dc);
        if mem.is_null() {
            return false;
        }
        let Some(tinted)=crate::emoji_tint::bitmap(self.0,self.1.0,self.1.1)else{DeleteDC(mem);return false};let old = SelectObject(mem, tinted.0);
        let (bw, bh) = (area.right - area.left, area.bottom - area.top);
        let (w, h) = if self.1 == target.size {
            (bw, bh)
        } else {
            let (w, h) = fit_inside(self.1, (bw as u32, bh as u32));
            (w as i32, h as i32)
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let painted = !old.is_null()
            && GdiAlphaBlend(
                dc,
                area.left + (bw - w) / 2,
                area.top + (bh - h) / 2,
                w,
                h,
                mem,
                0,
                0,
                self.1 .0 as i32,
                self.1 .1 as i32,
                blend,
            ) != 0;
        if !old.is_null() {
            SelectObject(mem, old);
        }
        DeleteDC(mem);
        painted
    }
}

#[derive(Clone)]enum MemorySource{Text(Arc<str>),Bytes(Arc<[u8]>)}
impl MemorySource{fn len(&self)->usize{match self{Self::Text(x)=>x.len(),Self::Bytes(x)=>x.len()}}fn same(&self,other:&Self)->bool{match(self,other){(Self::Text(a),Self::Text(b))=>Arc::ptr_eq(a,b)||a.as_ref()==b.as_ref(),(Self::Bytes(a),Self::Bytes(b))=>Arc::ptr_eq(a,b)||a.as_ref()==b.as_ref(),_=>false}}}
struct Key {
    path: String,
    target: Target,
    memory:Option<MemorySource>,
    attachment:Option<std::sync::Weak<crate::file_tools::LockedFile>>,
    tracked:bool,
}
struct Entry {
    key: Arc<Key>,
    bitmap: Option<Bitmap>,
    time: Instant,
    retry_notified: bool,
}
impl Entry {
    fn bytes(&self) -> usize {
        self.bitmap.as_ref().map_or(0,|Bitmap(_, (w,h))|(w*h*4)as usize)
            + self.key.memory.as_ref().map_or(0,|s|s.len())
    }
}
#[derive(Default)]
struct DecodeQueue {
    jobs:VecDeque<(isize,Arc<Key>)>,
}
impl DecodeQueue {
    fn prune(&mut self,interested:impl Fn(&Arc<Key>)->bool)->Vec<Arc<Key>>{
        let mut removed=Vec::new();
        self.jobs.retain(|(_,key)|{
            let keep=!key.tracked||interested(key);
            if !keep{removed.push(key.clone());}keep
        });removed
    }
    fn enqueue(&mut self,window:isize,key:Arc<Key>)->bool{
        if self.jobs.len()>=MAX_QUEUE{return false}
        // New viewport work takes priority over still queued older work.
        self.jobs.push_front((window,key));true
    }
}
struct Worker {
    requests: Arc<(Mutex<DecodeQueue>,Condvar)>,
    output: Receiver<(Arc<Key>, Option<Pixels>)>,
    active: Arc<AtomicBool>,
}
impl Worker {
    fn new() -> Option<Self> {
        let requests=Arc::new((Mutex::new(DecodeQueue::default()),Condvar::new()));
        let jobs=requests.clone();
        let (tx, output) = sync_channel(1);
        let active = Arc::new(AtomicBool::new(true));
        let live = active.clone();
        thread::Builder::new()
            .name("Hadal pictures".into())
            .spawn(move || {
                loop {
                    let (window,key)={
                        let (lock,cv)=&*jobs;
                        let Ok(mut q)=lock.lock()else{break};
                        while q.jobs.is_empty()&&live.load(Ordering::Acquire){
                            q=match cv.wait(q){Ok(q)=>q,Err(_)=>return};
                        }
                        if !live.load(Ordering::Acquire){break}
                        let Some(job)=q.jobs.pop_front()else{break};job
                    };
                    let lease=key.attachment.as_ref().and_then(|g|g.upgrade());
                    let mut pixels=if key.attachment.is_none()||lease.as_ref().is_some_and(|g|g.matches_path(&key.path)){
                        bounded_decode_source(key.path.clone(),Some(key.target),key.memory.clone())
                    }else{None};
                    drop(lease);
                    if let Some(frame) = &mut pixels {
                        let max_radius = frame.w.min(frame.h) / 2;
                        frame.round(match key.target.shape {
                            Shape::Image(radius)|Shape::Tile(radius) => (radius.max(0) as u32).min(max_radius),
                            Shape::Avatar => max_radius,
                        });
                    }
                    if !live.load(Ordering::Acquire) || tx.send((key, pixels)).is_err() {
                        break;
                    }
                    if live.load(Ordering::Acquire) {
                        unsafe {
                            PostMessageW(window as HWND, READY, 0, 0);
                        }
                    }
                }
            })
            .ok()?;
        Some(Self {
            requests,
            output,
            active,
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
        let (lock,cv)=&*self.requests;
        if let Ok(mut q)=lock.lock(){q.jobs.clear();}
        cv.notify_one();
        // Dropping the output receiver wakes a blocked send; no GUI join.
    }
}

// A single local resource policy applies across profile/cache swaps. This
// is only the retry of failed local WIC previews; Telegram and explicit
// retry_path retain their original semantics.
static PREVIEW_RETRY_SECONDS:std::sync::atomic::AtomicU8=std::sync::atomic::AtomicU8::new(10);
fn preview_retry_delay()->Duration{Duration::from_secs(u64::from(PREVIEW_RETRY_SECONDS.load(Ordering::Relaxed)))}
pub(crate) fn set_preview_retry_seconds(seconds:u8)->bool{PREVIEW_RETRY_SECONDS.swap(seconds.clamp(10,30),Ordering::Relaxed)!=seconds.clamp(10,30)}
#[derive(Default)]
pub struct Cache {
    worker: Option<Worker>,
    pending: Vec<Arc<Key>>,
    items: VecDeque<Entry>,
    used: usize,
    targets:Vec<(String,RECT)>,blocked:Vec<RECT>,tracking:bool,
    interests:Vec<(Arc<Key>,RECT)>,
}
impl Cache {
    pub(crate) fn bench_counts(&self)->[usize;5]{let queued=self.worker.as_ref().and_then(|w|w.requests.0.try_lock().ok().map(|q|q.jobs.len())).unwrap_or(0);[self.pending.len(),queued,self.items.len(),self.items.iter().filter(|r|r.bitmap.is_some()).count(),self.used]}
    pub fn begin_paint(&mut self,area:RECT,dc:HDC){self.targets.retain(|(_,r)|!crate::gdi::dirty_intersects(dc,area,*r));self.interests.retain(|(_,r)|!crate::gdi::dirty_intersects(dc,area,*r));self.blocked.retain(|r|!crate::gdi::dirty_intersects(dc,area,*r));self.tracking=true;}
    pub fn end_paint(&mut self){self.prune_stale();self.tracking=false;}
    fn interest(&mut self,key:Arc<Key>,rect:RECT){
        if self.tracking&&self.interests.len()<512&&!self.interests.iter().any(|(k,r)|Arc::ptr_eq(k,&key)&&r.left==rect.left&&r.top==rect.top&&r.right==rect.right&&r.bottom==rect.bottom){
            self.interests.push((key,rect));
        }
    }
    fn prune_stale(&mut self){
        let Some(worker)=&self.worker else{return};
        let removed=if let Ok(mut q)=worker.requests.0.lock(){q.prune(|key|self.interests.iter().any(|(k,_)|Arc::ptr_eq(k,key)))}else{return};
        // An in-flight decode cannot be interrupted. Keep its slot and bytes
        // charged until drain, at which point its stale result is discarded.
        self.pending.retain(|k|!removed.iter().any(|old|Arc::ptr_eq(k,old)));
    }
    pub fn tracking(&self)->bool{self.tracking}
    pub fn clear_targets(&mut self){self.targets.clear();self.interests.clear();self.blocked.clear();}
    pub fn pause_decodes(&mut self){self.worker.take();self.pending.clear();self.clear_targets();}
    /// A hidden/minimized window cannot display a decoded preview. Preserve
    /// local-file retry metadata, release the decoded pixels and any retained
    /// archive image reference. Completed files remain on disk unchanged.
    pub(crate) fn release_hidden_pixels(&mut self){self.pause_decodes();self.items.retain(|e|e.bitmap.is_none()&&e.key.memory.is_none());self.used=0;}
    pub unsafe fn paint(
        &mut self,
        hwnd: HWND,
        dc: HDC,
        path: &str,
        rect: RECT,
        shape: Shape,
    ) -> bool {
        self.paint_bg(hwnd, dc, path, rect, shape, None)
    }
    pub unsafe fn paint_bg(
        &mut self, hwnd: HWND, dc: HDC, path: &str, rect: RECT, shape: Shape,
        background: Option<u32>,
    ) -> bool { self.paint_source(hwnd,dc,path,rect,shape,background,None,None) }
    pub unsafe fn paint_memory(&mut self,hwnd:HWND,dc:HDC,key:&str,data:&str,rect:RECT)->bool{
        self.paint_memory_shape(hwnd,dc,key,data,rect,Shape::Image(0))
    }
    pub unsafe fn paint_memory_shape(&mut self,hwnd:HWND,dc:HDC,key:&str,data:&str,rect:RECT,shape:Shape)->bool{
        if !key.starts_with("dev-archive:")||data.is_empty()||data.len()>crate::archive_data::MAX_IMAGE_B64{return false}self.paint_source(hwnd,dc,key,rect,shape,None,Some(&MemorySource::Text(Arc::from(data))),None)
    }
    /// Archive rendering shares existing immutable source bytes with the
    /// bounded decoder; it never duplicates a full image on each paint.
    pub unsafe fn paint_memory_text_arc(&mut self,hwnd:HWND,dc:HDC,key:&str,data:&Arc<str>,rect:RECT,shape:Shape)->bool{
        if !key.starts_with("dev-archive:")||data.is_empty()||data.len()>crate::archive_data::MAX_IMAGE_B64{return false}self.paint_source(hwnd,dc,key,rect,shape,None,Some(&MemorySource::Text(data.clone())),None)
    }
    pub unsafe fn paint_memory_arc(&mut self,hwnd:HWND,dc:HDC,key:&str,data:&Arc<[u8]>,rect:RECT,shape:Shape)->bool{
        if !key.starts_with("dev-archive:")||data.is_empty()||data.len()>crate::archive_data::MAX_IMAGE_BYTES{return false}self.paint_source(hwnd,dc,key,rect,shape,None,Some(&MemorySource::Bytes(data.clone())),None)
    }
    pub unsafe fn paint_locked(&mut self,hwnd:HWND,dc:HDC,path:&str,rect:RECT,shape:Shape,guard:&Arc<crate::file_tools::LockedFile>)->bool{
        self.paint_source(hwnd,dc,path,rect,shape,None,None,Some(guard))
    }
    unsafe fn paint_source(&mut self,hwnd:HWND,dc:HDC,path:&str,rect:RECT,shape:Shape,background:Option<u32>,memory:Option<&MemorySource>,attachment:Option<&Arc<crate::file_tools::LockedFile>>)->bool{
        let w = rect.right.saturating_sub(rect.left);
        let h = rect.bottom.saturating_sub(rect.top);
        if hwnd.is_null()
            || dc.is_null()
            || path.is_empty()
            || path.len() > 8192
            || !(1..=32768).contains(&w)
            || !(1..=32768).contains(&h)
        {
            return false;
        }
        if self.tracking&&RectVisible(dc,&rect)!=0&&self.targets.len()<512&&!self.targets.iter().any(|(p,r)|p==path&&r.left==rect.left&&r.top==rect.top&&r.right==rect.right&&r.bottom==rect.bottom){self.targets.push((path.to_owned(),rect));}
        // Keep the decoded surface bounded even on full-screen HiDPI displays.
        let scale = 1f64
            .min(2048.0 / f64::from(w.max(h)))
            .min(1024.0 / f64::from(w * h).sqrt());
        // Quantize down (never exceed the former pixel budget) so adjacent
        // widths at the same DPI reuse decoded surfaces. Small emoji remain exact.
        let bucket=|n:u32|if n<48{n.max(1)}else{(n/8)*8};
        let size = (
            bucket((w as f64 * scale) as u32),
            bucket((h as f64 * scale) as u32),
        );
        let target = Target {
            size,
            shape: match shape {
                Shape::Image(r) => Shape::Image((r.max(0) as f64 * scale).round() as i32),
                Shape::Tile(r) => Shape::Tile((r.max(0) as f64 * scale).round() as i32),
                Shape::Avatar => Shape::Avatar,
            },
        };
        let same=|k:&Key|k.target==target&&k.path==path&&match(k.attachment.as_ref(),attachment){(None,None)=>true,(Some(a),Some(b))=>a.ptr_eq(&Arc::downgrade(b)),_=>false}&&match(k.memory.as_ref(),memory){(None,None)=>true,(Some(a),Some(b))=>a.same(b),_=>false};
        if let Some(i) = self.items.iter().position(|row| same(&row.key)) {
            let row = self.items.remove(i).unwrap();
            if let Some(image) = &row.bitmap {
                if let Some(color)=background {
                    SetDCBrushColor(dc,crate::gdi::rgb(color));
                    FillRect(dc,&rect,GetStockObject(DC_BRUSH));
                }
                let painted = image.paint(dc, rect, target);
                self.items.push_front(row);
                return painted;
            }
            if row.time.elapsed() < preview_retry_delay() {
                self.items.push_front(row);
                return false;
            }
            self.used=self.used.saturating_sub(row.bytes());
        }
        if let Some(key)=self.pending.iter().find(|k|same(k)).cloned(){self.interest(key,rect);return false}
        if self.tracking&&self.pending.len()>=MAX_QUEUE{self.prune_stale();}
        if self.pending.len()>=MAX_QUEUE&&self.tracking&&self.blocked.len()<512{self.blocked.push(rect);}
        if self.pending.len() >= MAX_QUEUE || memory.is_some_and(|s|self.pending.iter().map(|k|k.memory.as_ref().map_or(0,|m|m.len())).sum::<usize>().saturating_add(s.len())>ARCHIVE_CACHE_BYTES) {
            return false;
        }
        if self.worker.is_none() {
            self.worker = Worker::new();
        }
        if let Some(worker) = &self.worker {
            let key = Arc::new(Key {
                path: path.into(),
                target,
                memory:memory.cloned(),
                attachment:attachment.map(Arc::downgrade),
                tracked:self.tracking,
            });
            let added=if let Ok(mut q)=worker.requests.0.lock(){q.enqueue(hwnd as isize,key.clone())}else{false};
            if added{
                worker.requests.1.notify_one();
                self.interest(key.clone(),rect);self.pending.push(key);
            }
        }
        false
    }

    pub fn drain(&mut self)->Vec<RECT> {
        let mut dirty=Vec::new();let Some(worker) = &self.worker else {
            return dirty;
        };
        while let Ok((key, decoded)) = worker.output.try_recv() {
            if !self.pending.iter().any(|other|Arc::ptr_eq(&key,other)){continue}
            self.pending.retain(|other| !Arc::ptr_eq(&key, other));
            let stale=key.tracked&&!self.interests.iter().any(|(k,_)|Arc::ptr_eq(&key,k));
            self.interests.retain(|(k,_)|!Arc::ptr_eq(&key,k));
            if stale{dirty.append(&mut self.blocked);continue}
            // A draft lease may have expired while WIC was running.
            if key.attachment.as_ref().is_some_and(|g|g.upgrade().is_none()){continue}
            dirty.extend(self.targets.iter().filter(|(p,_)|p==&key.path).map(|(_,r)|*r));dirty.append(&mut self.blocked);
            let bitmap = decoded.and_then(|p| unsafe { Bitmap::make(p) });
            let row = Entry {
                key,
                bitmap,
                time: Instant::now(),
                retry_notified:false,
            };
            self.used += row.bytes();
            self.items.push_front(row);
            while self.items.len() > MAX_ITEMS || self.used > if self.items.iter().any(|v|v.key.memory.is_some()){ARCHIVE_CACHE_BYTES}else{CACHE_BYTES} {
                if let Some(old) = self.items.pop_back() {
                    self.used -= old.bytes();
                }
            }
        }
        dirty
    }
    pub(crate) fn reset_retry_notifications(&mut self){for entry in &mut self.items{if entry.bitmap.is_none(){entry.retry_notified=false;}}}
    pub fn retry_pending(&self)->bool {self.items.iter().any(|e|e.bitmap.is_none()&&!e.retry_notified)}
    pub fn retry_due(&mut self)->bool {let mut due=false;for e in &mut self.items{if e.bitmap.is_none()&&!e.retry_notified&&e.time.elapsed()>=preview_retry_delay(){e.retry_notified=true;due=true;}}due}
    pub fn retry_path(&mut self,path:&str){if path.is_empty(){return}self.items.retain(|e|e.key.path!=path||e.bitmap.is_some());}
    pub fn failed(&self, path: &str) -> bool {
        self.items
            .iter()
            .any(|e| e.key.path == path && e.bitmap.is_none())
    }
    pub fn clear_archive(&mut self){
        // Dropping worker channels discards queued encoded pixels as well as
        // active hit targets. One bounded OS decode may finish but cannot publish.
        self.worker.take();self.pending.clear();self.interests.clear();self.items.retain(|e|e.key.memory.is_none());self.used=self.items.iter().map(Entry::bytes).sum();
    }
    pub fn clear(&mut self) {
        // A new profile gets separate channels. A stale READY cannot revive old pixels.
        *self = Self::default();
    }
}

fn clipboard_dib(mut image: Pixels) -> Vec<u8> {
    let header = image.header();
    let mut out = vec![0u8; size_of::<BITMAPINFOHEADER>()];
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&header as *const BITMAPINFOHEADER).cast::<u8>(),
            out.as_mut_ptr(),
            out.len(),
        );
    }
    // BI_RGB readers often ignore alpha. Composite premultiplied pixels onto white.
    for p in image.bgra.chunks_exact_mut(4) {
        let white = 255 - p[3];
        for c in &mut p[..3] {
            *c = c.saturating_add(white);
        }
        p[3] = 255;
    }
    out.extend_from_slice(&image.bgra);
    out
}

pub fn prepare_clipboard_image(path:&str)->Result<Vec<u8>,String>{
    if path.is_empty() || path.len() > 8192 {
        return Err("Изображение недоступно.".into());
    }
    let image = bounded_decode(path.into(), None).ok_or(
        "Не удалось открыть изображение. Для копирования доступно до 8 МиБ и 8 мегапикселей.",
    )?;
    Ok(clipboard_dib(image))
}
pub unsafe fn publish_clipboard_image(hwnd:HWND,dib:&[u8],expected:u32,guard:&dyn Fn()->bool)->Result<(),String>{
    const CF_DIB:u32=8;
    if hwnd.is_null()||dib.len()<size_of::<BITMAPINFOHEADER>()||dib.len()>32*1024*1024+size_of::<BITMAPINFOHEADER>()||!guard(){return Err("Изображение недоступно.".into())}
    let block = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, dib.len());
    if block.is_null() {
        return Err("Недостаточно памяти для копирования.".into());
    }
    let dst = GlobalLock(block);
    if !dst.is_null() {
        std::ptr::copy_nonoverlapping(dib.as_ptr(), dst.cast(), dib.len());
        GlobalUnlock(block);
        if guard()&&OpenClipboard(hwnd) != 0 {
            // The sequence changes on EmptyClipboard. Compare while holding
            // the clipboard and before clearing any data owned by another app.
            let unchanged = windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() == expected;
            let done = unchanged && guard() && EmptyClipboard() != 0 && guard()
                && !SetClipboardData(CF_DIB, block).is_null();
            CloseClipboard();
            if done {
                return Ok(());
            } // Windows now owns the allocation.
        }
    }
    GlobalFree(block);
    Err("Буфер обмена недоступен.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::{core::w, Win32::UI::WindowsAndMessaging::*};

    fn sample() -> Vec<u8> {
        // A 40x20 uncompressed BMP, blue square in the centre and red sidebars.
        let mut bmp = vec![0u8; 54];
        bmp[..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&2454u32.to_le_bytes());
        bmp[10] = 54;
        bmp[14] = 40;
        bmp[18] = 40;
        bmp[22] = 20;
        bmp[26] = 1;
        bmp[28] = 24;
        for _ in 0..20 {
            for x in 0..40 {
                bmp.extend_from_slice(if (10..30).contains(&x) {
                    &[255, 0, 0]
                } else {
                    &[0, 0, 255]
                });
            }
        }
        bmp
    }

    #[test]
    fn local_paths_only() {
        assert_eq!(
            local_name(r"\\?\C:\photo.png").as_deref(),
            Some(r"C:\photo.png")
        );
        for p in [
            r"\\server\photo.png",
            r"\\?\UNC\server\pic",
            r"\\.\pipe\test",
            r"C:\folder\..\image",
            r"file.jpg",
            r"C:\NUL.jpg",
            r"C:\x.jpg:other",
        ] {
            assert!(local_name(p).is_none());
        }
    }

    #[test]
    fn portrait_retains_top_and_bottom_even_for_wide_thumbnail_box() {
        let mut bmp = sample();
        bmp[18] = 20;
        bmp[22] = 40;
        for row in 0..40 {
            for px in bmp[54 + row * 60..54 + (row + 1) * 60].chunks_exact_mut(3) {
                px.copy_from_slice(if row < 10 {
                    &[0, 0, 255]
                } else if row >= 30 {
                    &[255, 0, 0]
                } else {
                    &[0, 255, 0]
                });
            }
        }
        let pic = wic::decode(
            &bmp,
            Some(Target {
                size: (40, 20),
                shape: Shape::Image(0),
            }),
        )
        .unwrap();
        assert_eq!((pic.w, pic.h), (10, 20));
        assert_eq!(&pic.bgra[..4], &[255, 0, 0, 255]);
        assert_eq!(&pic.bgra[pic.bgra.len() - 4..], &[0, 0, 255, 255]);
        let tile=wic::decode(&bmp,Some(Target{size:(40,20),shape:Shape::Tile(6)})).unwrap();
        assert_eq!((tile.w,tile.h),(40,20));
        assert!(tile.bgra.chunks_exact(4).all(|p| p[1]>245&&p[0]<10&&p[2]<10),"album crop must fill a wide tile with the real central area");
    }

    #[test]
    fn wic_cover_and_clipboard_layout_without_opening_clipboard() {
        let bmp = sample();
        let original = wic::decode(&bmp, None).unwrap();
        assert_eq!((original.w, original.h), (40, 20));
        let dib = clipboard_dib(original);
        assert_eq!(dib.len(), 40 + 40 * 20 * 4);
        assert_eq!(&dib[8..12], &(-20i32).to_le_bytes());
        assert_eq!(&dib[40..44], &[0, 0, 255, 255]);
        let mut icon = wic::decode(
            &bmp,
            Some(Target {
                size: (10, 10),
                shape: Shape::Avatar,
            }),
        )
        .unwrap();
        assert!(icon.bgra.chunks_exact(4).all(|p| p[0] > 250 && p[2] < 5));
        icon.round(5);
        assert_eq!(&icon.bgra[..4], &[0, 0, 0, 0]);
        assert!(icon
            .bgra
            .chunks_exact(4)
            .any(|p| p[0] == p[3] && (1..255).contains(&p[3])));
        assert!(wic::decode(&bmp[..24], None).is_none());
        assert!(wic::decode(b"unsupported", None).is_none());
    }

    #[test]
    fn archived_original_fixture_decodes_full_bitmap(){let bytes=include_bytes!("../fixtures/archive-original.png");assert!(bytes.len()>96*1024&&crate::archive_data::image_bytes_valid(bytes));let image=wic::decode(bytes,None).unwrap();assert_eq!((image.w,image.h),(384,256));assert_eq!(image.bgra.len(),384*256*4);}
    #[test]
    fn cache_decodes_off_thread_and_paints_at_viewport_offset() {
        let path = std::env::current_exe()
            .unwrap()
            .with_file_name(format!("synthetic-wic-{}.bmp", std::process::id()));
        let mut file = std::fs::File::create_new(&path).unwrap();
        std::io::Write::write_all(&mut file, &sample()).unwrap();
        drop(file);
        let mut cache = Cache::default();
        assert!(cache.worker.is_none());
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                0,
                0,
                0,
                1,
                1,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!hwnd.is_null());
            let dc = CreateCompatibleDC(null_mut());
            let canvas = Bitmap::make(Pixels {
                w: 24,
                h: 24,
                bgra: vec![255; 24 * 24 * 4],
            })
            .unwrap();
            let old = SelectObject(dc, canvas.0);
            SetViewportOrgEx(dc, 3, 4, null_mut());
            let rect = RECT {
                left: 0,
                top: 0,
                right: 10,
                bottom: 10,
            };
            let draw = |cache: &mut Cache| {
                cache.paint(hwnd, dc, path.to_str().unwrap(), rect, Shape::Avatar)
            };
            assert!(!draw(&mut cache) && !draw(&mut cache));
            assert_eq!(cache.pending.len(), 1);
            let start = Instant::now();
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, hwnd, READY, READY, PM_REMOVE) == 0 {
                assert!(start.elapsed() < Duration::from_secs(5));
                thread::sleep(Duration::from_millis(5));
            }
            cache.drain();
            std::fs::remove_file(&path).unwrap();
            assert!(draw(&mut cache));
            SetViewportOrgEx(dc, 0, 0, null_mut());
            assert_eq!(GetPixel(dc, 3, 4), 0x00ff_ffff);
            assert_eq!(GetPixel(dc, 8, 9), 0x00ff_0000);
            assert_ne!(GetPixel(dc, 8, 13), 0x00ff_ffff);
            assert_eq!(GetPixel(dc, 8, 14), 0x00ff_ffff);
            cache.clear();
            cache.drain();
            assert!(cache.used == 0 && cache.worker.is_none() && cache.pending.is_empty());
            SelectObject(dc, old);
            DeleteDC(dc);
            DestroyWindow(hwnd);
        }
    }
}

// One independent protected photo decoder; no ordinary decoded/picture cache.
pub(crate) struct SecretFrame(Pixels);
impl Drop for SecretFrame{fn drop(&mut self){for b in &mut self.0.bgra{unsafe{std::ptr::write_volatile(b,0)}}}}
impl SecretFrame{
    pub unsafe fn paint(&self,dc:HDC,r:RECT){let p=&self.0;let k=((r.right-r.left).max(1)as f64/p.w as f64).min((r.bottom-r.top).max(1)as f64/p.h as f64);let (w,h)=((p.w as f64*k).max(1.)as i32,(p.h as f64*k).max(1.)as i32);let bmi=BITMAPINFO{bmiHeader:p.header(),bmiColors:[zeroed()]};StretchDIBits(dc,r.left+(r.right-r.left-w)/2,r.top+(r.bottom-r.top-h)/2,w,h,0,0,p.w as i32,p.h as i32,p.bgra.as_ptr().cast(),&bmi,DIB_RGB_COLORS,SRCCOPY);}
}
static SECRET_PHOTO_ACTIVE:AtomicBool=AtomicBool::new(false);
fn wipe_secret_bytes(bytes:&mut [u8]){for x in bytes{unsafe{std::ptr::write_volatile(x,0)}}}
fn decode_secret_photo(mut bytes:Vec<u8>)->Option<SecretFrame>{let decoded=wic::decode(&bytes,None).or_else(||wic::decode(&bytes,Some(Target{size:(1920,1920),shape:Shape::Image(0)})));wipe_secret_bytes(&mut bytes);decoded.map(SecretFrame)}
pub(crate) fn secret_photo(mut path:String)->Option<Receiver<Option<SecretFrame>>>{
    if SECRET_PHOTO_ACTIVE.swap(true,Ordering::AcqRel){crate::config::wipe(&mut path);return None}
    let (tx,rx)=sync_channel(1);thread::spawn(move||{let frame=local_bytes(&path).and_then(decode_secret_photo);crate::config::wipe(&mut path);let _=tx.send(frame);SECRET_PHOTO_ACTIVE.store(false,Ordering::Release);});Some(rx)
}
/// One-time viewing session's private RAM, not the ordinary picture cache.
/// The caller must enforce explicit openMessageContent and expiry before painting.
pub(crate) fn secret_photo_bytes(mut bytes:Vec<u8>)->Option<Receiver<Option<SecretFrame>>>{
    if bytes.len() as u64>10*1024*1024||SECRET_PHOTO_ACTIVE.swap(true,Ordering::AcqRel){wipe_secret_bytes(&mut bytes);return None}
    let (tx,rx)=sync_channel(1);thread::spawn(move||{let frame=decode_secret_photo(bytes);let _=tx.send(frame);SECRET_PHOTO_ACTIVE.store(false,Ordering::Release);});Some(rx)
}


#[cfg(test)]
mod viewport_queue_tests {
 use super::*;
 fn key(id:usize,tracked:bool)->Arc<Key>{Arc::new(Key{
  path:format!("C:/synthetic/{id}"),target:Target{size:(128,128),shape:Shape::Avatar},
  attachment:None,memory:None,tracked,
 })}
 #[test]
 fn full_stale_queue_makes_room_for_visible_job(){
  let mut q=DecodeQueue::default();
  for id in 0..MAX_QUEUE{assert!(q.enqueue(0,key(id,true)));}
  assert!(!q.enqueue(0,key(100,true)));
  assert_eq!(q.prune(|_|false).len(),MAX_QUEUE);
  let live=key(101,true);assert!(q.enqueue(0,live.clone()));
  assert!(Arc::ptr_eq(&q.jobs.pop_front().unwrap().1,&live));assert!(q.jobs.is_empty());
 }
 #[test]
 fn partial_repaint_does_not_cancel_other_visible_or_untracked_job(){
  let mut q=DecodeQueue::default();
  let keep=key(1,true);let other=key(2,false);
  q.enqueue(0,keep.clone());q.enqueue(0,other.clone());q.enqueue(0,key(3,true));
  assert_eq!(q.prune(|k|Arc::ptr_eq(k,&keep)).len(),1);assert_eq!(q.jobs.len(),2);
 }
}

#[cfg(test)]mod hidden_pixel_tests{
 use super::*;
 #[test]fn hidden_drops_decoded_pixels_and_archive_refs_but_keeps_disk_retry(){unsafe{
  let mut c=Cache::default();let target=Target{size:(32,32),shape:Shape::Avatar};let key=|path:&str,memory:Option<MemorySource>|Arc::new(Key{path:path.into(),target,memory,attachment:None,tracked:true});let make=||Bitmap::make(Pixels{w:32,h:32,bgra:vec![255;32*32*4]}).unwrap();
  c.items.push_back(Entry{key:key("C:/synthetic/ok",None),bitmap:Some(make()),time:Instant::now(),retry_notified:false});c.items.push_back(Entry{key:key("C:/synthetic/retry",None),bitmap:None,time:Instant::now(),retry_notified:false});c.items.push_back(Entry{key:key("dev-archive:synthetic",Some(MemorySource::Text(Arc::from("A".repeat(4096))))),bitmap:Some(make()),time:Instant::now(),retry_notified:false});c.used=c.items.iter().map(Entry::bytes).sum();assert_eq!(c.used,12288);c.release_hidden_pixels();assert_eq!(c.used,0);assert_eq!(c.items.len(),1);assert!(c.failed("C:/synthetic/retry"));assert!(c.worker.is_none()&&c.pending.is_empty());
 }}
}
