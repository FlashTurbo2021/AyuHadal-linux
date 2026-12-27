//! Wallpaper choices use stills from the chat renderer, independent of its clock.
use crate::{gdi::*, profiles::Settings, view::theme, wall};
use std::cell::RefCell;
use windows_sys::Win32::Graphics::Gdi::*;

const GAP: i32 = 12;
const TILE: i32 = 128;
const IMAGE: i32 = 88;
pub const COMPARISON: i32 = 104;
// Command 303 belongs to the animation switch, even when the wallpaper is still.
pub const CHOICES: [(usize, u8, &str); 4] = [
    (301, 1, "Волны"),
    (302, 2, "Звёзды"),
    (304, wall::DEPTH, "Глубина"),
    (300, 0, "Без обоев"),
];

pub fn wallpaper(id: usize) -> Option<u8> {
    CHOICES.iter().find(|c| c.0 == id).map(|c| c.1)
}

pub fn wallpaper_name(kind: u8) -> &'static str {
    CHOICES.iter().find(|c| c.1 == kind).map_or("", |c| c.2)
}
pub const THEME: usize = 430;
pub const POSTS: usize = 431;
pub const SCALE: usize = 432;
pub const SIDEBAR: usize = 433;
pub const RESOURCES: usize = 434;
pub const ALIGNMENT: usize = 436;
pub const SELECTORS: [usize; 6] = [THEME, POSTS, SCALE, SIDEBAR, RESOURCES, ALIGNMENT];

pub fn value(s: Settings, id: usize) -> u16 {
    match id {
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
        SCALE => format!("{n}%"),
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
            2 => "Светлая тема без обоев",
            _ => "Hadal меняет тему вместе с Windows",
        },
        RESOURCES => match s.resource_profile {
            1 => "Без анимации и миниатюр вложений",
            2 => "Без анимации",
            3 => "Без анимации, аватарок и миниатюр",
            _ => "Действуют выбранные настройки анимации и изображений",
        },
        SIDEBAR => "Ширину также можно менять перетаскиванием границы списка",
        _ => "",
    }
}

pub fn motion_detail(s: Settings) -> &'static str {
    if !crate::visual_system::wallpaper_allowed() {
        "Обои видны только в тёмной теме. Анимация зависит от настроек Windows"
    } else if s.build_quiet {
        "Анимация на паузе, пока отключена автозагрузка медиа"
    } else if s.resource_profile != 0 {
        "Анимацию отключил профиль расхода ресурсов"
    } else if !crate::visual_system::motion_enabled(true) {
        "Анимацию ограничивают настройки Windows или экономия заряда"
    } else if s.wallpaper == wall::DEPTH {
        "Для стикеров и эффектов. Обои «Глубина» остаются неподвижными"
    } else {
        "Только в активном окне, если разрешено в Windows"
    }
}

// At 130% text, keep enough room for both the label and the checked state.
// The measured page, hit tests and paint pass use these same card rectangles.
pub fn bounds(w: i32, i: usize) -> [i32; 4] {
    let columns = if w >= 4 * 112 + 3 * GAP { 4 } else { 2 };
    let col = i as i32 % columns;
    let row = i as i32 / columns;
    let start = (w + GAP) * col / columns;
    let end = (w + GAP) * (col + 1) / columns - GAP;
    [start, row * (TILE + GAP), end - start, TILE]
}

pub fn cards_height(w: i32) -> i32 {
    bounds(w, CHOICES.len() - 1)[1] + TILE
}

// Keep the vector sample at device resolution. Only a resize, DPI change or
// palette change needs a new sample. Hover and selection reuse the same DIB.
#[derive(Default)]
struct Still {
    key: (i32, i32, u32),
    pixels: Vec<u32>,
}
thread_local! {
    static STILLS: RefCell<[Still; CHOICES.len() - 1]> = RefCell::new(Default::default());
}

fn still(width: usize, height: usize, kind: u8, card: u32) -> Vec<u32> {
    let mut px = vec![0; width * height];
    if kind == wall::DEPTH {
        wall::depth::preview(&mut px, width, height);
    } else if kind == 2 {
        // Keep a full scene's density. Retain peak luminance when shrinking
        // single-pixel stars, which would otherwise disappear at this scale.
        let stride = width * 3;
        let mut sky = vec![0; stride * height * 3];
        wall::render(&mut sky, stride, height * 3, 7.5, kind);
        for (y, row) in sky.chunks_exact(stride).enumerate() {
            let dst = &mut px[y / 3 * width..];
            for (p, stars) in dst.iter_mut().zip(row.chunks_exact(3)) {
                *p = (*p).max(stars[0]).max(stars[1]).max(stars[2]);
            }
        }
    } else {
        wall::render(&mut px, width, height, 2.4, kind);
    }
    // Blend each RGB channel once into the resolved card colour.
    let radius = ((10 * height + IMAGE as usize / 2) / IMAGE as usize).min(width / 2);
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
    px
}

// A single antialiased pass keeps the border aligned at fractional DPI.
unsafe fn card(p: &Pen, x: i32, y: i32, w: i32, d: i32, edge: u32) {
    let t = theme();
    outlined(
        p.dc,
        p.g.rect(x, y, w, TILE),
        p.g.s(18),
        t.base,
        t.wall,
        edge,
        p.g.s(d),
    );
}

unsafe fn preview(p: &Pen, x: i32, y: i32, w: i32, kind: u8) {
    let rect = p.g.rect(x, y, w, IMAGE);
    if w <= 0 || RectVisible(p.dc, &rect) == 0 {
        return;
    }
    let t = theme();
    if kind == 0 || crate::visual_system::high_contrast() {
        p.pill(x, y, w, IMAGE, 10, t.wall, t.base);
        return;
    }
    let (sw, sh) = if kind == wall::DEPTH {
        (
            (rect.right - rect.left).clamp(1, w * 2),
            (rect.bottom - rect.top).clamp(1, IMAGE * 2),
        )
    } else {
        (w, IMAGE)
    };
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = sw;
    info.bmiHeader.biHeight = -sh;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    STILLS.with_borrow_mut(|cache| {
        let sample = &mut cache[(kind - 1) as usize];
        let color = crate::visual_system::resolve(t.base);
        if sample.key != (sw, sh, color) {
            sample.pixels = still(sw as usize, sh as usize, kind, color);
            sample.key = (sw, sh, color);
        }
        let saved = SaveDC(p.dc);
        if saved != 0 && p.g.dpi != 96 {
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
    });
}

/// The same miniature conversation leaves the upper half of each sample clear.
pub unsafe fn draw(p: &Pen, x: i32, y: i32, w: i32, s: Settings, hot: usize) {
    let t = theme();
    let p = &Pen {
        underlay: None,
        ..*p
    };
    for (i, (id, kind, name)) in CHOICES.into_iter().enumerate() {
        let [dx, dy, width, _] = bounds(w, i);
        let (left, y) = (x + dx, y + dy);
        if RectVisible(p.dc, &p.g.rect(left, y, width, TILE)) == 0 {
            continue;
        }
        let selected = s.wallpaper == kind;
        let hover = hot == id;
        let edge = if selected {
            t.accent
        } else if hover {
            t.soft
        } else {
            t.line
        };
        card(p, left, y, width, if selected { 2 } else { 1 }, edge);
        preview(p, left + 8, y + 8, width - 16, kind);
        // Wallpapers use the dark palette even in a light settings window.
        let sample_color = |c| {
            if kind != 0 && !crate::visual_system::high_contrast() {
                crate::visual_system::fixed_rgb(c)
            } else {
                c
            }
        };
        let background = sample_color(t.wall);
        let incoming = ((width - 28) * 55 / 100).min(84);
        let outgoing = incoming * 3 / 4;
        if incoming > 12 {
            p.pill(
                left + 15,
                y + 49,
                incoming,
                17,
                8,
                sample_color(t.bubble),
                background,
            );
            p.pill(
                left + width - 15 - outgoing,
                y + 70,
                outgoing,
                17,
                8,
                sample_color(t.own),
                background,
            );
        }
        if selected {
            let badge = left + width - 34;
            p.pill(
                badge,
                y + 12,
                20,
                20,
                10,
                sample_color(t.accent),
                background,
            );
            p.text(
                badge,
                y + 12,
                20,
                20,
                "\u{e73e}",
                TINY_ICON,
                sample_color(t.on_accent),
                DT_CENTER,
            );
        }
        let caption = if kind == 0 && p.label_width(name, BOLD, 36) > width - 12 {
            "Нет"
        } else {
            name
        };
        p.text(
            left + 6,
            y + IMAGE + 8,
            width - 12,
            TILE - IMAGE - 8,
            caption,
            if selected { BOLD } else { SUB },
            if selected { t.accent } else { t.ink },
            DT_CENTER,
        );
    }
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
        for w in [323, 483, 484, 580, 678, 960] {
            let rects: Vec<_> = (0..CHOICES.len()).map(|i| bounds(w, i)).collect();
            for (i, &[x, y, width, h]) in rects.iter().enumerate() {
                assert!(x >= 0 && width >= 112 && x + width <= w);
                assert!(y >= 0 && y + h <= cards_height(w));
                for &[other_x, other_y, other_w, other_h] in &rects[..i] {
                    assert!(other_x + other_w + GAP <= x || other_y + other_h + GAP <= y);
                }
            }
        }
    }

    #[test]
    fn depth_thumbnail_has_ink_and_blends_into_both_card_colours() {
        for (w, h) in [(96, 88), (185, 110), (247, 132), (329, 154), (430, 176)] {
            for card in [0x191c20, 0xf9faff] {
                let px = still(w, h, wall::DEPTH, card);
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
