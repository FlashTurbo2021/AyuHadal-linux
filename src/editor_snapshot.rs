//! One native normalized text read per composer revision. RichEdit owns
//! the actual Unicode, selection, IME and undo behavior.
use super::*;
use std::rc::Rc;
#[path="editor_snapshot_data.rs"]mod data;
pub use data::Snapshot;
struct EditHint{old:Rc<Snapshot>,left:usize,right:usize,kind:data::EditKind}
thread_local!{static EDITOR:Cell<HWND>=const{Cell::new(std::ptr::null_mut())};static CACHE:RefCell<Option<Rc<Snapshot>>>=const{RefCell::new(None)};static READS:Cell<u64>=const{Cell::new(0)};static HINT:RefCell<Option<EditHint>>=const{RefCell::new(None)};}
pub fn registered(hwnd:HWND)->bool{!hwnd.is_null()&&EDITOR.with(|e|e.get()==hwnd)}
pub fn register(hwnd:HWND){EDITOR.with(|e|e.set(hwnd));CACHE.with(|c|c.borrow_mut().take());HINT.with(|c|c.borrow_mut().take());}
pub fn unregister(hwnd:HWND){if registered(hwnd){register(std::ptr::null_mut())}}
pub fn invalidate(hwnd:HWND){if registered(hwnd){CACHE.with(|c|c.borrow_mut().take());}}
pub fn reads()->u64{READS.with(Cell::get)}
pub unsafe fn read(hwnd:HWND)->Rc<Snapshot>{
 if registered(hwnd){if let Some(v)=CACHE.with(|c|c.borrow().clone()){return v}}
 let text=super::get_text_native(hwnd);READS.with(|r|r.set(r.get().wrapping_add(1)));
 let v=Rc::new(Snapshot::new(text));if registered(hwnd){CACHE.with(|c|c.replace(Some(v.clone())));}v
}

/// Called immediately before a native mutation. No second native text read:
/// the previous editor revision already in CACHE is sufficient. The hint is
/// scoped to this synchronous Win32 operation and consumed at EN_CHANGE.
pub unsafe fn begin_mutation(hwnd:HWND,msg:u32,wp:usize){
    if !registered(hwnd){return}
    HINT.with(|slot|slot.borrow_mut().take());
    let old=CACHE.with(|slot|slot.borrow_mut().take());
    let kind=match msg{
        WM_CHAR if wp as u16==VK_BACK=>Some(data::EditKind::BackwardDelete),
        WM_KEYDOWN if wp as u16==VK_DELETE=>Some(data::EditKind::ForwardDelete),
        WM_CHAR if wp>=0x20||matches!(wp,0x0d|0x16|0x18)=>Some(data::EditKind::Replace),
        WM_PASTE|WM_CUT|WM_CLEAR|windows_sys::Win32::UI::Controls::EM_REPLACESEL=>Some(data::EditKind::Replace),
        _=>None,
    };
    // Classic EDIT has CRLF offset conventions; IME, undo, redo, unsupported
    // and programmatic full replacements always use the scalar comparison.
    if editor_art::is_composing()||!rich::is_rich_editor(hwnd){return}
    if let(Some(old),Some(kind))=(old,kind){let(mut a,mut b)=(0u32,0u32);
        SendMessageW(hwnd,windows_sys::Win32::UI::Controls::EM_GETSEL,(&mut a as *mut u32)as usize,(&mut b as *mut u32)as isize);
        HINT.with(|slot|slot.replace(Some(EditHint{old,left:a as usize,right:b as usize,kind})));
    }
}
pub fn end_mutation(hwnd:HWND){if registered(hwnd){HINT.with(|slot|slot.borrow_mut().take());}}
pub fn take_verified_edit(old:Option<&str>,next:&Snapshot)->Option<crate::rich_semantics::Splice>{
    let hint=HINT.with(|slot|slot.borrow_mut().take())?;
    if old!=Some(hint.old.text.as_str()){return None}
    hint.old.verified_span(next,hint.left,hint.right,hint.kind)
}
