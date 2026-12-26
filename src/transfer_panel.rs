//! Scoped Win32 manager. List order follows the current queue. A stable key
//! preserves selection across progress updates and transitions to history.
use super::*;
use crate::{transfer_data::{self, Row, Phase}, transfers::ManagerAction};
use std::{cell::{Cell, RefCell}, ptr::{null, null_mut}};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::{GetMonitorInfoW, GetTextExtentPoint32W, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, SetFocus}, WindowsAndMessaging::*},
};

const SEARCH: i32 = 101;
const LIST: i32 = 102;
const DETAIL: i32 = 103;
const CANCEL_JOB: i32 = 104;
const RETRY: i32 = 105;
const FOLDER: i32 = 106;
const OPEN: i32 = 107;
const PREVIEW: i32 = 108;
const CLEAR: i32 = 109;
const CHECK: i32 = 110;
const COPY_PATH: i32 = 111;
const LABEL: i32 = 112;
const STYLE: u32 = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN | WS_THICKFRAME | WS_MAXIMIZEBOX;
const COMMANDS: [(i32, &str); 9] = [
    (CANCEL_JOB, "Отменить"), (RETRY, "Повторить"), (CHECK, "Проверить"),
    (FOLDER, "Папка"), (OPEN, "Открыть…"), (PREVIEW, "Текст"),
    (COPY_PATH, "Путь в буфер"), (CLEAR, "Очистить…"), (IDCANCEL, "Закрыть"),
];

enum Choice { Action(Row, ManagerAction), Clear }
struct Dialog<'a> {
    app: &'a App,
    scope: (String, i64),
    rows: RefCell<Vec<Row>>,
    choice: RefCell<Option<Choice>>,
    initial: Cell<Option<u64>>,
    building: Cell<bool>,
}

pub(crate) fn date(ts: i64) -> String {
    live::day(ts).map(|(y,m,d)| format!("{d:02}.{m:02}.{y} {}", live::time(ts))).unwrap_or_default()
}

unsafe fn control(hwnd: HWND, class: *const u16, text: &str, id: i32, style: u32) -> HWND {
    CreateWindowExW(0, class, accounts::wide(text).as_ptr(), WS_CHILD | WS_VISIBLE | style,
        0, 0, 1, 1, hwnd, id as HMENU, GetModuleHandleW(null()), null())
}

unsafe fn selected(d: &Dialog, hwnd: HWND) -> Option<Row> {
    let at = SendMessageW(GetDlgItem(hwnd, LIST), LB_GETCURSEL, 0, 0);
    if at < 0 { return None }
    d.rows.borrow().get(at as usize).cloned()
}

fn label(d: &Dialog, r: &Row) -> String {
    let status = d.app.transfer_queue_position(r.key).map(|p| format!("В очереди №{p}"))
        .unwrap_or_else(|| r.status().into());
    format!("{status} · {} · {} · {} · {} · {}", transfer_data::purpose(&r.goal), r.name,
        r.progress(), r.title, date(r.date))
}

unsafe fn details(d: &Dialog, hwnd: HWND) {
    let row = selected(d, hwnd);
    let text = row.as_ref().map(|r| {
        let mut text = label(d, r);
        if r.goal == "save" && !r.path.is_empty() {
            text.push_str(if r.phase == Phase::Done { "\r\nСохранено в " } else { "\r\nНазначение · " });
            text.push_str(&r.path);
        }
        text
    }).unwrap_or_else(|| "Нет задач по этому запросу.".into());
    let field = GetDlgItem(hwnd, DETAIL);
    if get_text(field) != text { SetWindowTextW(field, accounts::wide(&text).as_ptr()); }
    let done = row.as_ref().is_some_and(|r| r.phase == Phase::Done && !r.path.is_empty());
    let options = [
        (CANCEL_JOB, row.as_ref().is_some_and(|r| !r.phase.terminal() && r.phase != Phase::Cancelling)),
        (RETRY, row.as_ref().is_some_and(|r| r.phase.terminal())),
        (CHECK, row.as_ref().is_some_and(Row::can_check_local)),
        (FOLDER, done), (OPEN, done),
        (COPY_PATH, done && row.as_ref().is_some_and(|r| r.goal == "save")),
        (PREVIEW, done && row.as_ref().is_some_and(|r| transfer_data::text_extension(&r.name))),
    ];
    for (id, enabled) in options { EnableWindow(GetDlgItem(hwnd, id), enabled as i32); }
}

unsafe fn refresh(d: &Dialog, hwnd: HWND) {
    if d.building.get() { return }
    let query = get_text(GetDlgItem(hwnd, SEARCH));
    let rows = d.app.transfer_rows().into_iter()
        .filter(|r| r.found(&query, &date(r.date))).collect::<Vec<_>>();
    if rows == *d.rows.borrow() { return }
    let first = d.initial.take();
    let old = first.or_else(|| selected(d, hwnd).map(|r| r.key));
    let list = GetDlgItem(hwnd, LIST);
    let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0);
    d.building.set(true);
    SendMessageW(list, WM_SETREDRAW, 0, 0);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    let mut extent = 1;
    let dc = windows_sys::Win32::Graphics::Gdi::GetDC(list);
    let font = SendMessageW(list, WM_GETFONT, 0, 0);
    let prev = windows_sys::Win32::Graphics::Gdi::SelectObject(dc, font as _);
    for r in &rows {
        let line = accounts::wide(&label(d, r));
        SendMessageW(list, LB_ADDSTRING, 0, line.as_ptr() as isize);
        let mut size: SIZE = zeroed();
        if GetTextExtentPoint32W(dc, line.as_ptr(), line.len().saturating_sub(1) as i32, &mut size) != 0 {
            extent = extent.max(size.cx + 24);
        }
    }
    windows_sys::Win32::Graphics::Gdi::SelectObject(dc, prev);
    windows_sys::Win32::Graphics::Gdi::ReleaseDC(list, dc);
    SendMessageW(list, LB_SETHORIZONTALEXTENT, extent as usize, 0);
    let idx = old.and_then(|key| rows.iter().position(|r| r.key == key)).unwrap_or(0);
    if !rows.is_empty() {
        SendMessageW(list, LB_SETTOPINDEX, if first.is_some() { idx } else { top.max(0) as usize }, 0);
        SendMessageW(list, LB_SETCURSEL, idx, 0);
    }
    *d.rows.borrow_mut() = rows;
    SendMessageW(list, WM_SETREDRAW, 1, 0);
    InvalidateRect(list, null(), 1);
    d.building.set(false);
    details(d, hwnd);
}

// Work in physical pixels so the final column always ends at the margin,
// including at fractional scales.
fn layout(w: i32, h: i32, dpi: i32, mut place: impl FnMut(i32, [i32; 4])) {
    let s = |n| crate::gdi::scale(n, dpi);
    let pad = s(12).min(w / 8);
    let gap = s(6);
    let inner = w - 2 * pad;
    let cols = if inner >= s(1340) { 9 } else { 3 };
    let rows = (COMMANDS.len() as i32 + cols - 1) / cols;
    let button = s(36).min((h - 2 * pad) / 9).max(1);
    let bottom = h - pad - rows * (button + gap) + gap;
    let detail = ((bottom - pad) / 4).clamp(s(60), s(108));
    let list_top = pad + s(26) + button + gap;
    let detail_top = bottom - gap - detail;
    place(LABEL, [pad, pad, inner, s(26)]);
    place(SEARCH, [pad, pad + s(26), inner, button]);
    place(LIST, [pad, list_top, inner, (detail_top - gap - list_top).max(s(34))]);
    place(DETAIL, [pad, detail_top, inner, detail]);
    for (index, (id, _)) in COMMANDS.iter().enumerate() {
        let row = index as i32 / cols;
        let col = index as i32 % cols;
        let l = pad + col * (inner + gap) / cols;
        let r = pad + (col + 1) * (inner + gap) / cols - gap;
        place(*id, [l, bottom + row * (button + gap), r - l, button]);
    }
}

unsafe fn resize(hwnd: HWND) {
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let dpi = GetDpiForWindow(hwnd).max(96) as i32;
    layout(rc.right, rc.bottom, dpi, |id, [x, y, w, h]| {
        MoveWindow(GetDlgItem(hwnd, id), x, y, w.max(1), h.max(1), 1);
    });
}

unsafe fn center(hwnd: HWND, owner: HWND) {
    let mut work: MONITORINFO = zeroed();
    work.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST), &mut work) == 0 { return }
    let area = work.rcWork;
    let mut parent: RECT = zeroed();
    GetWindowRect(owner, &mut parent);
    let dpi = GetDpiForWindow(owner).max(96) as i32;
    let w = crate::gdi::scale(880, dpi).min(area.right - area.left);
    let h = crate::gdi::scale(576, dpi).min(area.bottom - area.top);
    let x = ((parent.left + parent.right - w) / 2).clamp(area.left, area.right - w);
    let y = ((parent.top + parent.bottom - h) / 2).clamp(area.top, area.bottom - h);
    SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_INITDIALOG { SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp); }
    let Some(d) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog).as_ref() else { return 0 };
    match msg {
        WM_INITDIALOG => {
            d.building.set(true);
            let name = d.app.model.borrow().profile.clone();
            SetWindowTextW(hwnd, accounts::wide(&format!("Передачи · {name}")).as_ptr());
            center(hwnd, d.app.hwnd);
            let child = |class, title: &str, id, style| !control(hwnd, class, title, id, style).is_null();
            let ok = child(w!("STATIC"), "Поиск по файлу, чату, дате или действию", LABEL, 0)
                && child(w!("EDIT"), "", SEARCH, WS_TABSTOP | ES_AUTOHSCROLL as u32)
                && child(w!("LISTBOX"), "", LIST, WS_TABSTOP | WS_VSCROLL | WS_HSCROLL | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32)
                && child(w!("EDIT"), "", DETAIL, WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32)
                && COMMANDS.iter().all(|(id, name)| child(w!("BUTTON"), name, *id, WS_TABSTOP | BS_PUSHBUTTON as u32));
            if !ok { EndDialog(hwnd, -1); return 1 }
            crate::visual_system::dialog_theme(hwnd);
            resize(hwnd);
            d.building.set(false);
            refresh(d, hwnd);
            details(d, hwnd);
            SetTimer(hwnd, 1, 400, None);
            SetFocus(GetDlgItem(hwnd, SEARCH));
            0
        }
        WM_GETMINMAXINFO => {
            let limits = &mut *(lp as *mut MINMAXINFO);
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            limits.ptMinTrackSize.x = crate::gdi::scale(504, dpi);
            limits.ptMinTrackSize.y = crate::gdi::scale(392, dpi);
            1
        }
        WM_SIZE if wp != SIZE_MINIMIZED as usize && !d.building.get() => { resize(hwnd); 1 }
        WM_DPICHANGED => {
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            resize(hwnd);
            1
        }
        WM_TIMER => {
            if d.app.transfers_scope().as_ref() != Some(&d.scope) { EndDialog(hwnd, IDCANCEL as isize); }
            else { d.app.transfer_maintenance(); refresh(d, hwnd); }
            1
        }
        WM_COMMAND => {
            if d.building.get() { return 1 }
            if d.app.transfers_scope().as_ref() != Some(&d.scope) { EndDialog(hwnd, IDCANCEL as isize);return 1 }
            let id = (wp & 0xffff) as i32;
            match id {
                SEARCH => refresh(d, hwnd),
                LIST => details(d, hwnd),
                CANCEL_JOB => if let Some(r) = selected(d, hwnd) { d.app.manager_cancel(&r); refresh(d, hwnd); },
                CLEAR => { *d.choice.borrow_mut() = Some(Choice::Clear); EndDialog(hwnd, IDOK as isize); }
                RETRY | FOLDER | OPEN | PREVIEW | CHECK | COPY_PATH => if let Some(r) = selected(d, hwnd) {
                    let action = match id {
                        RETRY => ManagerAction::Retry, FOLDER => ManagerAction::Folder,
                        OPEN => ManagerAction::Open, CHECK => ManagerAction::CheckLocal,
                        COPY_PATH => ManagerAction::CopyPath, _ => ManagerAction::Preview,
                    };
                    *d.choice.borrow_mut() = Some(Choice::Action(r, action));
                    EndDialog(hwnd, IDOK as isize);
                }
                IDCANCEL => { EndDialog(hwnd, IDCANCEL as isize); }
                _ => (),
            }
            1
        }
        WM_CLOSE => { EndDialog(hwnd, IDCANCEL as isize); 1 }
        WM_DESTROY => { KillTimer(hwnd, 1); 1 }
        WM_NCDESTROY => { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); 0 }
        _ => 0
    }
}

impl App{
 pub(crate) fn transfer_counts(&self,m:&Model)->Option<(usize,usize)>{
    let g=self.geo.get();if g.w-g.side<405||self.locked.get()||!m.ready||m.demo||m.bot||m.stream||m.me<=0{return None}
    let r=self.resume.try_borrow().ok()?;if !r.loaded||r.aux_blocked{return None}
    let now=date_ui::now();
    let errors=r.file_tools.data.transfer_history.iter().filter(|row|row.phase==Phase::Error&&r.dev_archive.policy.allowed(row.chat)&&now>=row.date&&now.saturating_sub(row.date)<=600).count();drop(r);
    let active=self.transfer_pending_count()+self.book.try_borrow().ok()?.upload_pending_count();
    if active+errors==0{return None}
    Some((active, errors))
 }
 pub(crate) fn transfer_header(&self,m:&Model)->Option<(String,[i32;4])>{
    let (active,errors)=self.transfer_counts(m)?;
    Some((format!("Передачи: {active} активных, {errors} недавних ошибок"),self.header_buttons(m).transfer))
 }
 pub(crate) unsafe fn transfer_header_click(&self,x:i32,y:i32)->bool{
    if self.panel.open()||self.picker_open()||self.contact_is_open(){return false}
    let hit = (10..46).contains(&y) && self.model.try_borrow().is_ok_and(|m| {
        self.transfer_counts(&m).is_some() && crate::composer_geometry::contains(self.header_buttons(&m).transfer, x, y)
    });
    if hit{self.transfer_manager();}hit
 }
 pub unsafe fn transfer_manager(&self){ self.transfer_manager_at(None); }
 pub(crate) unsafe fn transfer_manager_at(&self, key: Option<u64>){
  let Some(scope)=self.transfers_scope()else{self.alert("Менеджер передач доступен в авторизованном обычном профиле.");return};
  loop{
   if self.transfers_scope().as_ref()!=Some(&scope){return}
   let d=Dialog{app:self,scope:scope.clone(),rows:RefCell::new(Vec::new()),choice:RefCell::new(None),initial:Cell::new(key),building:Cell::new(false)};
   let template=[STYLE,0,0,0,0,0];self.busy.set(true);
   let rv=DialogBoxIndirectParamW(GetModuleHandleW(null()),template.as_ptr().cast(),self.hwnd,Some(proc),(&d as *const Dialog)as isize);
   if IsWindow(self.hwnd)!=0&&IsWindowEnabled(self.hwnd)==0{EnableWindow(self.hwnd,1);}
   self.busy.set(self.locked.get());if self.transfers_scope().as_ref()!=Some(&scope){return}
   match d.choice.into_inner(){Some(Choice::Action(r,a))=>{self.manager_request(r,a);return},Some(Choice::Clear)=>{if self.approve("Очистить историю передач","Удалить только локальный список завершённых передач этого профиля? Загруженные файлы, кэш и переписка не изменятся.","Очистить"){if self.transfers_scope().as_ref()==Some(&scope){self.manager_clear_history();}}},None=>{if rv==-1{self.alert("Не удалось открыть менеджер передач.");}return}}
  }
 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_controls_fit_at_fractional_dpi() {
        for dpi in [96, 120, 144, 168, 192] {
            for (w, h) in [(488, 350), (640, 400), (730, 455), (1280, 800), (1440, 900)] {
                let w = crate::gdi::scale(w, dpi);
                let h = crate::gdi::scale(h, dpi);
                let mut boxes = Vec::<[i32; 4]>::new();
                layout(w, h, dpi, |id, [x, y, width, height]| {
                    assert!(x >= 0 && y >= 0 && width > 0 && height > 0);
                    assert!(x + width <= w && y + height <= h, "control {id}");
                    for &[l, t, a, b] in &boxes {
                        assert!(x >= l + a || x + width <= l || y >= t + b || y + height <= t,
                            "overlap at {id}, {w}x{h}@{dpi}");
                    }
                    boxes.push([x, y, width, height]);
                });
                assert_eq!(boxes.len(), COMMANDS.len() + 4);
            }
        }
    }
}
