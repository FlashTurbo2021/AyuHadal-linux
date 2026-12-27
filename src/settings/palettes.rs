//! Local appearance choices. Keep preview colours private to this dialog
//! until Apply. The main window keeps its current brushes while it is open.
use super::notice_dialog::{self as form, Form, Size};
use super::*;
use crate::visual_data::{accent_label, colors::{pair, Pair, Scheme, ACCENTS}, palette_name, MAX_PALETTE};
use crate::visual_system::{self as visual, fixed_rgb, tone};
use windows_sys::Win32::UI::Controls::{
    Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW},
    DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED,
};

pub(super) const PALETTE: usize = 351;
pub(super) const ACCENT: usize = 352;
const LIST: i32 = 201;
const PREVIEW: i32 = 202;
const NOTE: i32 = 203;
const HEX: i32 = 204;
const PICK: i32 = 205;

pub(super) fn rows(out: &mut Vec<Item>, s: Settings) {
    out.push(row(PALETTE, "\u{e790}", "Палитра", palette_name(s.palette)));
    out.push(row(ACCENT, "\u{e771}", "Цвет акцента", &accent_label(s.accent)));
}

unsafe fn mark(p: &Pen, [x, y, w, h]: [i32; 4], bg: u32, id: usize, palette: u8, accent: Option<u32>) {
    let (x, y) = (x + (w - 28) / 2, y + (h - 28) / 2);
    if visual::high_contrast() {
        p.text(x, y, 28, 28, "\u{e790}", ICON, tone::INK, DT_CENTER);
    } else if id == ACCENT {
        let rgb = accent.unwrap_or_else(|| {
            let scheme = pair(palette, None);
            if visual::wallpaper_allowed() { scheme.dark.accent } else { scheme.light.accent }
        });
        outlined(p.dc, p.g.rect(x + 2, y + 2, 24, 24), p.g.s(12), fixed_rgb(rgb), bg, tone::SECONDARY, p.g.s(1));
    } else {
        let Pair { dark, light } = pair(palette, None);
        outlined(p.dc, p.g.rect(x, y, 28, 28), p.g.s(10), fixed_rgb(dark.own), bg, tone::OUTLINE, p.g.s(1));
        p.pill(x + 5, y + 5, 15, 7, 3, fixed_rgb(light.own), fixed_rgb(dark.own));
        p.pill(x + 9, y + 15, 14, 7, 3, fixed_rgb(dark.accent), fixed_rgb(dark.own));
    }
}

pub(super) unsafe fn swatch(p: &Pen, rect: [i32; 4], id: usize, s: Settings, bg: u32) {
    mark(p, rect, bg, id, s.palette, s.accent);
}

fn parse_hex(text: &str) -> Option<u32> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(digits, 16).ok()).flatten()
}

// Keep an explicit RGB value separate from the palette's default accent.
// In particular black is a real custom colour, not the reset sentinel.
fn accent_index(value: Option<u32>) -> Option<usize> {
    match value {
        None => Some(0),
        Some(c) => ACCENTS.iter().position(|v| v.1 == c).map(|i| i + 1),
    }
}

unsafe fn choose_rgb(h: HWND, initial: u32) -> Option<u32> {
    // The Windows picker uses BGR COLORREF. These are source colours and
    // must not go through the application's active light or contrast scheme.
    let bgr = |rgb: u32| rgb.swap_bytes() >> 8;
    let mut custom = [0xffffff; 16];
    for (dst, (_, value)) in custom.iter_mut().zip(ACCENTS) { *dst = bgr(value); }
    let mut options: CHOOSECOLORW = zeroed();
    options.lStructSize = std::mem::size_of::<CHOOSECOLORW>() as u32;
    options.hwndOwner = h;
    options.Flags = CC_FULLOPEN | CC_RGBINIT;
    options.lpCustColors = custom.as_mut_ptr();
    options.rgbResult = bgr(initial);
    (ChooseColorW(&mut options) != 0).then(|| bgr(options.rgbResult))
}

struct Picker<'a> {
    app: &'a App,
    mode: usize,
    original: Settings,
    pending: Cell<Settings>,
    colors: Cell<Pair>,
    fonts: RefCell<Option<(i32, Fonts)>>,
    editing: Cell<bool>,
}

impl<'a> Picker<'a> {
    fn new(app: &'a App, mode: usize) -> Self {
        let s = app.preferences.get();
        Self {
            app, mode, original: s, pending: Cell::new(s),
            colors: Cell::new(pair(s.palette, s.accent)),
            fonts: RefCell::new(None), editing: Cell::new(false),
        }
    }
    fn count(&self) -> usize {
        if self.mode == PALETTE { usize::from(MAX_PALETTE) + 1 } else { ACCENTS.len() + 1 }
    }
    fn option(&self, n: usize) -> &'static str {
        if self.mode == PALETTE { palette_name(n as u8) }
        else if n == 0 { "Из палитры" }
        else { ACCENTS[n - 1].0 }
    }
    fn row_height(&self) -> i32 { if form::large() { 46 } else { 42 } }

    unsafe fn update(&self, h: HWND, s: Settings, from_input: bool) {
        self.pending.set(s);
        let preview = pair(s.palette, s.accent);
        self.colors.set(preview);
        let index = if self.mode == PALETTE {
            Some(usize::from(s.palette))
        } else {
            if !from_input {
                self.editing.set(true);
                form::caption(h, HEX, &s.accent.map_or_else(String::new, |c| format!("#{c:06X}")));
                self.editing.set(false);
            }
            accent_index(s.accent)
        };
        SendDlgItemMessageW(h, LIST, LB_SETCURSEL, index.unwrap_or(usize::MAX), 0);
        let note = if visual::high_contrast() {
            "Сейчас используются контрастные цвета Windows."
        } else if self.mode == PALETTE && s.accent.is_some() {
            "Выбранный цвет акцента сохранится."
        } else if self.mode == PALETTE {
            "Одна палитра для светлой и тёмной темы."
        } else if s.accent.is_some() {
            "Оттенок подстраивается под фон для читаемости текста."
        } else {
            "Выбери цвет или введи его код в формате #RRGGBB."
        };
        form::caption(h, NOTE, note);
        form::caption(h, PREVIEW, &format!("Тёмная тема #{:06X}. Светлая тема #{:06X}.",
            preview.dark.accent, preview.light.accent));
        InvalidateRect(GetDlgItem(h, PREVIEW), null(), 0);
        let apply = GetDlgItem(h, IDOK);
        if !apply.is_null() { EnableWindow(apply, 1); }
    }

    unsafe fn edit(&self, h: HWND) -> bool {
        let raw = get_text(GetDlgItem(h, HEX));
        let value = parse_hex(&raw);
        if !raw.trim().is_empty() && value.is_none() {
            form::caption(h, NOTE, "Введи шесть цифр или букв от A до F, например #2F76C8.");
            EnableWindow(GetDlgItem(h, IDOK), 0);
            return false;
        }
        self.update(h, Settings { accent: value, ..self.pending.get() }, true);
        true
    }

    unsafe fn draw(&self, d: &DRAWITEMSTRUCT) {
        let fonts = self.fonts.borrow();
        let Some((dpi, fonts)) = fonts.as_ref() else { return };
        let dc = d.hDC;
        let saved = SaveDC(dc);
        if saved == 0 { return }
        let r = d.rcItem;
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        OffsetViewportOrgEx(dc, r.left, r.top, null_mut());
        SetBkMode(dc, TRANSPARENT as i32);
        let g = Geo::from_pixels(r.right - r.left, r.bottom - r.top, *dpi);
        let p = Pen { dc, g, fonts, underlay: None };
        p.fill(0, 0, g.w + 1, g.h + 1, tone::BASE);
        if d.CtlID == PREVIEW as u32 {
            let pair = self.colors.get();
            let h = (g.h - 10) / 2;
            card(&p, 0, h, "Тёмная", pair.dark);
            card(&p, h + 10, h, "Светлая", pair.light);
        } else if (d.itemID as usize) < self.count() {
            let n = d.itemID as usize;
            let selected = d.itemState & ODS_SELECTED != 0;
            let bg = if selected { tone::PICKED } else { tone::BASE };
            if selected {
                p.pill(0, 1, g.w, g.h - 2, 13, bg, tone::BASE);
                p.text(g.w - 28, 0, 24, g.h, "\u{e73e}", TINY_ICON, tone::ACCENT, DT_CENTER);
            }
            let (palette, accent) = if self.mode == PALETTE {
                (n as u8, None)
            } else {
                (self.original.palette, (n > 0).then(|| ACCENTS[n - 1].1))
            };
            mark(&p, [6, 0, 32, g.h], bg, self.mode, palette, accent);
            p.text(46, 0, g.w - 74, g.h, self.option(n), BOLD,
                if selected { tone::ACCENT } else { tone::INK }, 0);
            if d.itemState & ODS_FOCUS != 0 {
                DrawFocusRect(dc, &g.rect(1, 1, g.w - 2, g.h - 2));
            }
        }
        RestoreDC(dc, saved);
    }
}

/// Sample bubbles use the actual text scale and no account data.
unsafe fn card(p: &Pen, y: i32, h: i32, label: &str, scheme: Scheme) {
    let w = p.g.w;
    if w < 60 || h < 50 { return }
    let g = p.g;
    let wall = fixed_rgb(scheme.wall);
    let accent = fixed_rgb(scheme.accent);
    let ink = fixed_rgb(scheme.ink);
    outlined(p.dc, g.rect(0, y, w, h), g.s(17), wall, tone::BASE, fixed_rgb(scheme.line), g.s(1));
    p.pill(12, y + 10, 26, 26, 13, accent, wall);
    p.text(12, y + 10, 26, 26, "\u{e8bd}", TINY_ICON, fixed_rgb(scheme.on_accent), DT_CENTER);
    let hex = format!("#{:06X}", scheme.accent);
    let width = p.label_width(&hex, SMALL, 26) + 2;
    let room = w - 60;
    let both = p.label_width(label, NAME, 26) + 10 + width <= room;
    p.text(46, y + 10, if both { room - width - 10 } else { room }, 26, label, NAME, ink, 0);
    if both { p.text(w - width - 14, y + 10, width, 26, &hex, SMALL, accent, DT_RIGHT); }
    if h < 100 { return }
    let bh = ((h - 60) / 2).min(40);
    let first = "Кофе в шесть?";
    let reply = "Да, буду у входа";
    let incoming = (p.label_width(first, SUB, bh) + 26).min(w - 26);
    let own = (p.label_width(reply, SUB, bh) + 54).min(w - 26);
    let top = y + 44;
    let bottom = y + h - bh - 12;
    p.pill(12, top, incoming, bh, 14, fixed_rgb(scheme.bubble), wall);
    p.text(24, top, incoming - 24, bh, first, SUB, ink, 0);
    p.pill(w - own - 12, bottom, own, bh, 14, fixed_rgb(scheme.own), wall);
    p.text(w - own, bottom, own - 50, bh, reply, SUB, ink, 0);
    for dx in [44, 38] { p.text(w - dx, bottom, 16, bh, "\u{e73e}", TINY_ICON, accent, DT_CENTER); }
}

unsafe extern "system" fn paint_proc(
    h: HWND, msg: u32, wp: usize, lp: isize, id: usize, data: usize,
) -> isize {
    if msg == WM_DRAWITEM && (wp == LIST as usize || wp == PREVIEW as usize) && lp != 0 {
        let picker = &*(data as *const Picker<'_>);
        picker.draw(&*(lp as *const DRAWITEMSTRUCT));
        return 1;
    }
    if msg == WM_NCDESTROY {
        windows_sys::Win32::UI::Shell::RemoveWindowSubclass(h, Some(paint_proc), id);
    }
    DefSubclassProc(h, msg, wp, lp)
}

impl Form for Picker<'_> {
    fn owner(&self) -> HWND { self.app.hwnd }
    fn title(&self) -> &'static str {
        if self.mode == PALETTE { "Палитра приложения" } else { "Цвет акцента" }
    }
    fn valid(&self) -> bool {
        !self.app.locked.get() && !self.app.session_ending.get() && !self.app.banner.session_locked.get()
            && self.app.panel.tab.get() == LOOK && self.app.preferences.get() == self.original
    }
    fn dimensions(&self) -> (i32, i32) {
        let height = self.row_height() * self.count() as i32;
        if form::large() { (646, height + 112) } else { (570, height + 100) }
    }
    unsafe fn build(&self, h: HWND) -> Option<HWND> {
        let list = form::control(h, LIST, w!("LISTBOX"), "",
            WS_TABSTOP | WS_VSCROLL | (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT | LBS_NOTIFY) as u32, 0)?;
        for n in 0..self.count() {
            if SendMessageW(list, LB_ADDSTRING, 0, accounts::wide(self.option(n)).as_ptr() as isize) < 0 {
                return None;
            }
        }
        const SS_OWNERDRAW: u32 = 0x000d;
        form::control(h, PREVIEW, w!("STATIC"), "", SS_OWNERDRAW, 0)?;
        form::label(h, NOTE, "")?;
        if self.mode == ACCENT {
            let hex = form::edit(h, HEX, "", 0, 12)?;
            SendMessageW(hex, EM_SETCUEBANNER, 1, w!("#RRGGBB") as isize);
            form::button(h, PICK, "Свой цвет…", BS_PUSHBUTTON)?;
        }
        if SetWindowSubclass(h, Some(paint_proc), 0x48414350, self as *const _ as usize) == 0 { return None }
        self.update(h, self.original, false);
        Some(list)
    }
    unsafe fn layout(&self, area: Size) {
        let dpi = GetDpiForWindow(area.h).max(96) as i32;
        self.fonts.replace(Some((dpi, Fonts::new(dpi))));
        let edge = 12;
        let list_w = (area.w * 37 / 100).min(248);
        let right = list_w + 2 * edge;
        let list_h = (area.footer() - if form::large() { 66 } else { 58 }).max(36);
        // Divide after DPI scaling. Seven independently rounded rows can
        // otherwise force a scrollbar over the last item at 125% DPI.
        let pixels = scale(edge + list_h, dpi) - scale(edge, dpi);
        let row_h = (pixels / self.count() as i32).clamp(scale(34, dpi), scale(self.row_height(), dpi));
        SendDlgItemMessageW(area.h, LIST, LB_SETITEMHEIGHT, 0, row_h as isize);
        area.put(LIST, edge, edge, list_w, list_h);
        area.put(PREVIEW, right, edge, area.w - right - edge, list_h);
        let top = edge + list_h + 9;
        area.put(NOTE, edge + 2, top, area.w - 2 * edge - 4, area.footer() - top);
        if self.mode == ACCENT {
            let y = area.footer();
            let room = area.buttons_left() - 2 * edge;
            let height = area.height - y - 10;
            let edit = if room >= 205 { (room / 2).min(126) } else { room };
            area.put(HEX, edge, y + 2, edit, height - 4);
            let show = room >= 205;
            ShowWindow(GetDlgItem(area.h, PICK), if show { SW_SHOWNA } else { SW_HIDE });
            area.put(PICK, edge + edit + 8, y, (room - edit - 8).clamp(0, 148), height);
        }
    }
    unsafe fn command(&self, h: HWND, id: i32, code: u32) {
        if self.editing.get() { return }
        match id {
            LIST if code == LBN_SELCHANGE as u32 || code == LBN_DBLCLK as u32 => {
                let n = SendDlgItemMessageW(h, LIST, LB_GETCURSEL, 0, 0) as usize;
                if n >= self.count() { return }
                let mut s = self.pending.get();
                if self.mode == PALETTE { s.palette = n as u8; }
                else { s.accent = (n > 0).then(|| ACCENTS[n - 1].1); }
                self.update(h, s, false);
                if code == LBN_DBLCLK as u32 { EndDialog(h, IDOK as isize); }
            }
            HEX if code == EN_CHANGE as u32 => { self.edit(h); }
            PICK if self.mode == ACCENT => {
                let s = self.pending.get();
                let initial = s.accent.unwrap_or_else(|| {
                    if visual::wallpaper_allowed() { self.colors.get().dark.accent }
                    else { self.colors.get().light.accent }
                });
                if let Some(rgb) = choose_rgb(h, initial) {
                    if self.valid() && IsWindow(h) != 0 {
                        self.update(h, Settings { accent: Some(rgb), ..s }, false);
                    }
                }
            }
            IDOK if self.mode != ACCENT || self.edit(h) => { EndDialog(h, IDOK as isize); }
            _ => {}
        }
    }
}

impl App {
    pub(super) unsafe fn pick_colors(&self, id: usize) {
        let picker = Picker::new(self, id);
        if !picker.valid() || self.busy.get() { return }
        self.busy.set(true);
        let accepted = picker.run();
        self.busy.set(self.locked.get());
        let requested = picker.pending.get();
        if !accepted || !picker.valid() || requested == picker.original { return }
        if let Err(e) = profiles::save_settings(requested) { self.alert(&e); return }
        self.apply_settings(requested);
    }
}

#[test]
fn accent_editor_accepts_six_hex_digits_and_keeps_black_distinct_from_reset() {
    assert_eq!(parse_hex("#00abF2"), Some(0x00abf2));
    assert_eq!(parse_hex(" 001122 "), Some(0x001122));
    assert_eq!(parse_hex("000000"), Some(0));
    for bad in ["", "#", "#FFF", "1234567", "+23456", "11eeж", "##000000", "0xABC123"] {
        assert_eq!(parse_hex(bad), None);
    }
    assert_eq!(accent_index(None), Some(0));
    assert_eq!(accent_index(Some(0)), None);
    for (n, &(_, rgb)) in ACCENTS.iter().enumerate() {
        assert_eq!(accent_index(Some(rgb)), Some(n + 1));
    }
}

#[test]
fn native_color_picker_preview_and_settings_frames() {
    unsafe {
        let _apartment = accessibility::Apartment::new();
        let _graphics = rich_layout::ThreadGraphics;
        let a = create().unwrap();
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        assert!(a.model.borrow().demo);
        let before = a.preferences.get();
        for (scheme, percent, name) in [(1, 100, "dark"), (2, 130, "light-130")] {
            let s = Settings { theme: scheme, text_scale: percent, palette: 0, accent: None, ..before };
            a.preferences.set(s);
            visual::set_colors(s.palette, s.accent);
            visual::refresh(s.theme);
            a.update_fonts();
            a.panel.tab.set(LOOK);
            for mode in [PALETTE, ACCENT] {
                let f = Picker::new(&a, mode);
                let h = form::specimen(&f);
                let list = GetDlgItem(h, LIST);
                let select = |index| {
                    SendMessageW(list, LB_SETCURSEL, index, 0);
                    f.command(h, LIST, LBN_SELCHANGE as u32);
                };
                assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0) as usize, f.count());
                assert_eq!(SendMessageW(list, LB_GETCURSEL, 0, 0), 0);
                assert!(SendMessageW(list, LB_GETITEMHEIGHT, 0, 0) * f.count() as isize
                    <= client(list).bottom as isize);
                if mode == PALETTE {
                    select(1);
                    assert_eq!(f.pending.get().palette, 1);
                    assert_eq!(f.colors.get(), crate::visual_data::colors::PIXEL);
                    select(if scheme == 1 { 0 } else { 4 });
                    form::snapshot(h, &format!("colors-palette-{name}"));
                } else {
                    select(1);
                    assert_eq!(f.pending.get().accent, Some(ACCENTS[0].1));
                    form::caption(h, HEX, "#XX4321");
                    f.command(h, HEX, EN_CHANGE as u32);
                    assert_eq!(IsWindowEnabled(GetDlgItem(h, IDOK)), 0);
                    assert_eq!(f.pending.get().accent, Some(ACCENTS[0].1));
                    form::caption(h, HEX, "#00A682");
                    f.command(h, HEX, EN_CHANGE as u32);
                    assert_ne!(IsWindowEnabled(GetDlgItem(h, IDOK)), 0);
                    assert_eq!(f.pending.get().accent, Some(0x00a682));
                    assert_eq!(f.colors.get(), pair(0, Some(0x00a682)));
                    form::snapshot(h, &format!("colors-accent-{name}"));
                    select(0);
                    assert_eq!(f.pending.get().accent, None);
                    assert!(get_text(GetDlgItem(h, HEX)).is_empty());
                }
                assert_ne!(DestroyWindow(h), 0);
                assert_eq!(a.preferences.get(), s);
            }
            a.panel.tab.set(0);
            a.relayout();
            crate::check::frame(&a, &format!("colors-hadal-{name}"));
        }
        for (palette, accent, name) in [
            (1, None, "colors-pixel-dark"),
            (0, Some(0x00a682), "colors-personal-dark"),
        ] {
            let s = Settings { theme: 1, text_scale: 100, palette, accent, ..before };
            a.preferences.set(s);
            visual::set_colors(s.palette, s.accent);
            visual::refresh(s.theme);
            a.update_fonts();
            a.relayout();
            crate::check::frame(&a, name);
        }
        assert_eq!(IsWindowVisible(a.hwnd), 0);
        DestroyWindow(a.hwnd);
        visual::set_colors(before.palette, before.accent);
        visual::refresh(before.theme);
        visual::set_text_scale(before.text_scale);
    }
}
