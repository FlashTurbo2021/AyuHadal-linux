//! Wallpaper choices use stills from the chat renderer, independent of its clock.
use crate::{gdi::*, profiles::Settings, view::theme, wall};
use std::cell::RefCell;
use windows_sys::Win32::Graphics::Gdi::*;

const GAP: i32 = 12;
pub const TILE: i32 = 128;
const IMAGE: i32 = 88;
pub const COMPARISON: i32 = 104;
pub const CHOICES: [(u8, &str); 3] = [(1, "Волны"), (2, "Звёзды"), (0, "Без обоев")];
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
    } else {
        "Только в активном окне, если разрешено в Windows"
    }
}

pub fn bounds(x: i32, w: i32, i: i32) -> (i32, i32) {
    let start = (w + GAP) * i / 3;
    let end = (w + GAP) * (i + 1) / 3 - GAP;
    (x + start, end - start)
}

// Two small DIBs in logical units. DPI and hover changes only affect their blits.
thread_local! {
    static STILLS: RefCell<[(u32,Vec<u32>); 2]> = const { RefCell::new([(0, Vec::new()), (0, Vec::new())]) };
}

fn still(width: usize, kind: u8, card: u32) -> Vec<u32> {
    let height = IMAGE as usize;
    let mut px = vec![0; width * height];
    if kind == 2 {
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
    let radius = 10.min(width / 2);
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
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -IMAGE;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    STILLS.with_borrow_mut(|cache| {
        let (bg, px) = &mut cache[(kind - 1) as usize];
        let color = crate::visual_system::resolve(t.base);
        if px.len() != (w * IMAGE) as usize || *bg != color {
            *px = still(w as usize, kind, color);
            *bg = color;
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
            w,
            IMAGE,
            px.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if saved != 0 {
            RestoreDC(p.dc, saved);
        }
    });
}

/// All three wallpapers share the exact same label and bubble geometry.
pub unsafe fn draw(p: &Pen, x: i32, y: i32, w: i32, s: Settings, hot: usize) {
    let t = theme();
    let p = &Pen {
        underlay: None,
        ..*p
    };
    let (_, min_card) = bounds(0, w, 0);
    let sample = if min_card < 120 {
        ["Да?", "Да!"]
    } else {
        ["Как ты?", "Хорошо"]
    };
    let text_w = sample
        .iter()
        .map(|txt| p.label_width(txt, SUB, 28))
        .max()
        .unwrap_or(0);
    let bubble = (text_w + 20).min(min_card - 32);
    for (i, (kind, name)) in CHOICES.into_iter().enumerate() {
        let (left, width) = bounds(x, w, i as i32);
        if RectVisible(p.dc, &p.g.rect(left, y, width, TILE)) == 0 {
            continue;
        }
        let selected = s.wallpaper == kind;
        let hover = hot == 300 + usize::from(kind);
        let edge = if selected {
            t.accent
        } else if hover {
            t.soft
        } else {
            t.line
        };
        card(p, left, y, width, if selected { 2 } else { 1 }, edge);
        preview(p, left + 8, y + 8, width - 16, kind);
        // The two animated wallpapers only run in dark mode. Keep their
        // sample bubbles and corner compositing in that same palette even
        // when the surrounding settings window is light.
        let sample_color = |c| {
            if kind != 0 && !crate::visual_system::high_contrast() {
                crate::visual_system::fixed_rgb(c)
            } else {
                c
            }
        };
        let background = sample_color(t.wall);
        if bubble > text_w {
            for (dx, dy, txt, fill) in [
                (16, 34, sample[0], t.bubble),
                (width - 16 - bubble, 62, sample[1], t.own),
            ] {
                p.pill(
                    left + dx,
                    y + dy,
                    bubble,
                    24,
                    10,
                    sample_color(fill),
                    background,
                );
                p.text(
                    left + dx,
                    y + dy,
                    bubble,
                    24,
                    txt,
                    SUB,
                    sample_color(t.ink),
                    DT_CENTER,
                );
            }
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
