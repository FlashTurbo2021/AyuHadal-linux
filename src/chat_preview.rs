//! Sidebar imagery uses the shared, visibility-bounded thumbnail queue.
use crate::{
    dialogs::Message,
    gdi::Pen,
    media::File,
    model::{Chat, Model},
    preview_privacy, visual_system, App,
};
use std::cell::RefCell;
use windows_sys::Win32::Graphics::Gdi::*;

struct Tile<'a> {
    file: &'a File,
    local_only: bool,
}

fn tile(msg: &Message) -> Option<Tile<'_>> {
    if msg.restricted
        || msg.protected
        || msg.pending
        || msg.failed
        || msg.local_deleted
        || msg.id <= 0
        || preview_privacy::service(msg.sender)
    {
        return None;
    }
    if let Some(article) = &msg.article {
        return article
            .rich
            .as_ref()
            .and(article.thumb.as_ref())
            .map(|file| Tile {
                file,
                local_only: false,
            });
    }
    let item = msg.attachment.as_deref()?;
    if item.spoiler
        || !matches!(
            item.kind.as_str(),
            "photo" | "video" | "animation" | "video_note"
        )
    {
        return None;
    }
    let file = item
        .thumb
        .as_ref()
        .or_else(|| (item.kind == "photo").then_some(&item.file))?;
    let local_only = file.id == item.file.id;
    if local_only && item.kind != "photo" {
        return None;
    }
    Some(Tile { file, local_only })
}

fn latest(c: &Chat) -> Option<&Message> {
    let chat = c.real.as_ref()?;
    let last = &c.recent.last()?.data;
    if c.private
        || c.blocked
        || last.chat_id != chat.id
        || chat.kind == "secret"
        || preview_privacy::service(chat.id)
        || chat.preview == preview_privacy::HIDDEN
        || last.date != chat.date
        || c.server_last_message != last.id
    {
        return None;
    }
    Some(last)
}

/// Do not retain another copy of a message just for this strip. When paging
/// evicts the server's last message, the row returns to its text-only preview.
pub(crate) unsafe fn draw(p: &Pen, a: &App, m: &Model, c: &Chat, [x, y, w, h]: [i32; 4]) -> i32 {
    if m.stream || a.locked.get() || !a.preferences.get().effective_thumbnails() || h < 12 || w < 62
    {
        return 0;
    }
    let Some(last) = latest(c) else { return 0 };
    if tile(last).is_none() {
        return 0;
    }
    let side = h.clamp(12, 19);
    let limit = ((w - 44) / (side + 2)).clamp(1, 3) as usize;
    let mut count = 1;
    if last.album_id != 0 {
        for row in c.recent.iter().rev().skip(1).take(limit - 1) {
            let item = &row.data;
            if item.chat_id != last.chat_id
                || item.album_id != last.album_id
                || tile(item).is_none()
            {
                break;
            }
            count += 1;
        }
    }
    let mut used = 0;
    for row in &c.recent[c.recent.len() - count..] {
        let Some(tile) = tile(&row.data) else {
            continue;
        };
        let rect = [x + used, y + (h - side) / 2, side, side];
        let painted = if tile.local_only {
            a.photo_file_preview(p, tile.file, rect, 4, false, true)
        } else {
            a.media_tile_preview(p, tile.file, rect, 4)
        };
        // A missing thumbnail must never turn into a blank strip.
        if painted {
            used += side + 2;
        }
    }
    if used > 0 {
        used + 3
    } else {
        0
    }
}

#[derive(Default)]
struct Badge {
    key: [u32; 4],
    pixels: Vec<u32>,
}

fn segment(x: f32, y: f32, [a, b]: [f32; 2], [c, d]: [f32; 2]) -> f32 {
    let (u, v) = (c - a, d - b);
    let t = (((x - a) * u + (y - b) * v) / (u * u + v * v)).clamp(0., 1.);
    (x - a - u * t).powi(2) + (y - b - v * t).powi(2)
}

impl Badge {
    fn raster(&mut self, size: usize, bg: u32, blue: u32, ink: u32) {
        let key = [size as u32, bg, blue, ink];
        if self.key == key {
            return;
        }
        self.key = key;
        self.pixels.resize(size * size, 0);
        for (i, pixel) in self.pixels.iter_mut().enumerate() {
            let (mut badge, mut tick) = (0u32, 0u32);
            for s in 0..16 {
                let x = (4 * (i % size) + s % 4) as f32 * 4. / size as f32 + 2. / size as f32 - 8.;
                let y = (4 * (i / size) + s / 4) as f32 * 4. / size as f32 + 2. / size as f32 - 8.;
                let radius = 7.24 + 0.53 * (x.atan2(y) * 10.).cos();
                if x * x + y * y <= radius * radius {
                    if segment(x, y, [-3.4, 0.0], [-1.0, 2.4]).min(segment(
                        x,
                        y,
                        [-1.0, 2.4],
                        [3.5, -2.25],
                    )) < 0.85
                    {
                        tick += 1;
                    } else {
                        badge += 1;
                    }
                }
            }
            let blend = |shift: u32| {
                let channel = |rgb: u32| (rgb >> shift) & 255;
                ((channel(blue) * badge
                    + channel(ink) * tick
                    + channel(bg) * (16 - badge - tick)
                    + 8)
                    / 16)
                    << shift
            };
            *pixel = blend(16) | blend(8) | blend(0);
        }
    }
}

thread_local! {
    static BADGES: RefCell<[Badge; 4]> = RefCell::default();
}

pub(crate) unsafe fn verified_mark(p: &Pen, [x, y, w, h]: [i32; 4], bg: u32) {
    let rect = p.g.rect(x, y, w, h);
    let n = (rect.right - rect.left).min(rect.bottom - rect.top);
    if !(6..=96).contains(&n) || RectVisible(p.dc, &rect) == 0 {
        return;
    }
    let bg = visual_system::resolve(bg);
    let (blue, ink) = if visual_system::high_contrast() {
        (visual_system::resolve(0xffffff), visual_system::resolve(0))
    } else {
        (
            if visual_system::wallpaper_allowed() {
                0x3996ed
            } else {
                0x176ec8
            },
            0xffffff,
        )
    };
    BADGES.with(|cache| {
        let mut cache = cache.borrow_mut();
        let k = [n as u32, bg, blue, ink];
        let i = cache
            .iter()
            .position(|v| v.key == k)
            .unwrap_or(cache.len() - 1);
        cache[..=i].rotate_right(1);
        cache[0].raster(n as usize, bg, blue, ink);
        let mut info: BITMAPINFO = std::mem::zeroed();
        let b = &mut info.bmiHeader;
        b.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        b.biWidth = n;
        b.biHeight = -n;
        b.biPlanes = 1;
        b.biBitCount = 32;
        SetDIBitsToDevice(
            p.dc,
            rect.left,
            rect.top,
            n as u32,
            n as u32,
            0,
            0,
            0,
            n as u32,
            cache[0].pixels.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
        );
    });
}

#[cfg(test)]
pub(crate) fn sample(c: &mut Chat, duo: bool) {
    use serde_json::json;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let d = c.real.as_ref().unwrap();
    let (chat, date) = (d.id, d.date);
    for i in 0..=i32::from(duo) {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let id = 71000 + serial as i64;
        let mut dib = vec![0u8; 40];
        dib[0] = 40;
        dib[4] = 64;
        dib[8] = 64;
        dib[12] = 1;
        dib[14] = 32;
        let colors = if i == 1 {
            [0x142946u32, 0x337699, 0x67cee0, 0xbce7eb]
        } else {
            [0x3c2a52, 0x95619c, 0xe68c7f, 0xffd490]
        };
        for y in (0i32..64).rev() {
            for x in 0i32..64 {
                let rgb = if y > 38 + (x - 12).abs() / 3 {
                    colors[0]
                } else if y > 22 + (x - 45).abs() / 2 {
                    colors[1]
                } else if (x - 21).pow(2) + (y - 18).pow(2) < 88 {
                    0xfff9cd
                } else if y > 26 {
                    colors[2]
                } else {
                    colors[3]
                };
                dib.extend_from_slice(&rgb.to_le_bytes());
            }
        }
        let folder = std::env::temp_dir().join(format!(
            "hadal-preview-{}-{serial}-{}",
            std::process::id(),
            crate::profiles::nonce().unwrap()
        ));
        std::fs::create_dir(&folder).unwrap();
        let temp = Arc::new(crate::paste::Temporary(folder.join("preview.png")));
        crate::clip_png::save_dib(&dib, &temp.0).unwrap();
        let mut data=crate::dialogs::message(&json!({"@type":"message","id":id,"chat_id":chat,
            "date":date,"can_be_saved":true,"media_album_id":if duo{"845"}else{"0"},
            "content":{"@type":"messagePhoto","photo":{"sizes":[{"type":"m","width":64,"height":64,
                "photo":{"@type":"file","id":id,"local":{"is_downloading_completed":true,"path":temp.0}}}]}}})).unwrap();
        data.attachment.as_mut().unwrap().file._temp = Some(temp);
        c.server_last_message = id;
        c.recent.push(crate::model::Line {
            data,
            time: String::new(),
            body: String::new(),
        });
    }
}
