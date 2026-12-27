//! Two native single-selection lists keep keyboard navigation, type-ahead
//! and screen-reader access. Only the large preview owns an animation clock.
use super::*;
use crate::{
    settings::notice_dialog::{self as form, Form, Size},
    visual_system as visual,
};
use std::time::Instant;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};

const ART: i32 = 201;
const MODE: i32 = 202;
const PICTURE: i32 = 203;
const STATUS: i32 = 204;
const NOTE: i32 = 205;
const CLOCK: usize = 2;
const COLS: usize = 4;
const ROWS: usize = wall::CATALOG.len() / COLS;
const MODES: [&str; 2] = ["Статичные", "Живые"];

// LBS_MULTICOLUMN numbers items down each column. Keep the visual reading
// order of the catalog while Windows handles arrows, focus and selection.
fn kind_at(index: usize) -> Option<u8> {
    if index >= wall::CATALOG.len() {
        return None;
    }
    appearance::gallery().nth(index % ROWS * COLS + index / ROWS).map(|(_, id, _)| id)
}
fn index_of(kind: u8) -> usize {
    (0..wall::CATALOG.len()).find(|&n| kind_at(n) == Some(kind)).unwrap_or_default()
}

struct Picker<'a> {
    app: &'a App,
    original: Settings,
    pending: Cell<Settings>,
    fonts: RefCell<Option<(i32, Fonts)>>,
    pixels: RefCell<Vec<u32>>,
    status: Cell<&'static str>,
    last: Cell<Option<Instant>>,
    phase: Cell<f32>,
}

impl<'a> Picker<'a> {
    fn new(app: &'a App, kind: u8) -> Self {
        let original = app.preferences.get();
        let pending = Settings { wallpaper: kind, wallpaper_light: true, ..original };
        Self {
            app,
            original,
            pending: Cell::new(pending),
            fonts: RefCell::default(),
            pixels: RefCell::default(),
            status: Cell::new(""),
            last: Cell::default(),
            phase: Cell::default(),
        }
    }

    fn result(&self, accepted: bool) -> Option<Settings> {
        if !accepted || !self.valid() {
            return None;
        }
        let mut next = self.pending.get();
        // A plain background has no mode. Retain the last applied preference
        // for the next drawing instead of committing a disabled control.
        if next.wallpaper == 0 {
            next.wallpaper_animated = self.original.wallpaper_animated;
        }
        (next != self.original).then_some(next)
    }

    unsafe fn sync_preview(&self, h: HWND, refresh: bool) {
        let s = self.pending.get();
        let status = appearance::wallpaper_status(s);
        let changed = self.status.replace(status) != status;
        if refresh || changed {
            let name = appearance::wallpaper_name(s.wallpaper);
            let detail = if s.wallpaper == 0 { "Однотонный фон" } else { status };
            form::caption(h, STATUS, &format!("{name}\r\n{detail}"));
            InvalidateRect(GetDlgItem(h, STATUS), null(), 0);
            form::caption(h, PICTURE, &format!("{name} · {detail}"));
            self.phase.set(0.);
            InvalidateRect(GetDlgItem(h, PICTURE), null(), 0);
        }
        let active = appearance::wall_moves(s.wallpaper, s)
            && IsWindowVisible(h) != 0
            && IsIconic(h) == 0
            && GetForegroundWindow() == h;
        if active && self.last.get().is_none() {
            if SetTimer(h, CLOCK, 50, None) != 0 {
                self.last.set(Some(Instant::now()));
            }
        } else if !active && self.last.take().is_some() {
            KillTimer(h, CLOCK);
        }
    }

    unsafe fn tick(&self, h: HWND) {
        self.sync_preview(h, false);
        let Some(last) = self.last.get() else { return };
        let now = Instant::now();
        self.phase.set(self.phase.get() + (now - last).as_secs_f32().min(0.15));
        self.last.set(Some(now));
        InvalidateRect(GetDlgItem(h, PICTURE), null(), 0);
    }

    unsafe fn select(&self, h: HWND, s: Settings) {
        let old = self.pending.replace(s);
        SendDlgItemMessageW(h, ART, LB_SETCURSEL, index_of(s.wallpaper), 0);
        let mode = GetDlgItem(h, MODE);
        EnableWindow(mode, i32::from(s.wallpaper != 0));
        SendMessageW(mode, LB_SETCURSEL, usize::from(s.wallpaper_animated), 0);
        if (old.wallpaper == 0) != (s.wallpaper == 0) {
            InvalidateRect(mode, null(), 0);
        }
        self.sync_preview(h, true);
    }

    unsafe fn paint_preview(&self, p: &Pen, r: RECT) {
        let s = self.pending.get();
        let t = theme();
        let w = (r.right - r.left).max(1);
        let h = (r.bottom - r.top).max(1);
        if !appearance::wall_visible(s.wallpaper, s) {
            p.fill(0, 0, p.g.w + 1, p.g.h + 1, t.base);
            appearance::preview(p, [0, 0, p.g.w, p.g.h], 0, t.base, 0);
            return;
        }
        // The owner-drawn rectangle is already measured in physical pixels.
        // Render directly at that size to keep fine lines crisp at high DPI.
        let (sw, sh) = (w as usize, h as usize);
        let mut pixels = self.pixels.borrow_mut();
        pixels.resize(sw * sh, 0);
        let phase = if appearance::wall_moves(s.wallpaper, s) { self.phase.get() } else { 0. };
        wall::preview_at(&mut pixels, sw, sh, phase, s.wallpaper, s.wallpaper_speed, s.wallpaper_intensity);
        appearance::round_sample(&mut pixels, sw, sh, visual::resolve(t.base), p.g.s(15) as usize);
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        StretchDIBits(p.dc, 0, 0, w, h, 0, 0, w, h, pixels.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
    }

    unsafe fn draw(&self, d: &DRAWITEMSTRUCT) {
        let fonts = self.fonts.borrow();
        let Some((dpi, fonts)) = fonts.as_ref() else { return };
        let dc = d.hDC;
        let r = d.rcItem;
        if r.left >= r.right || r.top >= r.bottom {
            return;
        }
        let save = SaveDC(dc);
        if save == 0 {
            return;
        }
        IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
        OffsetViewportOrgEx(dc, r.left, r.top, null_mut());
        SetBkMode(dc, TRANSPARENT as i32);
        let g = Geo::from_pixels(r.right - r.left, r.bottom - r.top, *dpi);
        let p = Pen { dc, g, fonts, underlay: None };
        let t = theme();
        if d.CtlID == PICTURE as u32 {
            self.paint_preview(&p, r);
        } else if d.CtlID == STATUS as u32 {
            p.fill(0, 0, g.w + 1, g.h + 1, t.base);
            let s = self.pending.get();
            let name = appearance::wallpaper_name(s.wallpaper);
            let state = if s.wallpaper == 0 { "Однотонный фон" } else { appearance::wallpaper_status(s) };
            let name_w = p.label_width(name, NAME, g.h) + 4;
            let detail_w = p.label_width(state, SUB, g.h) + 4;
            if name_w + detail_w + 12 <= g.w {
                p.text(0, 0, name_w, g.h, name, NAME, t.ink, DT_LEFT);
                p.text(name_w + 8, 0, g.w - name_w - 8, g.h, state, SUB, t.secondary, DT_RIGHT);
            } else {
                let half = g.h / 2;
                p.text(0, 2, g.w, half, name, NAME, t.ink, DT_LEFT);
                p.text(0, half, g.w, half, state, SUB, t.secondary, DT_LEFT);
            }
        } else {
            let index = d.itemID as usize;
            let selected = d.itemState & ODS_SELECTED != 0;
            p.fill(0, 0, g.w + 1, g.h + 1, t.base);
            if d.CtlID == ART as u32 {
                if let Some(kind) = kind_at(index) {
                    appearance::draw_card(&p, [3, 3, g.w - 6, g.h - 6], kind, selected);
                }
            } else if let Some(title) = MODES.get(index) {
                let enabled = self.pending.get().wallpaper != 0;
                let active = enabled && selected;
                let ink = if !enabled {
                    t.soft
                } else if active {
                    t.accent
                } else {
                    t.secondary
                };
                p.pill(1, 2, g.w - 2, g.h - 4, 17, if active { t.picked } else { t.field }, t.base);
                let width = p.label_width(title, BOLD, g.h);
                let check = if active && width + 34 <= g.w { 18 } else { 0 };
                if check > 0 {
                    p.text((g.w - width - check) / 2, 0, 16, g.h, "\u{e73e}", TINY_ICON, ink, DT_CENTER);
                }
                p.text(4 + check, 0, g.w - 8 - check, g.h, title, if active { BOLD } else { SUB }, ink, DT_CENTER);
            }
            if d.itemState & ODS_FOCUS != 0 {
                DrawFocusRect(dc, &g.rect(1, 1, g.w - 2, g.h - 2));
            }
        }
        RestoreDC(dc, save);
    }
}

unsafe extern "system" fn paint_proc(h: HWND, msg: u32, wp: usize, lp: isize, id: usize, data: usize) -> isize {
    if msg == WM_DRAWITEM && matches!(wp as i32, ART | MODE | PICTURE | STATUS) && lp != 0 {
        let picker = &*(data as *const Picker<'_>);
        picker.draw(&*(lp as *const DRAWITEMSTRUCT));
        return 1;
    }
    if msg == WM_NCDESTROY {
        KillTimer(h, CLOCK);
        windows_sys::Win32::UI::Shell::RemoveWindowSubclass(h, Some(paint_proc), id);
    }
    DefSubclassProc(h, msg, wp, lp)
}

unsafe fn list(h: HWND, id: i32, values: impl Iterator<Item = &'static str>) -> Option<HWND> {
    let style =
        WS_TABSTOP | (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT | LBS_MULTICOLUMN | LBS_NOTIFY) as u32;
    let list = form::control(h, id, w!("LISTBOX"), "", style, 0)?;
    for title in values {
        if SendMessageW(list, LB_ADDSTRING, 0, accounts::wide(title).as_ptr() as isize) < 0 {
            return None;
        }
    }
    Some(list)
}

// Divide physical pixels, not independently rounded DIP lengths. A single
// pixel of drift can otherwise put the last item in a hidden fifth column.
unsafe fn place_list(h: HWND, id: i32, [x, y, w, height]: [i32; 4], cols: i32, rows: i32, dpi: i32) {
    let target = GetDlgItem(h, id);
    let col = ((scale(x + w, dpi) - scale(x, dpi)) / cols).max(1);
    let row = ((scale(y + height, dpi) - scale(y, dpi)) / rows).max(1);
    SendMessageW(target, LB_SETITEMHEIGHT, 0, row as isize);
    SendMessageW(target, LB_SETCOLUMNWIDTH, col as usize, 0);
    MoveWindow(target, scale(x, dpi), scale(y, dpi), col * cols, row * rows, 1);
}

impl Form for Picker<'_> {
    fn owner(&self) -> HWND {
        self.app.hwnd
    }
    fn title(&self) -> &'static str {
        "Обои для чатов"
    }
    fn valid(&self) -> bool {
        !self.app.locked.get()
            && !self.app.session_ending.get()
            && !self.app.banner.session_locked.get()
            && self.app.panel.tab.get() == LOOK
            && self.app.preferences.get() == self.original
    }
    fn dimensions(&self) -> (i32, i32) {
        if form::large() {
            (756, 454)
        } else {
            (702, 414)
        }
    }
    unsafe fn build(&self, h: HWND) -> Option<HWND> {
        let art = list(h, ART, (0..wall::CATALOG.len()).filter_map(kind_at).map(wall::name))?;
        list(h, MODE, MODES.into_iter())?;
        const SS_OWNERDRAW: u32 = 0x000d;
        form::control(h, PICTURE, w!("STATIC"), "", SS_OWNERDRAW, 0)?;
        form::control(h, STATUS, w!("STATIC"), "", SS_OWNERDRAW, 0)?;
        form::label(h, NOTE, "Обои применятся во всех чатах")?;
        if SetWindowSubclass(h, Some(paint_proc), 0x48415750, self as *const _ as usize) == 0 {
            return None;
        }
        Some(art)
    }
    unsafe fn layout(&self, area: Size) {
        let h = area.h;
        let dpi = GetDpiForWindow(h).max(96) as i32;
        self.fonts.replace(Some((dpi, Fonts::new(dpi))));
        let width = (area.w - 36).max(2);
        let left = width * 61 / 100;
        let right = width - left;
        let x = left + 24;
        let height = (area.footer() - 22).max(80);
        let label = if form::large() { 58 } else { 50 };
        let mode = if form::large() { 44 } else { 40 };
        place_list(h, ART, [9, 10, left, height], COLS as i32, ROWS as i32, dpi);
        place_list(h, MODE, [x, 10, right, mode], 2, 1, dpi);
        area.put(PICTURE, x, mode + 20, right, (height - label - mode - 18).max(10));
        area.put(STATUS, x + 3, height + 4 - label, right - 6, label + 6);
        area.put(NOTE, 12, area.footer() + 5, (area.buttons_left() - 20).max(0), area.height - area.footer() - 10);
        self.select(h, self.pending.get());
    }
    unsafe fn command(&self, h: HWND, id: i32, code: u32) {
        if id == IDOK {
            EndDialog(h, IDOK as isize);
        } else if matches!(id, ART | MODE) && (code == LBN_SELCHANGE as u32 || code == LBN_DBLCLK as u32) {
            let index = SendDlgItemMessageW(h, id, LB_GETCURSEL, 0, 0) as usize;
            let mut s = self.pending.get();
            if id == ART {
                let Some(kind) = kind_at(index) else { return };
                s.wallpaper = kind;
            } else if index < MODES.len() && s.wallpaper != 0 {
                s.wallpaper_animated = index == 1;
            } else {
                return;
            }
            if s != self.pending.get() {
                self.select(h, s);
            }
        }
    }
    unsafe fn event(&self, h: HWND, msg: u32, wp: usize) -> isize {
        match msg {
            WM_TIMER if wp == CLOCK => {
                self.tick(h);
                1
            }
            WM_TIMER | WM_ACTIVATE | WM_POWERBROADCAST | WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
                self.sync_preview(h, false);
                0
            }
            _ => 0,
        }
    }
}

impl App {
    pub(in crate::settings) unsafe fn pick_wallpaper(&self, kind: u8) {
        if self.busy.get() || kind > wall::MAX_WALLPAPER {
            return;
        }
        let picker = Picker::new(self, kind);
        if !picker.valid() {
            return;
        }
        self.busy.set(true);
        let accepted = picker.run();
        self.busy.set(self.locked.get());
        appearance::release_stills();
        let Some(next) = picker.result(accepted) else { return };
        if let Err(e) = profiles::save_settings(next) {
            self.alert(&e);
            return;
        }
        self.apply_wallpaper(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn choose(h: HWND, id: i32, index: usize) {
        let control = GetDlgItem(h, id);
        SendMessageW(control, LB_SETCURSEL, index, 0);
        SendMessageW(h, WM_COMMAND, id as usize | ((LBN_SELCHANGE as usize) << 16), control as isize);
    }

    unsafe fn select_depth_static(h: HWND) {
        choose(h, ART, index_of(wall::DEPTH));
        choose(h, MODE, 0);
    }

    #[test]
    fn native_wallpaper_picker_preview_and_cancel() {
        unsafe {
            let _apartment = accessibility::Apartment::new();
            let _graphics = rich_layout::ThreadGraphics;
            let a = create().unwrap();
            assert!(a.model.borrow().demo);
            assert_eq!(IsWindowVisible(a.hwnd), 0);
            let before = a.preferences.get();
            a.panel.tab.set(LOOK);
            for (theme, percent, kind, live, name) in [
                (1, 100, 4, true, "wallpaper-gallery-dark"),
                (1, 100, wall::DEPTH, false, "wallpaper-gallery-static"),
                (2, 130, 15, true, "wallpaper-gallery-live-130"),
                (2, 130, 10, false, "wallpaper-gallery-light-130"),
            ] {
                let original = Settings {
                    theme,
                    text_scale: percent,
                    wallpaper: 1,
                    wallpaper_animated: true,
                    ..Default::default()
                };
                a.preferences.set(original);
                visual::set_colors(original.palette, original.accent);
                visual::refresh(theme);
                a.update_fonts();
                let picker = Picker::new(&a, kind);
                let h = form::specimen(&picker);
                let grid = GetDlgItem(h, ART);
                let mode = GetDlgItem(h, MODE);
                assert_eq!(SendMessageW(grid, LB_GETCOUNT, 0, 0) as usize, wall::CATALOG.len());
                assert_eq!(SendMessageW(mode, LB_GETCOUNT, 0, 0), 2);
                assert_eq!(SendMessageW(grid, LB_GETCURSEL, 0, 0) as usize, index_of(kind));
                let bounds = client(grid);
                for n in 0..wall::CATALOG.len() {
                    assert_eq!(index_of(kind_at(n).unwrap()), n);
                    let mut r: RECT = zeroed();
                    assert_ne!(SendMessageW(grid, LB_GETITEMRECT, n, (&mut r as *mut RECT) as isize), -1);
                    assert!(
                        r.left >= 0 && r.top >= 0 && r.right <= bounds.right && r.bottom <= bounds.bottom,
                        "item {n}"
                    );
                }
                SendMessageW(mode, LB_SETCURSEL, usize::from(live), 0);
                picker.command(h, MODE, LBN_SELCHANGE as u32);
                let pending = picker.pending.get();
                assert_eq!((pending.wallpaper, pending.wallpaper_animated), (kind, live));
                assert_eq!(a.preferences.get(), original);
                assert_eq!(picker.result(false), None);
                assert_eq!(picker.result(true), Some(pending));
                picker.phase.set(2.4);
                form::snapshot(h, name);
                assert!(picker.last.get().is_none());
                if kind == wall::DEPTH && appearance::wall_visible(kind, pending) {
                    // A 200% preview must retain the full tile detail and scale
                    // the corner radius independently of the preview aspect.
                    let (w, h) = (601, 419);
                    let g = Geo::from_pixels(w, h, 192);
                    let fonts = Fonts::new(g.dpi);
                    let dc = CreateCompatibleDC(null_mut());
                    assert!(!dc.is_null());
                    let pen = Pen { dc, g, fonts: &fonts, underlay: None };
                    picker.paint_preview(&pen, RECT { left: 0, top: 0, right: w, bottom: h });
                    DeleteDC(dc);
                    let (w, h) = (w as usize, h as usize);
                    let mut expected = vec![0; w * h];
                    wall::preview_at(
                        &mut expected,
                        w,
                        h,
                        0.,
                        kind,
                        pending.wallpaper_speed,
                        pending.wallpaper_intensity,
                    );
                    appearance::round_sample(&mut expected, w, h, visual::resolve(crate::view::theme().base), 30);
                    assert_eq!(picker.pixels.borrow().len(), expected.len());
                    assert!(picker.pixels.borrow().as_slice() == expected.as_slice());
                }
                SendMessageW(grid, LB_SETCURSEL, index_of(0), 0);
                picker.command(h, ART, LBN_SELCHANGE as u32);
                assert_eq!(IsWindowEnabled(mode), 0);
                assert_eq!(picker.pending.get().wallpaper, 0);
                assert_eq!(picker.result(true), Some(Settings { wallpaper: 0, ..original }));
                // A concurrent settings import must not be overwritten by
                // an older dialog, even if the user selected Apply.
                a.preferences.set(Settings { wallpaper_speed: 125, ..original });
                assert_eq!(picker.result(true), None);
                a.preferences.set(original);
                assert_ne!(DestroyWindow(h), 0);
            }
            let original = a.preferences.get();
            for code in [IDCANCEL, IDOK] {
                let picker = Picker::new(&a, original.wallpaper);
                form::exercise(select_depth_static, code);
                let next = picker.result(picker.run());
                assert_eq!(
                    next,
                    (code == IDOK).then_some(Settings {
                        wallpaper: wall::DEPTH,
                        wallpaper_animated: false,
                        ..original
                    })
                );
                assert_eq!(a.preferences.get(), original);
            }
            assert_ne!(DestroyWindow(a.hwnd), 0);
            visual::set_colors(before.palette, before.accent);
            visual::refresh(before.theme);
            visual::set_text_scale(before.text_scale);
            appearance::release_stills();
        }
    }
}
