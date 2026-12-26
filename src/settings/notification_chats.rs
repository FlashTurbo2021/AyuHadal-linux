//! Selection is staged independently of the visible search results. The owner
//! consumes only responses to this dialog's own explicit Telegram request.
use super::notice_dialog::{
    allowed, button, caption, checked, control, edit, label, large, Form, Size,
};
use super::*;
use crate::notice_data::{safe_text, Prefs, FILTER_LIMIT};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const RESULTS: u32 = WM_APP + 10;
const MAX_REMOTE: usize = 50;
const SEARCH_OP: &str = "notice_chat_selection";
#[derive(Default)]
pub(super) struct Request {
    hwnd: HWND,
    profile: String,
    generation: u64,
    pending: bool,
    result: Option<Result<Vec<i64>, ()>>,
}
impl App {
    pub(crate) unsafe fn notice_chat_search_event(&self, v: &Value) -> bool {
        let ex = &v["@extra"];
        if ex["op"] != SEARCH_OP {
            return false;
        }
        let mut req = self.panel.notice_query.borrow_mut();
        if req.hwnd.is_null()
            || !req.pending
            || ex["request"].as_u64() != Some(req.generation)
            || !allowed(self, &req.profile, true)
        {
            return true;
        }
        req.pending = false;
        req.result = Some(if v["@type"] == "chats" {
            v["chat_ids"]
                .as_array()
                .map(|ids| {
                    ids.iter()
                        .take(MAX_REMOTE)
                        .map(crate::live::number)
                        .filter(|&id| id != 0 && !crate::secret_data::is_secret(id))
                        .collect()
                })
                .ok_or(())
        } else {
            Err(())
        });
        PostMessageW(req.hwnd, RESULTS, 0, 0);
        true
    }
}

const QUERY: i32 = 100;
const NETWORK: i32 = 101;
const ONLY: i32 = 102;
const LIST: i32 = 103;
const STATUS: i32 = 104;
const COUNT: i32 = 105;
const HINT: i32 = 106;
const TIMEOUT: usize = 2;
const LOCAL_LIMIT: usize = 500;

impl Request {
    fn clear(&mut self) {
        self.hwnd = null_mut();
        self.generation = self.generation.wrapping_add(1).max(1);
        self.profile.clear();
        self.pending = false;
        self.result = None;
    }
}

struct Entry {
    id: i64,
    title: String,
    folded: String,
}
fn entries(m: &Model, chosen: &BTreeSet<i64>) -> Vec<Entry> {
    let mut names = BTreeMap::new();
    let mut protected = 0;
    for c in &m.chats {
        let Some(d) = c.real.as_ref() else { continue };
        if d.id == 0
            || crate::secret_data::is_secret(d.id)
            || matches!(d.kind.as_str(), "secret" | "saved")
        {
            continue;
        }
        let title = if c.private {
            protected += 1;
            format!("Защищённый чат · №{protected}")
        } else {
            safe_text(c.name.trim(), 88)
        };
        if !title.trim().is_empty() {
            names.insert(d.id, title);
        }
    }
    let mut missing = 0;
    for &id in chosen {
        if id == 0 || crate::secret_data::is_secret(id) {
            continue;
        }
        names.entry(id).or_insert_with(|| {
            missing += 1;
            format!("Название не загружено · чат №{missing}")
        });
    }
    let mut items: Vec<_> = names
        .into_iter()
        .map(|(id, title)| Entry {
            id,
            folded: title.to_lowercase(),
            title,
        })
        .collect();
    items.sort_unstable_by(|a, b| {
        chosen
            .contains(&b.id)
            .cmp(&chosen.contains(&a.id))
            .then_with(|| a.folded.cmp(&b.folded))
            .then_with(|| a.id.cmp(&b.id))
    });
    items
}

#[derive(Default)]
struct Selection {
    chosen: BTreeSet<i64>,
    visible: Vec<i64>,
    rows: Vec<Entry>,
    remote: BTreeSet<i64>,
}
impl Selection {
    /// Replace the selection on the visible page only. A different search or
    /// a previously unavailable chat must never silently erase prior choices.
    fn stage(&mut self, indices: &[i32]) -> bool {
        if indices
            .iter()
            .any(|&i| i < 0 || i as usize >= self.visible.len())
        {
            return false;
        }
        let on_page = self
            .visible
            .iter()
            .filter(|id| self.chosen.contains(id))
            .count();
        if self.chosen.len() - on_page + indices.len() > FILTER_LIMIT {
            return false;
        }
        for id in &self.visible {
            self.chosen.remove(id);
        }
        for &i in indices {
            self.chosen.insert(self.visible[i as usize]);
        }
        true
    }
    fn matches<'a>(&'a self, query: &str, only: bool) -> Vec<&'a Entry> {
        let q = crate::nav_data::PreparedQuery::new(query);
        let visible = |row: &&Entry| !only || self.chosen.contains(&row.id);
        let mut rows = Vec::new();
        if !self.remote.is_empty() {
            rows.extend(
                self.rows
                    .iter()
                    .filter(visible)
                    .filter(|r| self.remote.contains(&r.id)),
            );
        }
        let limit = if only { FILTER_LIMIT } else { LOCAL_LIMIT + 1 };
        rows.extend(
            self.rows
                .iter()
                .filter(visible)
                .filter(|r| !self.remote.contains(&r.id) && q.score_folded(&r.folded, "").is_some())
                .take(limit - rows.len()),
        );
        rows
    }
}

// Keep native list semantics, including Ctrl/Space and screen-reader access.
// The check mark makes each choice distinguishable even between adjacent rows.
unsafe extern "system" fn list_style(
    h: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    _: usize,
) -> isize {
    use crate::{
        gdi::{outlined, rgb, scale},
        visual_system::tone,
    };
    use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};
    if msg == WM_NCDESTROY {
        windows_sys::Win32::UI::Shell::RemoveWindowSubclass(h, Some(list_style), id);
    }
    if msg != WM_DRAWITEM || wp != LIST as usize || lp == 0 {
        return DefSubclassProc(h, msg, wp, lp);
    }
    let d = &*(lp as *const DRAWITEMSTRUCT);
    if d.itemID == u32::MAX || d.hwndItem != GetDlgItem(h, LIST) {
        return 1;
    }
    let mut name = [0u16; 181];
    let length = SendMessageW(d.hwndItem, LB_GETTEXTLEN, d.itemID as usize, 0);
    if length < 0 || length as usize >= name.len() {
        return 1;
    }
    if SendMessageW(
        d.hwndItem,
        LB_GETTEXT,
        d.itemID as usize,
        name.as_mut_ptr() as isize,
    ) != length
    {
        return 1;
    }
    let dc = d.hDC;
    let saved = SaveDC(dc);
    let dpi = GetDpiForWindow(h).max(96) as i32;
    let s = |n| scale(n, dpi);
    let selected = d.itemState & ODS_SELECTED != 0;
    let bg = if selected { tone::PICKED } else { tone::FIELD };
    let row = d.rcItem;
    SetDCBrushColor(dc, rgb(bg));
    FillRect(dc, &row, GetStockObject(DC_BRUSH));
    let side = s(if large() { 18 } else { 16 });
    let y = (row.top + row.bottom - side) / 2;
    let mut mark = RECT {
        left: row.left + s(9),
        top: y,
        right: row.left + s(9) + side,
        bottom: y + side,
    };
    outlined(
        dc,
        mark,
        s(5),
        if selected { tone::ACCENT } else { bg },
        bg,
        tone::SOFT,
        if selected { 0 } else { s(1) },
    );
    SetBkMode(dc, TRANSPARENT as i32);
    SelectObject(dc, SendMessageW(d.hwndItem, WM_GETFONT, 0, 0) as HFONT);
    if selected {
        SetTextColor(dc, rgb(tone::ON_ACCENT));
        DrawTextW(
            dc,
            w!("✓"),
            1,
            &mut mark,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOCLIP,
        );
    }
    let mut text = RECT {
        left: mark.right + s(9),
        right: row.right - s(8),
        ..row
    };
    SetTextColor(dc, rgb(tone::INK));
    DrawTextW(
        dc,
        name.as_ptr(),
        length as i32,
        &mut text,
        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
    if d.itemState & ODS_FOCUS != 0 {
        DrawFocusRect(dc, &row);
    }
    RestoreDC(dc, saved);
    1
}
struct Choose<'a> {
    app: &'a App,
    profile: &'a str,
    selection: RefCell<Selection>,
}
impl Choose<'_> {
    unsafe fn count(&self, h: HWND) {
        caption(
            h,
            COUNT,
            &format!("Выбрано {}", self.selection.borrow().chosen.len()),
        );
    }
    unsafe fn fill(&self, h: HWND, message: &str) {
        let query = get_text(GetDlgItem(h, QUERY));
        let only = checked(h, ONLY);
        let list = GetDlgItem(h, LIST);
        let selected = self.selection.borrow();
        let mut rows = selected.matches(&query, only);
        let more = !only && rows.len() > LOCAL_LIMIT;
        if more {
            rows.truncate(LOCAL_LIMIT)
        }
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        let mut visible = Vec::with_capacity(rows.len());
        let mut failed = false;
        for row in rows {
            let i = SendMessageW(
                list,
                LB_ADDSTRING,
                0,
                accounts::wide(&row.title).as_ptr() as isize,
            );
            if i < 0 {
                failed = true;
                break;
            }
            visible.push(row.id);
            if selected.chosen.contains(&row.id) {
                SendMessageW(list, LB_SETSEL, 1, i);
            }
        }
        let empty = visible.is_empty();
        drop(selected);
        self.selection.borrow_mut().visible = visible;
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, null(), 1);
        self.count(h);
        let searching = self.app.panel.notice_query.borrow().pending;
        EnableWindow(
            GetDlgItem(h, NETWORK),
            i32::from(!query.trim().is_empty() && !only && !searching),
        );
        caption(
            h,
            STATUS,
            if failed {
                "Часть списка недоступна. Уточни запрос."
            } else if !message.is_empty() {
                message
            } else if searching {
                "Ищу в Telegram…"
            } else if more {
                "Первые 500 чатов. Уточни запрос."
            } else if empty && only {
                "Среди выбранных нет совпадений."
            } else if empty && query.trim().is_empty() {
                "Нет загруженных чатов. Попробуй поиск в Telegram."
            } else if empty {
                "Нет совпадений. Попробуй поиск в Telegram."
            } else {
                "Выбирай чаты щелчком или пробелом."
            },
        );
    }
    unsafe fn stage(&self, h: HWND) {
        let list = GetDlgItem(h, LIST);
        let count = SendMessageW(list, LB_GETSELCOUNT, 0, 0);
        if count < 0 || count as usize > FILTER_LIMIT {
            self.fill(h, "Выбрано слишком много чатов.");
            return;
        }
        let mut indices = vec![0i32; count as usize];
        if count > 0
            && SendMessageW(
                list,
                LB_GETSELITEMS,
                indices.len(),
                indices.as_mut_ptr() as isize,
            ) != count
        {
            self.fill(h, "Не удалось обновить выбор. Попробуй ещё раз.");
            return;
        }
        let valid = self.selection.borrow_mut().stage(&indices);
        if !valid {
            self.fill(h, &format!("Можно выбрать не более {FILTER_LIMIT} чатов."));
        } else if checked(h, ONLY) {
            self.fill(h, "");
        } else {
            self.count(h);
        }
    }
    unsafe fn reset_query(&self, h: HWND) {
        KillTimer(h, TIMEOUT);
        self.app.panel.notice_query.borrow_mut().clear();
        self.selection.borrow_mut().remote.clear();
    }
    unsafe fn search(&self, h: HWND) {
        let text = get_text(GetDlgItem(h, QUERY));
        let query = text.trim();
        if query.is_empty() || checked(h, ONLY) || !self.valid() {
            return;
        }
        self.reset_query(h);
        let request = {
            let mut r = self.app.panel.notice_query.borrow_mut();
            r.hwnd = h;
            r.profile = self.profile.into();
            r.pending = true;
            r.generation
        };
        if SetTimer(h, TIMEOUT, 12000, None) == 0
            || !self.app.send(
                json!({"@type":"searchChatsOnServer","query":query,"limit":MAX_REMOTE,
                "@extra":{"op":SEARCH_OP,"request":request}}),
            )
        {
            self.reset_query(h);
            self.fill(h, "Поиск в Telegram недоступен. Попробуй ещё раз.");
            return;
        }
        self.fill(h, "");
    }
    unsafe fn received(&self, h: HWND) {
        let result = {
            let mut r = self.app.panel.notice_query.borrow_mut();
            if r.hwnd != h {
                return;
            }
            r.result.take()
        };
        let Some(result) = result else { return };
        self.reset_query(h);
        let Ok(ids) = result else {
            self.fill(h, "Поиск в Telegram недоступен. Попробуй ещё раз.");
            return;
        };
        let mut state = self.selection.borrow_mut();
        state.rows = entries(&self.app.model.borrow(), &state.chosen);
        state.remote = ids.into_iter().collect();
        let available = state
            .rows
            .iter()
            .filter(|r| state.remote.contains(&r.id))
            .count();
        let total = state.remote.len();
        drop(state);
        let message = if total == 0 {
            "В Telegram совпадений нет.".to_string()
        } else if available < total {
            format!(
                "Найдено в Telegram {available} · нет доступа к {}",
                total - available
            )
        } else {
            format!("Из Telegram добавлено в список {available}")
        };
        self.fill(h, &message);
    }
}
impl Form for Choose<'_> {
    fn owner(&self) -> HWND {
        self.app.hwnd
    }
    fn valid(&self) -> bool {
        allowed(self.app, self.profile, true)
    }
    fn title(&self) -> &'static str {
        "Выбранные чаты для уведомлений"
    }
    fn dimensions(&self) -> (i32, i32) {
        if large() {
            (556, 394)
        } else {
            (500, 370)
        }
    }
    unsafe fn build(&self, h: HWND) -> Option<HWND> {
        label(h, HINT, "Поиск по всем папкам")?;
        let q = edit(h, QUERY, "", 0, 100)?;
        SendMessageW(q, EM_SETCUEBANNER, 1, w!("Имя или название") as isize);
        button(h, NETWORK, "Поиск в Telegram", BS_PUSHBUTTON)?;
        button(h, ONLY, "Показать выбранные", BS_AUTOCHECKBOX)?;
        label(h, COUNT, "")?;
        let paint = if !crate::visual_system::high_contrast()
            && SetWindowSubclass(h, Some(list_style), LIST as usize, 0) != 0
        {
            (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32
        } else {
            0
        };
        control(
            h,
            LIST,
            w!("LISTBOX"),
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | paint
                | (LBS_MULTIPLESEL | LBS_NOINTEGRALHEIGHT | LBS_NOTIFY) as u32,
            WS_EX_CLIENTEDGE,
        )?;
        label(h, STATUS, "")?;
        self.fill(h, "");
        Some(q)
    }
    unsafe fn layout(&self, s: Size) {
        let h = s.h;
        let text = if large() { 24 } else { 20 };
        let search = if large() { 32 } else { 28 };
        let net = if large() { 178 } else { 152 };
        let top = 10 + text;
        s.put(HINT, 12, 8, s.w - 24, text);
        s.put(QUERY, 12, top, s.w - net - 30, search);
        s.put(NETWORK, s.w - 12 - net, top, net, search);
        s.put(ONLY, 12, top + search + 4, s.w - 24, text);
        let list_y = top + search + text + 8;
        let bottom = s.footer() - text - 10;
        s.put(LIST, 12, list_y, s.w - 24, bottom - list_y);
        let height = crate::gdi::scale(
            if large() { 30 } else { 26 },
            GetDpiForWindow(h).max(96) as i32,
        );
        SendDlgItemMessageW(h, LIST, LB_SETITEMHEIGHT, 0, height as isize);
        s.put(STATUS, 12, bottom + 4, s.w - 24, text);
        s.put(COUNT, 12, s.footer() + 5, s.buttons_left() - 16, text);
    }
    unsafe fn command(&self, h: HWND, id: i32, code: u32) {
        match id {
            IDOK if GetFocus() == GetDlgItem(h, QUERY) => {
                if !self.selection.borrow().visible.is_empty() {
                    SetFocus(GetDlgItem(h, LIST));
                } else if IsWindowEnabled(GetDlgItem(h, NETWORK)) != 0 {
                    SetFocus(GetDlgItem(h, NETWORK));
                }
            }
            IDOK => {
                EndDialog(h, IDOK as isize);
            }
            QUERY if code == EN_CHANGE as u32 => {
                self.reset_query(h);
                self.fill(h, "");
            }
            NETWORK => self.search(h),
            ONLY => {
                self.reset_query(h);
                self.fill(h, "");
            }
            LIST if code == LBN_SELCHANGE as u32 => self.stage(h),
            _ => {}
        }
    }
    unsafe fn event(&self, h: HWND, msg: u32, wp: usize) -> isize {
        match msg {
            RESULTS => {
                self.received(h);
                1
            }
            WM_TIMER if wp == TIMEOUT => {
                if self.app.panel.notice_query.borrow().pending {
                    self.reset_query(h);
                    self.fill(h, "Telegram не ответил. Попробуй ещё раз.");
                }
                1
            }
            _ => 0,
        }
    }
}
impl App {
    pub(crate) unsafe fn notice_chats_dialog(&self, profile: &str, old: &Prefs) -> Option<Prefs> {
        if !allowed(self, profile, true) {
            return None;
        }
        let chosen = old.selected().collect();
        let rows = entries(&self.model.borrow(), &chosen);
        let f = Choose {
            app: self,
            profile,
            selection: RefCell::new(Selection {
                chosen,
                rows,
                ..Default::default()
            }),
        };
        let applied = f.run();
        self.panel.notice_query.borrow_mut().clear();
        if !applied || !f.valid() {
            return None;
        }
        let mut prefs = old.clone();
        prefs
            .set_selected(f.selection.into_inner().chosen)
            .then_some(prefs)
    }
}

#[test]
fn notification_selection_survives_search_cancel_lock_and_stale_answers() {
    unsafe {
        let app = super::tests::synthetic_settings();
        let (session, commands, _events) = network::memory_session();
        app.session.replace(Some(session));
        app.resume.borrow_mut().loaded = true;
        let old = Prefs::parse(&json!({"selected":[98293761]}));
        app.resume.borrow_mut().notices = old.clone();
        let add = |id: i64, title: &str, kind: &str, private: bool| {
            let real = crate::dialogs::Dialog {
                id,
                title: title.into(),
                kind: kind.into(),
                unread: 0,
                preview: String::new(),
                date: 0,
                order: 0,
                can_send: false,
            };
            app.model.borrow_mut().chats.push(crate::model::Chat {
                real: Some(real),
                name: title.into(),
                private,
                ..Default::default()
            });
        };
        add(111, "Планы", "group", false);
        add(112, "Личные заметки", "group", false);
        add(113, "Рабочая группа", "group", false);
        add(114, "Новости в архиве", "channel", false);
        add(115, "Исключить секретный чат", "secret", false);
        add(116, "Исключить избранное", "saved", false);
        add(117, "Скрытая группа", "channel", true);
        let original = crate::visual_system::text_scale();
        crate::visual_system::set_text_scale(130);
        let chosen = old.selected().collect();
        let rows = entries(&app.model.borrow(), &chosen);
        assert!(rows.iter().all(|e| !e.title.contains("98293761")
            && !e.title.contains("Исключить")
            && !e.title.contains("Скрытая")));
        assert!(rows.iter().any(|e| e.title.contains("не загружено")));
        let f = Choose {
            app: &app,
            profile: "synthetic",
            selection: RefCell::new(Selection {
                chosen,
                rows,
                ..Default::default()
            }),
        };
        let h = notice_dialog::specimen(&f);
        let mark = |chat| {
            let i = f
                .selection
                .borrow()
                .visible
                .iter()
                .position(|&id| id == chat)
                .unwrap();
            assert_ne!(
                SendDlgItemMessageW(h, LIST, LB_SETSEL, 1, i as isize),
                LB_ERR as isize
            );
            f.command(h, LIST, LBN_SELCHANGE as u32);
        };
        let query = |text: &str| {
            caption(h, QUERY, text);
            f.command(h, QUERY, EN_CHANGE as u32);
        };
        for id in [111, 112, 113] {
            mark(id)
        }
        notice_dialog::snapshot(h, "settings-chats-130");
        query("АРХИВЕ");
        assert_eq!(f.selection.borrow().visible, vec![114]);
        mark(114);
        assert!(commands.try_recv().is_err());
        f.search(h);
        let req = commands.try_recv().unwrap();
        assert_eq!(req["@type"], "searchChatsOnServer");
        assert_eq!(req["query"], "АРХИВЕ");
        assert!(req["@extra"].get("query").is_none());
        query("вне списка");
        f.search(h);
        let next = commands.try_recv().unwrap();
        let answer =
            |r: &Value, id: i64| json!({"@type":"chats","chat_ids":[id],"@extra":r["@extra"]});
        assert!(app.notice_chat_search_event(&answer(&req, 112)));
        assert!(app.panel.notice_query.borrow().pending);
        add(118, "Результат Telegram", "group", false);
        assert!(app.notice_chat_search_event(&answer(&next, 118)));
        f.received(h);
        assert_eq!(f.selection.borrow().visible, vec![118]);
        mark(118);
        query("");
        let chosen = f.selection.borrow().chosen.clone();
        assert_eq!(chosen, BTreeSet::from([111, 112, 113, 114, 118, 98293761]));
        assert_eq!(SendDlgItemMessageW(h, LIST, LB_GETSELCOUNT, 0, 0), 6);
        let mut applied = old.clone();
        assert!(applied.set_selected(chosen));
        assert_eq!(Prefs::parse(&applied.value()), applied);
        assert_ne!(old, applied);
        app.model.borrow_mut().stream = true;
        assert!(!f.valid());
        app.model.borrow_mut().stream = false;
        app.locked.set(true);
        assert!(!f.valid());
        app.locked.set(false);
        assert_ne!(DestroyWindow(h), 0);
        unsafe fn unselect(h: HWND) {
            SendDlgItemMessageW(h, LIST, LB_SETSEL, 0, -1);
            SendMessageW(
                h,
                WM_COMMAND,
                LIST as usize | ((LBN_SELCHANGE as usize) << 16),
                GetDlgItem(h, LIST) as isize,
            );
        }
        notice_dialog::exercise(unselect, IDCANCEL);
        assert!(app.notice_chats_dialog("synthetic", &old).is_none());
        notice_dialog::exercise(unselect, IDOK);
        assert_eq!(
            app.notice_chats_dialog("synthetic", &old).unwrap().count(),
            0
        );
        assert_eq!(app.resume.borrow().notices, old);
        crate::visual_system::set_text_scale(original);
        app.session.take();
        DestroyWindow(app.hwnd);
    }
}
#[test]
fn notification_selection_never_drops_hidden_chats_at_the_limit() {
    let mut s = Selection {
        chosen: (1..=FILTER_LIMIT as i64).collect(),
        visible: vec![1, 5000],
        ..Default::default()
    };
    assert!(!s.stage(&[0, 1]));
    assert!(s.chosen.contains(&1) && !s.chosen.contains(&5000));
    assert!(s.stage(&[1]));
    assert!(s.chosen.contains(&5000) && !s.chosen.contains(&1));
    assert_eq!(s.chosen.len(), FILTER_LIMIT);
}
