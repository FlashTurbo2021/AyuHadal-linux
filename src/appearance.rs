//! Wallpaper choices use stills from the chat renderer, independent of its clock.
use crate::{gdi::*, profiles::Settings, view::theme, wall};
use std::cell::RefCell;
use windows_sys::Win32::Graphics::Gdi::*;

pub const COMPARISON: i32 = 104;
pub const GALLERY: usize = 320;
pub const INTENSITY: usize = 323;
pub const SPEED: usize = 324;
pub const MOVEMENT: usize = 325;
// The first four commands predate the catalog. Keep their IDs and their order.
// 303 is the global animation switch, never a wallpaper command.
pub fn command(kind: u8) -> usize {
    300 + kind as usize + usize::from(kind >= 3)
}
pub fn wallpaper(id: usize) -> Option<u8> {
    let n = match id {
        300..=302 => id - 300,
        304.. => id - 301,
        _ => return None,
    };
    wall::CATALOG.get(n).map(|w| w.id)
}
pub fn wallpaper_name(kind: u8) -> &'static str {
    wall::name(kind)
}

pub fn gallery() -> impl Iterator<Item = (usize, u8, &'static str)> {
    [1, 2, wall::DEPTH, 0]
        .into_iter()
        .chain(4..=wall::MAX_WALLPAPER)
        .map(|id| (command(id), id, wallpaper_name(id)))
}
pub fn wall_visible(kind: u8, s: Settings) -> bool {
    kind != 0
        && kind <= wall::MAX_WALLPAPER
        && s.wallpaper_intensity > 0
        && !crate::visual_system::high_contrast()
        && (s.wallpaper_light || crate::visual_system::wallpaper_allowed())
}
pub fn wall_moves(kind: u8, s: Settings) -> bool {
    wall::animated(kind)
        && s.wallpaper_animated
        && wall_visible(kind, s)
        && crate::visual_system::motion_enabled(s.effective_motion())
}

pub const THEME: usize = 430;
pub const POSTS: usize = 431;
pub const SCALE: usize = 432;
pub const SIDEBAR: usize = 433;
pub const RESOURCES: usize = 434;
pub const ALIGNMENT: usize = 436;
pub const SELECTORS: [usize; 8] = [
    INTENSITY, SPEED, THEME, POSTS, SCALE, SIDEBAR, RESOURCES, ALIGNMENT,
];

pub fn value(s: Settings, id: usize) -> u16 {
    match id {
        INTENSITY => s.wallpaper_intensity,
        SPEED => s.wallpaper_speed,
        THEME => s.theme.into(),
        POSTS => s.wide_channel.into(),
        SCALE => s.text_scale,
        SIDEBAR => s.sidebar_width,
        RESOURCES => s.resource_profile.into(),
        ALIGNMENT => s.center_chats.into(),
        _ => unreachable!(),
    }
}

pub fn label(id: usize, n: u16) -> String {
    match id {
        THEME => ["По настройкам Windows", "Тёмная", "Светлая"][n.min(2) as usize].into(),
        POSTS => if n == 1 {
            "Широкие"
        } else {
            "Обычные"
        }
        .into(),
        SCALE | INTENSITY | SPEED => format!("{n}%"),
        SIDEBAR if n == 0 => "Авто".into(),
        SIDEBAR => {
            let unit = match (n % 100, n % 10) {
                (11..=14, _) => "пикселей",
                (_, 1) => "пиксель",
                (_, 2..=4) => "пикселя",
                _ => "пикселей",
            };
            format!("{n} {unit}")
        }
        RESOURCES => crate::visual_data::profile_label(n as u8).into(),
        ALIGNMENT => if n == 1 {
            "По центру"
        } else {
            "На всю ширину"
        }
        .into(),
        _ => unreachable!(),
    }
}

// Keep a dragged width in the list even when the window was resized since.
pub fn options(s: Settings, id: usize, window_width: i32) -> Vec<u16> {
    match id {
        INTENSITY | SPEED => {
            let mut list = if id == INTENSITY {
                vec![0, 25, 50, 75, 100, 125, 150]
            } else {
                vec![25, 50, 75, 100, 125, 150, 175, 200]
            };
            list.push(value(s, id));
            list.sort_unstable();
            list.dedup();
            list
        }
        THEME => vec![0, 1, 2],
        POSTS | ALIGNMENT => vec![0, 1],
        SCALE => crate::visual_data::TEXT_SCALES.to_vec(),
        RESOURCES => vec![0, 1, 2, 3],
        SIDEBAR => {
            let max = crate::visual_data::sidebar(window_width, 600) as u16;
            let mut widths = vec![0, 248, 280, 320, 360, 400, 460, 520, 600];
            widths.retain(|v| *v <= max);
            widths.extend([max, s.sidebar_width]);
            widths.sort_unstable();
            widths.dedup();
            widths
        }
        _ => vec![],
    }
}

pub fn pick(mut s: Settings, id: usize, values: &[u16], choice: usize) -> Option<Settings> {
    let &n = values.get(choice.checked_sub(1)?)?;
    if n == value(s, id) {
        return None;
    }
    match id {
        INTENSITY if n <= 150 => s.wallpaper_intensity = n,
        SPEED if (25..=200).contains(&n) => s.wallpaper_speed = n,
        THEME => s.theme = n as u8,
        POSTS => s.wide_channel = n == 1,
        SCALE => s.text_scale = n,
        SIDEBAR => s.sidebar_width = n,
        RESOURCES => s.resource_profile = n as u8,
        ALIGNMENT => s.center_chats = n == 1,
        _ => return None,
    }
    Some(s)
}

pub fn explanation(id: usize, s: Settings) -> &'static str {
    match id {
        THEME if crate::visual_system::high_contrast() => "Включена контрастная тема Windows",
        THEME => match s.theme {
            1 => "Тёмная тема независимо от цвета Windows",
            2 => "Светлая тема независимо от цвета Windows",
            _ => "Hadal меняет тему вместе с Windows",
        },
        RESOURCES => match s.resource_profile {
            1 => "Без анимации и миниатюр вложений",
            2 => "Без анимации",
            3 => "Без анимации, аватарок и миниатюр",
            _ => "Действуют выбранные настройки анимации и изображений",
        },
        INTENSITY => "Для всех обоев. При 0% остаётся однотонный фон",
        SPEED => "Скорость живых обоев. Обычная скорость — 100%",
        MOVEMENT if s.wallpaper == 0 => "Выберите рисунок, чтобы настроить движение",
        MOVEMENT if !s.wallpaper_animated => "Включить движение выбранных обоев",
        MOVEMENT if !s.motion => "Анимация отключена в настройках приложения",
        MOVEMENT if !wall_moves(s.wallpaper, s) => wallpaper_status(s),
        MOVEMENT => "Остановить движение обоев, сохранив рисунок",
        SIDEBAR => "Ширину также можно менять перетаскиванием границы списка",
        _ => "",
    }
}

/// The saved mode can be live while the current resource policy pauses motion.
pub fn wallpaper_status(s: Settings) -> &'static str {
    if s.wallpaper == 0 {
        "Без обоев"
    } else if crate::visual_system::high_contrast() {
        "Скрыты в контрастной теме"
    } else if !s.wallpaper_light && !crate::visual_system::wallpaper_allowed() {
        "Скрыты в светлой теме"
    } else if s.wallpaper_intensity == 0 {
        "Скрыты · интенсивность 0%"
    } else if !s.wallpaper_animated {
        "Статичные"
    } else if !s.motion {
        "Живые · анимация отключена"
    } else if s.build_quiet {
        "Живые · пауза для медиа"
    } else if s.resource_profile != 0 {
        "Живые · пауза для экономии"
    } else if !crate::visual_system::motion_enabled(true) {
        "Живые · пауза в Windows"
    } else {
        "Живые"
    }
}

pub fn motion_detail(s: Settings) -> &'static str {
    if s.build_quiet {
        "Анимация на паузе, пока отключена автозагрузка медиа"
    } else if s.resource_profile != 0 {
        "Анимацию отключил профиль расхода ресурсов"
    } else if !crate::visual_system::motion_enabled(true) {
        "Анимацию ограничивают настройки Windows или экономия заряда"
    } else {
        "Для стикеров, эффектов и живых обоев в активном окне"
    }
}

// One bounded sample per catalog entry. A hover, a scroll or changing
// playback speed never re-rasterizes the scene.
#[derive(Default)]
struct Still {
    key: (i32, i32, u32, u16),
    pixels: Vec<u32>,
}
thread_local! {
    static STILLS: RefCell<[Still;wall::CATALOG.len()]> = RefCell::new(Default::default());
}
pub fn release_stills() {
    STILLS.with_borrow_mut(|cache| *cache = Default::default());
}
fn still(width: usize, height: usize, kind: u8, card: u32, intensity: u16) -> Vec<u32> {
    let mut px = vec![0; width * height];
    wall::preview(&mut px, width, height, kind, intensity);
    round_sample(&mut px, width, height, card, (8 * height + 30) / 60);
    px
}

pub fn round_sample(px: &mut [u32], width: usize, height: usize, card: u32, radius: usize) {
    let radius = radius.min(width / 2).min(height / 2);
    for y in 0..radius {
        for x in 0..radius {
            let dx = (radius - x) as f32 - 0.5;
            let dy = (radius - y) as f32 - 0.5;
            let a = (radius as f32 + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
            for row in [y, height - 1 - y] {
                for col in [x, width - 1 - x] {
                    let pixel = &mut px[row * width + col];
                    let channel = |shift: u32| {
                        let fg = ((*pixel >> shift) & 255) as f32;
                        let bg = ((card >> shift) & 255) as f32;
                        ((fg * a + bg * (1. - a)).round() as u32) << shift
                    };
                    *pixel = channel(16) | channel(8) | channel(0);
                }
            }
        }
    }
}

pub unsafe fn preview(
    p: &Pen,
    [x, y, w, h]: [i32; 4],
    kind: u8,
    background: u32,
    intensity: u16,
) -> u32 {
    let rect = p.g.rect(x, y, w, h);
    if w <= 0 || h <= 0 || RectVisible(p.dc, &rect) == 0 {
        return background;
    }
    let t = theme();
    if kind == 0 || intensity == 0 || crate::visual_system::high_contrast() {
        p.pill(x, y, w, h, 8, t.wall, background);
        if w > 54 {
            let span = (w * 2 / 5).min(60);
            p.pill(x + 7, y + h / 2 - 13, span, 11, 6, t.bubble, t.wall);
            p.pill(x + w - span - 7, y + h / 2 + 2, span, 11, 6, t.own, t.wall);
        }
        return t.wall;
    }
    // At fractional DPI the destination height can vary by one physical
    // pixel during scrolling. Give the source a stable device-pixel size.
    let sw = p.g.s(w).clamp(1, 280);
    let sh = p.g.s(h).clamp(1, 136);
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = sw;
    info.bmiHeader.biHeight = -sh;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    STILLS.with_borrow_mut(|cache| {
        let sample = &mut cache[kind as usize];
        let color = crate::visual_system::resolve(background);
        if sample.key != (sw, sh, color, intensity) {
            sample.pixels = still(sw as usize, sh as usize, kind, color, intensity);
            sample.key = (sw, sh, color, intensity);
        }
        let scaled = sw != rect.right - rect.left || sh != rect.bottom - rect.top;
        let saved = if scaled { SaveDC(p.dc) } else { 0 };
        if saved != 0 {
            SetStretchBltMode(p.dc, HALFTONE);
            SetBrushOrgEx(p.dc, 0, 0, std::ptr::null_mut());
        }
        StretchDIBits(
            p.dc,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            0,
            0,
            sw,
            sh,
            sample.pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if saved != 0 {
            RestoreDC(p.dc, saved);
        }
        // Use the scene behind the checkmark when smoothing its outline,
        // including a pale wallpaper on a dark settings page and vice versa.
        let bx = ((w - 13) * sw / w).clamp(0, sw - 1);
        let by = (13 * sh / h).clamp(0, sh - 1);
        crate::visual_system::fixed_rgb(sample.pixels[(by * sw + bx) as usize])
    })
}

pub unsafe fn draw_card(p: &Pen, [x, y, w, h]: [i32; 4], kind: u8, selected: bool) {
    let t = theme();
    let edge = if selected { t.accent } else { t.line };
    outlined(
        p.dc,
        p.g.rect(x, y, w, h),
        p.g.s(13),
        t.base,
        t.base,
        edge,
        p.g.s(if selected { 2 } else { 1 }),
    );
    let title_h = if crate::visual_system::text_scale() > 110 {
        30
    } else {
        26
    };
    // Keep alternative previews legible even when the current background is off.
    let intensity = 100;
    let badge_bg = preview(
        p,
        [x + 5, y + 5, w - 10, h - title_h - 5],
        kind,
        t.base,
        intensity,
    );
    if selected {
        let bx = x + w - 28;
        p.pill(bx, y + 8, 20, 20, 10, t.accent, badge_bg);
        p.text(
            bx,
            y + 8,
            20,
            20,
            "\u{e73e}",
            TINY_ICON,
            t.on_accent,
            DT_CENTER,
        );
    }
    let name = wallpaper_name(kind);
    let font = if selected { BOLD } else { SUB };
    let label = if kind == 0 && p.label_width(name, font, title_h) > w - 8 {
        "Нет"
    } else {
        name
    };
    let fg = if selected { t.accent } else { t.ink };
    p.text(
        x + 3,
        y + h - title_h,
        w - 6,
        title_h,
        label,
        font,
        fg,
        DT_CENTER,
    );
}

pub unsafe fn comparison(p: &Pen, x: i32, y: i32, w: i32, s: Settings) {
    let t = theme();
    let half = (w - 12) / 2;
    for (i, title) in ["Переписка", "Канал"].into_iter().enumerate() {
        let xx = x + i as i32 * (half + 12);
        p.pill(xx, y, half, COMPARISON, 16, t.base, t.wall);
        p.text(
            xx + 8,
            y + 4,
            half - 16,
            30,
            title,
            BOLD,
            t.secondary,
            DT_CENTER,
        );
        let fw = half - 24;
        let fx = xx + 12;
        p.pill(fx, y + 36, fw, 56, 10, t.wall, t.base);
        if i == 0 {
            let inner = if s.center_chats { fw * 2 / 3 } else { fw };
            let bx = fx + (fw - inner) / 2;
            let bubble = (inner / 2).max(10);
            p.pill(bx + 8, y + 44, bubble - 12, 16, 8, t.bubble, t.wall);
            p.pill(
                bx + inner - bubble + 4,
                y + 68,
                bubble - 12,
                16,
                8,
                t.own,
                t.wall,
            );
        } else {
            let inner = if s.wide_channel { fw - 16 } else { fw * 3 / 5 };
            p.pill(
                fx + (fw - inner) / 2,
                y + 44,
                inner,
                40,
                8,
                t.bubble,
                t.wall,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallpaper_cards_keep_command_and_file_ids_separate() {
        assert_eq!(wallpaper(303), None);
        for (command, kind) in [(300, 0), (301, 1), (302, 2), (304, 3)] {
            assert_eq!(wallpaper(command), Some(kind));
            assert!(!wallpaper_name(kind).is_empty());
        }
        let mut ids = Vec::new();
        for (command, kind, name) in gallery() {
            assert_eq!(wallpaper(command), Some(kind));
            assert_eq!(name, wall::name(kind));
            ids.push(kind);
        }
        ids.sort_unstable();
        assert_eq!(ids, (0..=wall::MAX_WALLPAPER).collect::<Vec<_>>());
        assert_eq!(wallpaper(GALLERY), None);
    }

    #[test]
    fn wallpaper_status_respects_the_saved_mode_and_runtime_restrictions() {
        if crate::visual_system::high_contrast() {
            return;
        }
        let mut s = Settings {
            wallpaper: wall::DEPTH,
            wallpaper_animated: false,
            ..Default::default()
        };
        assert_eq!(wallpaper_status(s), "Статичные");
        assert!(!wall_moves(s.wallpaper, s));
        s.wallpaper_animated = true;
        s.motion = false;
        assert!(wallpaper_status(s).contains("отключена"));
        assert!(!wall_moves(s.wallpaper, s));
        s.motion = true;
        s.build_quiet = true;
        assert!(wallpaper_status(s).contains("пауза"));
        assert!(!wall_moves(s.wallpaper, s));
        s.build_quiet = false;
        assert_eq!(
            wall_moves(s.wallpaper, s),
            crate::visual_system::motion_enabled(true)
        );
        s.wallpaper = 0;
        assert_eq!(wallpaper_status(s), "Без обоев");
        assert!(!wall_moves(s.wallpaper, s));
    }

    #[test]
    fn depth_thumbnail_has_ink_and_blends_into_both_card_colours() {
        for (w, h) in [(96, 88), (185, 110), (247, 132), (329, 154), (430, 176)] {
            for card in [0x191c20, 0xf9faff] {
                let px = still(w, h, wall::DEPTH, card, 100);
                assert_eq!(px.len(), w * h);
                assert_eq!((px[0], px[px.len() - 1]), (card, card));
                let wall = crate::visual_system::tone::WALL;
                let inside = &px[w * h / 4..w * h * 3 / 4];
                assert!(inside.iter().filter(|&&c| c != wall).count() > inside.len() / 20);
            }
        }
    }

    #[test]
    fn appearance_selections_are_explicit_and_cancel_is_a_no_op() {
        let s = Settings {
            text_scale: 130,
            sidebar_width: 387,
            ..Default::default()
        };
        for id in SELECTORS {
            let opts = options(s, id, 710);
            assert_eq!(opts.iter().filter(|n| **n == value(s, id)).count(), 1);
            assert_eq!(pick(s, id, &opts, 0), None);
            assert_eq!(pick(s, id, &opts, opts.len() + 1), None);
            for (i, &n) in opts.iter().enumerate() {
                let next = pick(s, id, &opts, i + 1);
                if n == value(s, id) {
                    assert!(next.is_none())
                } else {
                    assert_eq!(value(next.unwrap(), id), n)
                }
            }
        }
        assert_eq!(
            pick(s, SCALE, &options(s, SCALE, 710), 3),
            Some(Settings {
                text_scale: 110,
                ..s
            })
        );
        assert_eq!(
            pick(s, SIDEBAR, &options(s, SIDEBAR, 710), 1),
            Some(Settings {
                sidebar_width: 0,
                ..s
            })
        );
    }
}
