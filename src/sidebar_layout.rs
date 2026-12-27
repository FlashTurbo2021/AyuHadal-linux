//! Shared logical geometry for paint, pointer, keyboard focus and MSAA.
use crate::{gdi::Geo, model::Model, visual_system::text_scale, App};
pub const RAIL: i32 = 72;
pub const SEARCH_Y: i32 = 6;
pub const SEARCH_H: i32 = 34;
pub const FILTER_Y: i32 = 42;
pub const FILTER_H: i32 = 24;
pub const ARCHIVE_Y: i32 = 68;
pub const ARCHIVE_H: i32 = 50;
const FIRST: i32 = 46;
const STEP: i32 = 52;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailAction {
    Settings,
    Folder(i32),
    More,
    Account,
    Update,
}
#[derive(Clone, Copy, Debug)]
pub struct RailItem<'a> {
    pub action: RailAction,
    pub title: &'a str,
    pub rect: [i32; 4],
    pub selected: bool,
}

pub fn account(g: Geo) -> [i32; 4] {
    [4, g.h - 82, RAIL - 8, 76]
}
pub fn update(g: Geo) -> [i32; 4] {
    [6, g.h - 124, RAIL - 12, 36]
}
pub fn settings() -> [i32; 4] {
    [8, 3, RAIL - 16, 40]
}
pub fn search_clear(g: Geo) -> [i32; 4] {
    let w = match g.side - RAIL {
        312.. => 94,
        276.. => 76,
        _ => 36,
    };
    [g.side - 8 - w, SEARCH_Y, w, SEARCH_H]
}
pub fn search_field(g: Geo) -> [i32; 4] {
    let x = RAIL + 40;
    let h = if text_scale() >= 125 { 26 } else { 22 };
    [x, SEARCH_Y + (SEARCH_H - h) / 2, (search_clear(g)[0] - x - 2).max(24), h]
}
pub fn short_search(g: Geo, topics: bool) -> bool {
    let target = if topics { 134 } else { 112 };
    search_field(g)[2] * 100 < target * i32::from(text_scale())
}
pub fn search_empty(a: &App, m: &Model) -> bool {
    if a.nav.open.get() {
        a.nav.query.borrow().is_empty()
    } else if m.find.tab_mode {
        m.find.tab_query.is_empty()
    } else {
        m.query.is_empty()
    }
}
pub fn search_command(a: &App, m: &Model) -> bool {
    !a.nav.open.get()
        && !m.find.active
        && m.query.is_empty()
        && m.ready
        && !m.stream
        && !m.demo
        && !m.selected().is_some_and(|c| c.private)
}
pub fn aux_hit(a: &App, x: i32, y: i32) -> bool {
    use crate::composer_geometry::contains;
    let g = a.geo.get();
    if !(RAIL..g.side).contains(&x) {
        return false;
    }
    let m = a.model.borrow();
    if contains(search_clear(g), x, y) {
        return !search_empty(a, &m) || search_command(a, &m);
    }
    if a.nav.open.get() {
        return false;
    }
    if m.find.active {
        return find_hit(g, &m.find, x, y).is_some();
    }
    if global_search(g, &m).is_some_and(|rect| contains(rect, x, y)) {
        return true;
    }
    m.ready
        && !m.bot
        && (m.only_unread || !m.query.is_empty() || m.folders.load_state().failed())
        && contains(footer_primary(g, &m), x, y)
}
pub fn filter_all() -> [i32; 4] {
    [RAIL + 8, FILTER_Y, 46, FILTER_H]
}
pub fn filter_unread(g: Geo) -> [i32; 4] {
    // Keep the filters together when the sidebar is dragged wide.
    let limit = (154 * i32::from(text_scale()) + 99) / 100;
    [RAIL + 58, FILTER_Y, (g.side - RAIL - 66).clamp(1, limit), FILTER_H]
}
pub fn archive(g: Geo) -> [i32; 4] {
    [RAIL + 6, ARCHIVE_Y, g.side - RAIL - 12, ARCHIVE_H]
}
pub fn topic_back() -> [i32; 4] {
    [RAIL + 8, FILTER_Y, 40, 36]
}
pub fn topic_refresh(g: Geo) -> [i32; 4] {
    [g.side - 48, FILTER_Y, 40, 36]
}
pub fn topic_all(g: Geo) -> [i32; 4] {
    [RAIL + 8, 82, g.side - RAIL - 16, 36]
}
pub fn chat_rect(g: Geo, y: i32, height: i32) -> [i32; 4] {
    [RAIL, y, g.side - RAIL, height]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FindHit {
    More,
    Retry,
    Telegram,
    LoadChats,
    Row(usize),
}

#[derive(Clone, Copy)]
pub(crate) struct FindAction {
    pub key: &'static str,
    pub label: &'static str,
    pub short: &'static str,
    pub rect: [i32; 4],
    pub hit: FindHit,
}

pub(crate) fn find_actions(g: Geo, f: &crate::find::Search) -> [Option<FindAction>; 2] {
    if !f.active || f.pending() {
        return [None, None];
    }
    let remote = f.tab_remote_available();
    let more = f.more || f.failed();
    let x = RAIL + 8;
    let w = g.side - RAIL - 16;
    let rw = if more && remote { (w - 64).clamp(92, 144) } else { w };
    let primary = more.then(|| {
        let rect = [x, 86, if remote { w - rw - 4 } else { w }, 32];
        if f.failed() {
            FindAction {
                key: "find-retry",
                label: "Повторить поиск",
                short: "Повторить",
                hit: FindHit::Retry,
                rect,
            }
        } else {
            FindAction {
                key: "find-more", label: "Ещё результаты", short: "Ещё", hit: FindHit::More, rect
            }
        }
    });
    let network = remote.then_some(FindAction {
        key: "find-telegram",
        label: "Поиск в Telegram",
        short: "Telegram",
        hit: FindHit::Telegram,
        rect: [x + w - rw, 86, rw, 32],
    });
    [primary, network]
}
/// A completed page needs only the title. Do not retain an empty action bar.
pub(crate) fn find_top(f: &crate::find::Search) -> i32 {
    if f.limit_reached() || !f.pending() && (f.more || f.failed() || f.tab_remote_available()) {
        crate::model::TOP
    } else if f.status().is_empty() {
        76
    } else {
        96
    }
}
pub(crate) struct FindLines {
    pub title: i32,
    pub line: i32,
    pub separate_date: bool,
}
pub(crate) fn find_lines(g: Geo) -> FindLines {
    let large = text_scale() >= 125;
    FindLines {
        title: if large { 24 } else { 22 },
        line: if large { 22 } else { 19 },
        separate_date: g.side - RAIL < if large { 286 } else { 242 },
    }
}
pub(crate) fn find_row_height(g: Geo, f: &crate::find::Search) -> i32 {
    if !f.has_context() {
        return crate::model::chat_row_height();
    }
    let rows = find_lines(g);
    let padding = if crate::visual_system::compact_density() { 4 } else { 8 };
    rows.title + rows.line * (2 + i32::from(rows.separate_date)) + padding
}
pub(crate) fn find_hit(g: Geo, f: &crate::find::Search, x: i32, y: i32) -> Option<FindHit> {
    if !f.active || !(RAIL..g.side).contains(&x) || y >= g.h {
        return None;
    }
    let top = find_top(f);
    if y >= top {
        let row = ((y - top) / find_row_height(g, f)) as usize;
        return (f.first + row < f.rows.len()).then_some(FindHit::Row(row));
    }
    find_actions(g, f)
        .into_iter()
        .flatten()
        .find(|item| crate::composer_geometry::contains(item.rect, x, y))
        .map(|item| item.hit)
}

/// All chat-header consumers use the same right-to-left stack. Only visible
/// actions reserve space. Calls replace the menu and the topic picker.
#[derive(Clone, Copy)]
pub(crate) struct HeaderButtons {
    pub topic: Option<[i32; 4]>,
    pub menu: Option<[i32; 4]>,
    pub search: Option<[i32; 4]>,
    pub info: Option<[i32; 4]>,
    pub history: Option<[i32; 4]>,
    pub filter: Option<[i32; 4]>,
    pub transfer: [i32; 4],
}

impl HeaderButtons {
    pub(super) fn new(g: Geo, call: bool, forum: bool, menu: bool, history: bool, filter: bool) -> Self {
        let topic = (!call && forum).then(|| {
            let width = if g.w - g.side < 520 { 72 } else { 96 };
            [g.w - 12 - width, 10, width, 36]
        });
        let mut right = if call {
            g.w - 150
        } else {
            topic.map_or(g.w - 10, |rect| rect[0] - 6)
        };
        let mut button = || {
            let rect = [right - 34, 10, 34, 36];
            right -= 40;
            rect
        };
        Self {
            topic,
            menu: (!call && menu).then(&mut button),
            search: None,
            info: None,
            history: history.then(&mut button),
            filter: filter.then(&mut button),
            transfer: button(),
        }
    }

    pub fn content_end(self, transferring: bool) -> i32 {
        // Leave eight logical pixels between the last title glyph and a button.
        self.transfer[0] + if transferring { -8 } else { 32 }
    }
}

impl App {
    pub(crate) fn header_buttons(&self, m: &Model) -> HeaderButtons {
        let selected = m.selected();
        let forum = selected.is_some_and(|c| {
            c.forum.scope.is_some() || (!m.bot && m.ready && m.is_forum(m.active))
        });
        let g = self.geo.get();
        let call = self.call_control_visible();
        let active = m.ready && !m.demo && !m.stream && m.current_id().is_some();
        HeaderButtons::new(
            g, call, forum, active && !m.bot,
            self.history_header_available(m)
                && !(forum && !call && self.nav_can_back() && !self.nav_seek_active()
                    && selected.and_then(|c|c.forum.scope.as_ref()).is_some_and(|s|s.discussion())),
            self.reading_filter_button(m),
        ).with_commands(g, active && !call, active && !m.bot)
    }

    pub(crate) fn header_content_end(&self, m: &Model) -> i32 {
        self.header_buttons(m).content_end(self.transfer_counts(m).is_some()).max(self.geo.get().side)
    }
}

/// Two distinct baselines. An unread counter consumes only preview space,
/// so a three-digit value never shifts the title or the avatar.
#[derive(Clone, Copy, Debug)]
pub struct ChatLayout {
    pub avatar: [i32; 3],
    pub title: [i32; 4],
    pub preview: [i32; 4],
    pub time: Option<[i32; 4]>,
    pub right: i32,
}
pub fn chat_layout(g: Geo, y: i32, height: i32, has_time: bool) -> ChatLayout {
    let w = g.side - RAIL;
    let (pad, diameter, gap): (i32, i32, i32) = if w < 212 {
        (12, 32, 8)
    } else if w < 268 {
        (12, 36, 8)
    } else {
        (14, 42, 10)
    };
    let diameter = diameter.min(height - 8).min(crate::model::chat_row_height() - 8);
    let x = RAIL + pad + diameter + gap;
    let right = g.side - pad;
    let scale = i32::from(text_scale());
    let tw = (35 * scale + 99) / 100 + 2;
    let (title_h, preview_h) = if scale >= 125 { (24, 22) } else { (22, 20) };
    let ty = y + (height - title_h - preview_h) / 2;
    let time = (has_time && right - x - tw - 8 >= 112).then_some([right - tw, ty, tw, title_h]);
    let end = time.map_or(right, |r| r[0] - 8);
    ChatLayout {
        avatar: [RAIL + pad, y + (height - diameter) / 2, diameter],
        title: [x, ty, (end - x).max(1), title_h],
        preview: [x, ty + title_h, right - x, preview_h],
        time,
        right,
    }
}

pub(crate) fn no_preview(m: &Model, i: usize) -> bool {
    let c = &m.chats[i];
    !m.stream
        && !c.events.any()
        && c.tag.is_empty()
        && c.real.as_ref().is_some_and(|d| d.preview.is_empty())
}
pub fn chat_time(m: &Model, i: usize) -> &str {
    let c = &m.chats[i];
    if m.stream {
        ""
    } else if c.real.is_some() {
        &c.tag
    } else {
        m.messages(i).next().map_or("", |r| r.0)
    }
}
pub fn chat_label(m: &Model, i: usize) -> String {
    if m.stream {
        return "Чат".into();
    }
    let c = &m.chats[i];
    let mut label = c.name.clone();
    if let Some(d) = &c.real {
        match d.kind.as_str() {
            "group" => label.push_str(" · группа"),
            "channel" => label.push_str(" · канал"),
            "private" if m.bot_users.contains(&c.peer_user) => label.push_str(" · бот"),
            _ => {}
        }
        if m.verified_chat(d.id) {
            label.push_str(" · подтверждено");
        }
        if m.chat_status(c).is_some() {
            label.push_str(" · эмодзи-статус");
        }
        if c.positions.pinned(m.folders.active) {
            label.push_str(" · закреплён");
        }
    }
    let time = chat_time(m, i);
    if !time.is_empty() {
        label.push_str(" · ");
        label.push_str(time);
    }
    if c.unread > 0 {
        label.push_str(&format!(" · непрочитанных {}", c.unread));
    } else if c.marked {
        label.push_str(" · не прочитано");
    }
    for topic in m.sidebar_topic_previews(i).iter().flatten() {
        label.push_str(" · ");
        label.push_str(topic.name);
        if topic.closed {
            label.push_str(", закрыта");
        }
        if topic.pinned {
            label.push_str(", закреплена");
        }
    }
    label
}
pub fn account_label(a: &App, m: &Model) -> String {
    let mut title = if m.stream {
        "Стрим-маска включена".to_owned()
    } else {
        let kind = if m.bot { "Бот" } else { "Личный профиль" };
        if m.profile.is_empty() {
            kind.into()
        } else {
            format!("{kind} · {}", m.profile)
        }
    };
    title.push_str("\nTelegram · ");
    title.push_str(a.account_ui.connection());
    title.push_str(if m.current_id().is_some_and(|id| a.reading_hidden(m,id)) {
        "\nНе помечать прочитанным"
    } else {
        "\nОбычное чтение"
    });
    title.push_str("\nВыбрать профиль или режим");
    title
}

pub(crate) unsafe fn detail(a: &App, x: i32, y: i32, key: Option<&str>) -> Option<([i32; 2], String)> {
    use crate::{
        composer_geometry::contains,
        gdi::{Pen, NAME},
        model::{chat_row_height, TOP},
    };
    use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
    if a.locked.get() || a.busy.get() || a.panel.open() || a.picker_open() || a.contact_is_open() {
        return None;
    }
    let g = a.geo.get();
    let m = a.model.try_borrow().ok()?;
    if x < RAIL {
        if contains(settings(), x, y) {
            return Some(([RAIL + 4, 12], "Настройки".into()));
        }
        // The native file tooltip already handles the account and folders
        // on pointer hover. Supply the same private-safe data on focus.
        let k = key?;
        if k == "connection-mode" && m.ready && !m.demo {
            return Some(([RAIL + 4, (g.h - 132).max(0)], account_label(a, &m)));
        }
        if k == "folders" {
            return Some(([RAIL + 4, y], "Управление папками и все папки".into()));
        }
        if k.starts_with("folder:") {
            let item = items(g, &m, a.update_button_visible()).into_iter().find(|r| contains(r.rect, x, y))?;
            return Some(([RAIL + 4, y], item.title.into()));
        }
        return None;
    }
    if x >= g.side {
        if let Some((cmd, [x, ..])) = a.header_command(x, y) {
            return Some(([x, crate::model::HEAD], cmd.label(a)));
        }
        if m.selected().is_some()
            && (0..crate::model::HEAD).contains(&y)
            && x < a.header_content_end(&m)
            && (key == Some("profile")
                || key.is_none()
                    && !m.stream
                    && m.selected()
                        .is_some_and(|c| c.forum.active != 0 || c.forum.scope.is_some() || !c.send_as.is_null()))
        {
            return Some(([g.side + 12, crate::model::HEAD], crate::view::header_label(a, &m)));
        }
        return None;
    }
    if m.stream {
        return None;
    }
    if m.find.active && !a.nav.open.get() {
        let top = find_top(&m.find);
        if y < top {
            if let Some(item) = find_actions(g, &m.find).into_iter().flatten().find(|r| contains(r.rect, x, y)) {
                let name =
                    if item.hit == FindHit::Telegram { "Поиск в Telegram · Ctrl+Enter" } else { item.label };
                return Some(([RAIL + 8, top], name.into()));
            }
            if y >= FILTER_Y {
                return Some(([RAIL + 8, top], m.find.full_label()));
            }
            return None;
        }
        let FindHit::Row(row) = find_hit(g, &m.find, x, y)? else { return None };
        let item = m.find.rows.get(m.find.first + row)?;
        return Some(([RAIL + 8, top + (row as i32 + 1) * find_row_height(g, &m.find)], item.accessible_name(&m)));
    }
    if a.nav.open.get() {
        if y < TOP {
            return None;
        }
        let h = crate::navigation::topic_row_height();
        if key.is_some_and(|k| !k.starts_with("topic:")) {
            return None;
        }
        let index = ((y - TOP) / h) as usize;
        let all = &m.selected()?.forum.topics;
        let offset = a.nav.first.get() + index;
        let query = a.nav.query.borrow();
        let topic = if query.is_empty() {
            all.get(offset)
        } else {
            all.iter().filter(|t| t.matches_folded(&query)).nth(offset)
        }?;
        let mut label = topic.accessible_name(false);
        if m.current_id()
            .is_some_and(|id| m.topic_previews_allowed(id) && !a.resume.borrow().dev_archive.policy.denied(id))
        {
            if let Some(activity) = topic.activity() {
                label.push('\n');
                label.push_str(activity);
            }
        }
        return Some(([RAIL + 12, TOP + (index as i32 + 1) * h], label));
    }
    let top = m.chat_list_top();
    if y < top {
        return None;
    }
    if empty_query(&m) && (top..top + 96).contains(&y) {
        let label = format!("В папке «{}» нет совпадений.\nПоиск в Telegram", m.folders.title());
        return Some(([RAIL + 8, top + 96], label));
    }
    if key.is_some_and(|k| !k.starts_with("chat:")) {
        return None;
    }
    if m.ready
        && !m.bot
        && (m.only_unread || !m.query.is_empty() || m.folders.load_state().failed())
        && y >= m.more_y(g.h)
    {
        return None;
    }
    let h = chat_row_height();
    let row = (y - top) / h;
    let i = m.filtered().nth(m.first + row as usize)?;
    let time = chat_time(&m, i);
    let mut layout = chat_layout(g, top + row * h, h, !time.is_empty());
    if key.is_none() {
        if !(layout.title[0]..layout.right).contains(&x) {
            return None;
        }
        if !no_preview(&m, i) && !contains(layout.title, x, y) {
            return None;
        }
        let dc = GetDC(a.hwnd);
        if dc.is_null() {
            return None;
        }
        let fonts = a.fonts.borrow();
        let p = Pen { dc, g, fonts: &fonts, underlay: None };
        let title = crate::view::chat_title(&p, a, &m, i, layout);
        layout.title = title.bounds;
        let name = &m.chats[i].name;
        let clipped = title.time_hidden || name.encode_utf16().nth(96).is_some()
            || p.label_width(name, NAME, title.bounds[3]) > title.name_width;
        ReleaseDC(a.hwnd, dc);
        if !clipped || !contains(layout.title, x, y) {
            return None;
        }
    }
    let [tx, ty, _, th] = layout.title;
    let mut name = m.chats[i].name.clone();
    if !time.is_empty() {
        name.push_str(" · ");
        name.push_str(time);
    }
    Some(([tx, ty + th], name))
}

/// Search and load are separate full-width commands on every sidebar.
/// A failed page has room for a reason and a two-line retry label at 130%.
pub fn footer_height(m: &Model) -> i32 {
    (if m.folders.load_state().failed() { 80 } else { 40 })
        + if m.query.is_empty() || empty_query(m) { 0 } else { 34 }
}
pub fn footer_primary(g: Geo, m: &Model) -> [i32; 4] {
    let top = if empty_query(m) { m.chat_list_top() + 102 } else { m.more_y(g.h) };
    [RAIL, top, g.side - RAIL, if m.folders.load_state().failed() { 80 } else { 40 }]
}
pub fn global_search(g: Geo, m: &Model) -> Option<[i32; 4]> {
    if !m.ready || m.bot || m.stream || m.find.active || m.query.is_empty() {
        return None;
    }
    if empty_query(m) {
        Some([RAIL + 8, m.chat_list_top() + 60, g.side - RAIL - 16, 36])
    } else {
        (m.more_y(g.h) < g.h).then_some([RAIL, g.h - 34, g.side - RAIL, 34])
    }
}
pub(crate) fn empty_query(m: &Model) -> bool {
    m.ready && !m.bot && !m.stream && !m.query.is_empty() && !m.find.active && m.filtered().len() == 0
}
pub fn footer_label(m: &Model) -> &'static str {
    let state = m.folders.load_state();
    if state.failed() {
        "Повторить загрузку чатов"
    } else if state.pending() {
        "Загрузка…"
    } else if state.done() {
        "Конец списка"
    } else {
        "Загрузить ещё чаты"
    }
}

fn rail_slots(g: Geo, has_update: bool) -> usize {
    let bottom = if has_update { update(g)[1] } else { account(g)[1] };
    ((bottom - FIRST) / STEP - 1).max(0) as usize
}
fn rail_rect(i: usize) -> [i32; 4] {
    [4, FIRST + i as i32 * STEP, RAIL - 8, STEP - 4]
}
pub fn rail_thumb(g: Geo, m: &Model, has_update: bool) -> Option<[i32; 4]> {
    let capacity = rail_slots(g, has_update);
    let len = m.folders.rail_len();
    if !m.ready || m.demo || m.bot || capacity == 0 || len <= capacity {
        return None;
    }
    let start = m.folders.rail_start(capacity);
    let track = capacity as i32 * STEP - 12;
    let height = (track * capacity as i32 / len as i32).max(14);
    Some([RAIL - 3, FIRST + 4 + (track - height) * start as i32 / (len - capacity) as i32, 2, height])
}

impl App {
    pub(crate) unsafe fn scroll_folder_rail(&self, delta: i32) {
        let g = self.geo.get();
        let slots = rail_slots(g, self.update_button_visible());
        let changed = {
            let m = self.model.borrow();
            m.ready && !m.bot && !m.demo && slots > 0 && m.folders.scroll_rail(slots, delta)
        };
        if changed {
            self.settings_tip_hide();
            self.file_tip_hide();
            windows_sys::Win32::Graphics::Gdi::InvalidateRect(
                self.hwnd,
                &g.rect(0, FIRST, RAIL, slots as i32 * STEP),
                0,
            );
        }
    }
}

/// A borrowed viewport supports frequent Win32 hit tests without copying
/// every folder name, allocating a list, or walking offscreen folders.
pub struct RailItems<'a> {
    model: &'a Model,
    geo: Geo,
    start: usize,
    count: usize,
    index: usize,
    live: bool,
    has_update: bool,
}
impl<'a> Iterator for RailItems<'a> {
    type Item = RailItem<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let m = self.model;
        let i = self.index;
        self.index += 1;
        let more = self.count + 1;
        let refresh = more + usize::from(self.live);
        let profile = refresh + usize::from(self.has_update);
        let (action, title, rect, selected) = if i == 0 {
            (RailAction::Settings, "Настройки", settings(), false)
        } else if i <= self.count {
            let (id, name) =
                if self.live { m.folders.rail_item(self.start + i - 1)? } else { (0, "Все чаты") };
            let title = if m.stream && id != 0 { "Папка" } else { name };
            (RailAction::Folder(id), title, rail_rect(i - 1), m.folders.active == id)
        } else if self.live && i == more {
            (RailAction::More, "Папки", rail_rect(self.count), false)
        } else if self.has_update && i == refresh {
            (RailAction::Update, "Обновить", update(self.geo), false)
        } else if m.ready && !m.demo && i == profile {
            let name = if m.stream {
                "Стрим"
            } else if m.profile.is_empty() {
                "Аккаунт"
            } else {
                m.profile.as_str()
            };
            (RailAction::Account, name, account(self.geo), false)
        } else {
            return None;
        };
        Some(RailItem { action, title, rect, selected })
    }
}
pub fn items(g: Geo, m: &Model, has_update: bool) -> RailItems<'_> {
    let live = m.ready && !m.bot && !m.demo;
    let slots = rail_slots(g, has_update);
    let count = if live { m.folders.rail_len().min(slots) } else { usize::from(m.ready || m.demo) };
    let start = if live { m.folders.rail_start(slots) } else { 0 };
    RailItems { model: m, geo: g, start, count, index: 0, live, has_update }
}
pub fn hit(g: Geo, m: &Model, update_available: bool, x: i32, y: i32) -> Option<RailAction> {
    if !(0..RAIL).contains(&x) {
        return None;
    }
    items(g, m, update_available)
        .into_iter()
        .find(|i| crate::composer_geometry::contains(i.rect, x, y))
        .map(|i| i.action)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_uses_only_visible_slots_and_keeps_call_area_clear() {
        for width in [710, 820, 1100, 1440] {
            let mut g = Geo::from_pixels(width, 465, 96);
            g.side = 304;
            for flags in 0..64 {
                let call = flags & 1 != 0;
                let forum = flags & 2 != 0;
                let transfers = flags & 32 != 0;
                let b = HeaderButtons::new(g, call, forum, flags & 4 != 0, flags & 8 != 0, flags & 16 != 0);
                assert_eq!(b.topic.is_some(), forum && !call);
                let mut end = if call { g.w - 144 } else { g.w };
                for [x, y, w, h] in [b.topic, b.menu, b.history, b.filter, transfers.then_some(b.transfer)].into_iter().flatten() {
                    assert!((6..=12).contains(&(end - x - w)));
                    assert!(y > 0 && y + h < crate::HEAD);
                    end = x;
                }
                assert!((8..=12).contains(&(end - b.content_end(transfers))));
                assert!(b.content_end(transfers) - g.side >= 120);
            }
        }
    }

    #[test]
    fn rail_scroll_keeps_order_and_reveals_selection_after_resize() {
        let mut m = Model::login("Профиль", false, 0);
        m.ready = true;
        m.folders.update(&serde_json::json!({"main_chat_list_position":3,
            "chat_folders":(1..=12).map(|id|serde_json::json!({"id":id,"name":{"text":{"text":format!("Имя {id}")}}})).collect::<Vec<_>>()}));
        let order: Vec<i32> = m.folders.choices().into_iter().map(|(id, _)| id).filter(|id| *id >= 0).collect();
        let visible = |m: &Model, g, update| {
            items(g, m, update)
                .into_iter()
                .filter_map(|row| match row.action {
                    RailAction::Folder(id) => Some(id),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let g = Geo::from_pixels(710, 465, 96);
        m.folders.active = 12;
        let slots = rail_slots(g, false);
        assert_eq!(visible(&m, g, false), order[order.len() - slots..]);
        let mut seen = Vec::new();
        loop {
            let rows = visible(&m, g, false);
            assert!(order.windows(rows.len()).any(|w| w == rows));
            seen.extend(rows);
            if !m.folders.scroll_rail(slots, 120) {
                break;
            }
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen, (0..=12).collect::<Vec<_>>());
        assert_eq!(visible(&m, g, false), order[..slots]);
        for (height, update) in [(465, true), (720, false), (555, true), (960, false)] {
            let geo = Geo::from_pixels(710, height, 96);
            let rows = visible(&m, geo, update);
            assert!(rows.contains(&12));
            assert!(order.windows(rows.len()).any(|w| w == rows));
            assert_eq!(rail_thumb(geo, &m, update).is_some(), rows.len() < order.len());
        }
        m.stream = true;
        assert!(items(g, &m, false).all(|r| !r.title.contains("Имя") && !r.title.contains("Профиль")));
    }

    #[test]
    fn chat_and_search_rects_leave_space_for_text_at_every_dpi() {
        for scale in crate::visual_data::TEXT_SCALES {
            crate::visual_system::set_text_scale(scale);
            for dpi in [96, 120, 144, 192] {
                for side in [248, 308, 350, 410, 600] {
                    let mut g = Geo::from_pixels(1100 * dpi / 96, 720 * dpi / 96, dpi);
                    g.side = side;
                    let [x, y, w, h] = search_field(g);
                    assert!(x + w < search_clear(g)[0] && w >= 90);
                    assert!(y > SEARCH_Y && y + h < SEARCH_Y + SEARCH_H);
                    if side == 248 {
                        assert!(short_search(g, false) && short_search(g, true));
                    }
                    for row_h in [46, 52, 56, 62] {
                        let r = chat_layout(g, 144, row_h, true);
                        assert!(r.title[2] >= 112);
                        assert_eq!(r.title[0], r.preview[0]);
                        assert_eq!(r.title[1] + r.title[3], r.preview[1]);
                        assert!(r.title[1] >= 144 && r.preview[1] + r.preview[3] <= 144 + row_h);
                        assert!(r.title[0] >= r.avatar[0] + r.avatar[2] + 8);
                        if let Some(time) = r.time {
                            assert!(r.title[0] + r.title[2] <= time[0] - 8);
                            assert_eq!(time[0] + time[2], r.right);
                        }
                        if side == 248 {
                            assert!(r.time.is_none());
                        }
                    }
                }
            }
        }
        crate::visual_system::set_text_scale(100);
    }

    #[test]
    fn chat_list_origin_follows_archive_availability() {
        let demo = Model::new();
        let mut bot = Model::login("Тест", true, 0);
        bot.ready = true;
        let mut personal = Model::login("Тест", false, 0);
        personal.ready = true;
        for m in [&demo, &bot] {
            assert!(m.chat_list_top() > FILTER_Y + FILTER_H);
            assert!(m.chat_list_top() + 46 <= crate::model::TOP);
        }
        assert_eq!(personal.chat_list_top(), crate::model::TOP);
        assert!(personal.chat_list_top() > ARCHIVE_Y + ARCHIVE_H);
        personal.folders.active = -1;
        assert_eq!(personal.chat_list_top(), crate::model::TOP);
    }

    #[test]
    fn avatar_initials_preserve_graphemes_and_skip_separators() {
        for (name, expected) in [
            ("Студия · Чат", "СЧ"),
            ("Hadal · тестовый канал", "HТ"),
            ("Студия·Чат", "СЧ"),
            (" – «группа» / «проект»", "ГП"),
            ("е\u{301}ва ... 👩🏾‍💻", "Е\u{301}👩🏾‍💻"),
            ("👩‍👩‍👧‍👦 · 🇺🇳", "👩‍👩‍👧‍👦🇺🇳"),
        ] {
            assert_eq!(crate::live::initials(name), expected);
        }
    }

    #[test]
    fn archive_counts_keep_certainty_and_russian_plural() {
        use crate::folders::ArchiveSummary;
        assert_eq!(ArchiveSummary::default().count_label(false), None);
        for (n, noun, lower) in [
            (1, "чат", "чата"),
            (2, "чата", "чатов"),
            (5, "чатов", "чатов"),
            (11, "чатов", "чатов"),
            (21, "чат", "чата"),
        ] {
            let mut s = ArchiveSummary { known_chats: n, ..Default::default() };
            assert_eq!(s.count_label(false), Some(format!("Не менее {n} {lower}")));
            assert_eq!(s.count_label(true), Some(format!("≥ {n}")));
            s.total = Some(n as u32);
            assert_eq!(s.count_label(false), Some(format!("≈ {n} {noun}")));
            assert_eq!(s.count_label(true), Some(format!("≈ {n}")));
            s.exhausted = true;
            assert_eq!(s.count_label(false), Some(format!("{n} {noun}")));
            assert_eq!(s.count_label(true), Some(n.to_string()));
        }
    }
    #[test]
    fn rail_rects_are_disjoint_at_small_and_wide() {
        for (w, h) in [(710, 465), (1100, 725), (1920, 1080)] {
            let g = Geo::from_pixels(w, h, 96);
            let mut m = Model::new();
            m.ready = true;
            m.demo = false;
            m.folders.update(&serde_json::json!({"chat_folders":(1..=24).map(|id|serde_json::json!({"id":id,"name":{"text":{"text":format!("Папка {id}")}}})).collect::<Vec<_>>()}));
            m.folders.active = 24;
            for has_update in [true, false] {
                let r = items(g, &m, has_update).collect::<Vec<_>>();
                assert!(r.iter().any(|i| i.action == RailAction::Folder(24) && i.selected));
                assert!(r.iter().any(|i| i.action == RailAction::Account));
                assert!(r.iter().any(|i| i.action == RailAction::More));
                for (i, a) in r.iter().enumerate() {
                    let [x, y, w, h] = a.rect;
                    assert!(x >= 0 && y >= 0 && x + w <= RAIL && y + h <= g.h);
                    for b in r.iter().skip(i + 1) {
                        assert!(y + h <= b.rect[1] || b.rect[1] + b.rect[3] <= y);
                    }
                    assert_eq!(hit(g, &m, has_update, x + w / 2, y + h / 2), Some(a.action));
                }
            }
        }
    }
}
