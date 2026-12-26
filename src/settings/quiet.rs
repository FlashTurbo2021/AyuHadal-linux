//! Each weekday owns its start time. An earlier end belongs to tomorrow.
use super::notice_dialog::{
    allowed, button, caption, checked, edit, label, large, set_checked, Form, Size,
};
use super::*;
use crate::notice_data::{
    schedule::{clock, parse_clock, Period, DAYS},
    week_minute, QuietHours,
};

const NAMES: [&str; 7] = [
    "Понедельник",
    "Вторник",
    "Среда",
    "Четверг",
    "Пятница",
    "Суббота",
    "Воскресенье",
];
const ALL: i32 = 100;
const START_TITLE: i32 = 101;
const END_TITLE: i32 = 102;
const HINT: i32 = 103;
const PREVIEW: i32 = 104;
const REPEAT: i32 = 105;
fn day(i: usize) -> i32 {
    110 + i as i32 * 3
}

struct Quiet<'a> {
    app: &'a App,
    profile: &'a str,
    initial: Option<QuietHours>,
    result: Cell<Option<QuietHours>>,
    editing: Cell<bool>,
    preview_at: Cell<u16>,
}
unsafe fn now() -> u16 {
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    week_minute(t.wDayOfWeek, t.wHour, t.wMinute)
}

impl Quiet<'_> {
    unsafe fn values(&self, h: HWND) -> Result<Option<QuietHours>, (i32, String)> {
        let mut days = [None; 7];
        for (i, p) in days.iter_mut().enumerate() {
            let id = day(i);
            if !checked(h, id) {
                continue;
            }
            let time = |field, name| {
                parse_clock(&get_text(GetDlgItem(h, field))).ok_or_else(|| {
                    (
                        field,
                        format!("{} · {name} в формате ЧЧ:ММ, от 00:00 до 23:59", DAYS[i]),
                    )
                })
            };
            let start = time(id + 1, "укажи начало")?;
            let end = time(id + 2, "укажи окончание")?;
            *p = Some(Period::new(start, end).ok_or_else(|| {
                (
                    id + 2,
                    format!("{} · начало и окончание должны различаться", DAYS[i]),
                )
            })?);
        }
        Ok(QuietHours::weekly(days))
    }
    unsafe fn refresh(&self, h: HWND, apply: bool) {
        let at = now();
        self.preview_at.set(at);
        let text = match self.values(h) {
            Ok(quiet) => {
                if apply {
                    self.result.set(quiet);
                    EndDialog(h, IDOK as isize);
                    return;
                }
                quiet
                    .map(|q| q.preview(at))
                    .unwrap_or_else(|| "Тихие часы выключены. Выбери дни начала.".into())
            }
            Err((field, text)) => {
                if apply {
                    SetFocus(GetDlgItem(h, field));
                    SendDlgItemMessageW(h, field, EM_SETSEL, 0, -1);
                }
                text
            }
        };
        caption(h, PREVIEW, &text);
    }
    unsafe fn update_checks(&self, h: HWND) {
        let mut count = 0;
        for i in 0..7 {
            let id = day(i);
            let on = checked(h, id);
            count += usize::from(on);
            EnableWindow(GetDlgItem(h, id + 1), on as i32);
            EnableWindow(GetDlgItem(h, id + 2), on as i32);
        }
        set_checked(h, ALL, count == 7);
        EnableWindow(GetDlgItem(h, REPEAT), i32::from(count > 1));
    }
    unsafe fn copy_first(&self, h: HWND) {
        let mut days = (0..7).map(day).filter(|&id| checked(h, id));
        let Some(first) = days.next() else { return };
        let start = get_text(GetDlgItem(h, first + 1));
        let end = get_text(GetDlgItem(h, first + 2));
        if parse_clock(&start)
            .zip(parse_clock(&end))
            .and_then(|(a, b)| Period::new(a, b))
            .is_none()
        {
            return;
        }
        self.editing.set(true);
        for id in days {
            caption(h, id + 1, &start);
            caption(h, id + 2, &end);
        }
        self.editing.set(false);
    }
}
impl Form for Quiet<'_> {
    fn owner(&self) -> HWND {
        self.app.hwnd
    }
    fn valid(&self) -> bool {
        allowed(self.app, self.profile, false)
    }
    fn title(&self) -> &'static str {
        "Тихие часы"
    }
    fn dimensions(&self) -> (i32, i32) {
        if large() {
            (540, 376)
        } else {
            (466, 336)
        }
    }
    unsafe fn build(&self, h: HWND) -> Option<HWND> {
        label(h, HINT, "Время Windows. Ночь относится к дню начала.")?;
        let focus = button(h, ALL, "Все дни", BS_AUTOCHECKBOX)?;
        label(h, START_TITLE, "Начало")?;
        label(h, END_TITLE, "Окончание")?;
        let days = self.initial.map(QuietHours::days).unwrap_or_default();
        let fallback = days.iter().flatten().copied().next().unwrap_or(Period {
            start: 22 * 60,
            end: 7 * 60,
        });
        for (i, p) in days.into_iter().enumerate() {
            let id = day(i);
            button(h, id, NAMES[i], BS_AUTOCHECKBOX)?;
            set_checked(h, id, p.is_some());
            let p = p.unwrap_or(fallback);
            for (field, title, value) in [(id + 1, "начало", p.start), (id + 2, "окончание", p.end)]
            {
                // MSAA pairs an edit with its preceding static. Keep those
                // labels separate from the shared, visible column headings.
                label(h, field + 100, &format!("{}, {title}", NAMES[i]))?;
                edit(h, field, &clock(value), ES_CENTER, 5)?;
            }
        }
        label(h, PREVIEW, "")?;
        button(h, REPEAT, "Повторить первый интервал", BS_PUSHBUTTON)?;
        self.update_checks(h);
        self.refresh(h, false);
        Some(focus)
    }
    unsafe fn layout(&self, s: Size) {
        let text = if large() { 24 } else { 20 };
        let hint = text + 4;
        let y = 6 + hint;
        let top = y + text + 4;
        let gap = 8;
        let name_w = (s.w * 4 / 10).max(130);
        let col = (s.w - 24 - name_w - 2 * gap) / 2;
        let start = 12 + name_w + gap;
        let end = start + col + gap;
        s.put(HINT, 12, 6, s.w - 24, hint);
        s.put(ALL, 12, y, name_w, text);
        s.put(START_TITLE, start, y, col, text);
        s.put(END_TITLE, end, y, col, text);
        let bottom = s.footer() - text - 7;
        let step = |i: usize| top + (bottom - top) * i as i32 / 7;
        for i in 0..7 {
            let id = day(i);
            let h = (step(i + 1) - step(i) - 3).max(1);
            s.put(id, 12, step(i), name_w, h);
            s.put(id + 1, start, step(i), col, h);
            s.put(id + 2, end, step(i), col, h);
        }
        s.put(PREVIEW, 12, bottom + 1, s.w - 24, text);
        s.put(
            REPEAT,
            12,
            s.footer(),
            s.buttons_left() - 18,
            s.height - 10 - s.footer(),
        );
    }
    unsafe fn command(&self, h: HWND, id: i32, code: u32) {
        if self.editing.get() {
            return;
        }
        match id {
            IDOK => {
                self.refresh(h, true);
                return;
            }
            ALL => {
                let on = checked(h, ALL);
                for i in 0..7 {
                    set_checked(h, day(i), on)
                }
                self.update_checks(h);
            }
            REPEAT => self.copy_first(h),
            i if (day(0)..day(7)).contains(&i) && code == BN_CLICKED as u32 => {
                self.update_checks(h)
            }
            i if (day(0)..day(7)).contains(&i) && code == EN_CHANGE as u32 => {}
            _ => return,
        }
        self.refresh(h, false);
    }
    unsafe fn event(&self, h: HWND, msg: u32, _wp: usize) -> isize {
        if msg == WM_TIMER && self.preview_at.get() != now() {
            self.refresh(h, false);
        }
        0
    }
}
impl App {
    pub(crate) unsafe fn notice_quiet_dialog(
        &self,
        profile: &str,
        initial: Option<QuietHours>,
    ) -> Option<Option<QuietHours>> {
        let f = Quiet {
            app: self,
            profile,
            initial,
            result: Cell::new(None),
            editing: Cell::new(false),
            preview_at: Cell::new(0),
        };
        (f.run() && f.valid()).then(|| f.result.get())
    }
}

#[test]
fn quiet_editor_keeps_invalid_fields_and_changes_only_checked_days() {
    unsafe {
        let app = super::tests::synthetic_settings();
        let (session, _commands, _events) = network::memory_session();
        app.session.replace(Some(session));
        app.resume.borrow_mut().loaded = true;
        let f = Quiet {
            app: &app,
            profile: "synthetic",
            initial: None,
            result: Cell::new(None),
            editing: Cell::new(false),
            preview_at: Cell::new(0),
        };
        let original = crate::visual_system::text_scale();
        for percent in [100, 130] {
            crate::visual_system::set_text_scale(percent);
            let h = notice_dialog::specimen(&f);
            assert_eq!(f.values(h), Ok(None));
            assert_eq!(IsWindowEnabled(GetDlgItem(h, day(0) + 1)), 0);
            set_checked(h, ALL, true);
            f.command(h, ALL, 0);
            assert_eq!(f.values(h), Ok(QuietHours::new(1320, 420)));
            caption(h, day(0) + 1, "21:15");
            caption(h, day(0) + 2, "25:00");
            f.command(h, day(0) + 2, EN_CHANGE as u32);
            assert_eq!(f.values(h).unwrap_err().0, day(0) + 2);
            assert!(get_text(GetDlgItem(h, PREVIEW)).contains("ЧЧ:ММ"));
            assert_eq!(get_text(GetDlgItem(h, day(0) + 1)), "21:15");
            caption(h, day(0) + 2, "21:15");
            assert!(f.values(h).is_err());
            caption(h, day(0) + 2, "06:30");
            f.command(h, REPEAT, 0);
            assert_eq!(f.values(h), Ok(QuietHours::new(1275, 390)));
            for i in [5, 6] {
                caption(h, day(i) + 1, "23:00");
                caption(h, day(i) + 2, "09:30");
            }
            f.refresh(h, false);
            assert_eq!(
                f.values(h).unwrap().unwrap().display(),
                "Пн–Пт 21:15–06:30 · Сб–Вс 23:00–09:30"
            );
            notice_dialog::snapshot(h, &format!("settings-quiet-{percent}"));
            set_checked(h, day(5), false);
            f.update_checks(h);
            assert!(!checked(h, ALL));
            let q = f.values(h).unwrap().unwrap();
            assert!(q.active(week_minute(6, 5, 0)));
            assert!(!q.active(week_minute(0, 5, 0)));
            assert_ne!(DestroyWindow(h), 0);
            assert_eq!(app.resume.borrow().notices.quiet, None);
        }
        unsafe fn choose_all(h: HWND) {
            set_checked(h, ALL, true);
            SendMessageW(h, WM_COMMAND, ALL as usize, GetDlgItem(h, ALL) as isize);
        }
        notice_dialog::exercise(choose_all, IDCANCEL);
        assert!(app.notice_quiet_dialog("synthetic", None).is_none());
        notice_dialog::exercise(choose_all, IDOK);
        assert_eq!(
            app.notice_quiet_dialog("synthetic", None),
            Some(QuietHours::new(1320, 420))
        );
        crate::visual_system::set_text_scale(original);
        app.session.take();
        DestroyWindow(app.hwnd);
    }
}
