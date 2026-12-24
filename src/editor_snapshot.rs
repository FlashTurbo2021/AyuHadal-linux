//! One native normalized text read per composer revision; native RichEdit
//! remains authoritative for input, selection, IME and undo.
use super::*;
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;
pub struct Snapshot{pub text:String,pub units:usize,pub link:bool,pub bidi:bool,sprites:std::cell::OnceCell<Vec<(usize,usize,emoji_art::Asset)>>}
impl Snapshot{pub fn sprites(&self)->&[(usize,usize,emoji_art::Asset)]{self.sprites.get_or_init(||{let mut i=0;self.text.graphemes(true).filter_map(|g|{let start=i;i+=g.encode_utf16().count();emoji_art::lookup(g).map(|asset|(start,i,asset))}).collect()})}}
thread_local!{static EDITOR:Cell<HWND>=const{Cell::new(std::ptr::null_mut())};static CACHE:RefCell<Option<Rc<Snapshot>>>=const{RefCell::new(None)};static READS:Cell<u64>=const{Cell::new(0)};}
pub fn registered(hwnd:HWND)->bool{!hwnd.is_null()&&EDITOR.with(|e|e.get()==hwnd)}
pub fn register(hwnd:HWND){EDITOR.with(|e|e.set(hwnd));CACHE.with(|c|c.borrow_mut().take());}
pub fn unregister(hwnd:HWND){if registered(hwnd){register(std::ptr::null_mut())}}
pub fn invalidate(hwnd:HWND){if registered(hwnd){CACHE.with(|c|c.borrow_mut().take());}}
pub fn reads()->u64{READS.with(Cell::get)}
pub unsafe fn read(hwnd:HWND)->Rc<Snapshot>{
 if registered(hwnd){if let Some(v)=CACHE.with(|c|c.borrow().clone()){return v}}
 let text=super::get_text_native(hwnd);READS.with(|r|r.set(r.get().wrapping_add(1)));
 let units=text.encode_utf16().count();let link=text.contains("://")||text.contains("www.")||text.contains("t.me/");
 let bidi=text.chars().any(|c|matches!(c as u32,0x0590..=0x08ff|0x200e..=0x200f|0x202a..=0x202e|0x2066..=0x2069|0xfb1d..=0xfdff|0xfe70..=0xfeff));
 let v=Rc::new(Snapshot{text,units,link,bidi,sprites:Default::default()});if registered(hwnd){CACHE.with(|c|c.replace(Some(v.clone())));}v
}
