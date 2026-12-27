//! Telegram Desktop folder masks in TDLib order. The rail and the smaller
//! chat-source marks have separate reusable slots on each UI thread.
use crate::gdi::Pen;
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::Win32::Graphics::Gdi::*;

pub const NAMES: [&str; 30] = [
    "All", "Unread", "Unmuted", "Bots", "Channels", "Groups", "Private", "Custom", "Setup", "Cat",
    "Crown", "Favorite", "Flower", "Game", "Home", "Love", "Mask", "Party", "Sport", "Study",
    "Trade", "Travel", "Work", "Airplane", "Book", "Light", "Like", "Money", "Note", "Palette",
];
pub const LABELS: [&str; NAMES.len()] = [
    "Все чаты",
    "Непрочитанные",
    "Со звуком",
    "Боты",
    "Каналы",
    "Группы",
    "Личные",
    "Папка",
    "Настройки",
    "Кот",
    "Корона",
    "Избранное",
    "Цветок",
    "Игры",
    "Дом",
    "Сердце",
    "Маска",
    "Праздник",
    "Спорт",
    "Учёба",
    "Торговля",
    "Путешествия",
    "Работа",
    "Самолёт",
    "Книга",
    "Свет",
    "Нравится",
    "Деньги",
    "Заметка",
    "Палитра",
];
const MASKS: &[u8] = include_bytes!("../assets/folder-icons.bin");
const SIDE: usize = 108;
const CUSTOM: usize = 7;

fn icon_id(name: &str) -> usize {
    NAMES.iter().position(|&s| s == name).unwrap_or(CUSTOM)
}

fn decode(id: usize, mask: &mut [u8; SIDE * SIDE]) -> Option<()> {
    let table = 4 * (NAMES.len() + 1);
    let at = |i: usize| -> Option<usize> {
        let value = u32::from_le_bytes(MASKS.get(i * 4..i * 4 + 4)?.try_into().ok()?);
        table.checked_add(value as usize)
    };
    let bytes = MASKS.get(at(id)?..at(id + 1)?)?;
    if bytes.len() % 2 != 0 {
        return None;
    }
    let mut offset = 0;
    for run in bytes.chunks_exact(2) {
        let end = offset + run[0] as usize;
        mask.get_mut(offset..end)?.fill(run[1]);
        offset = end;
    }
    (offset == mask.len()).then_some(())
}

// Exact area coverage. The outer six pixels on each side of the upstream
// 108px canvas are empty; keep the same optical origin for every icon.
fn raster(
    id: usize,
    side: usize,
    color: u32,
    mut emit: impl FnMut(usize, usize, u32),
) -> Option<()> {
    const PAD: usize = 6;
    const SOURCE: usize = SIDE - 2 * PAD;
    let mut mask = [0; SIDE * SIDE];
    decode(id, &mut mask)?;
    for y in 0..side {
        let top = y * SOURCE;
        let bottom = top + SOURCE;
        for x in 0..side {
            let left = x * SOURCE;
            let right = left + SOURCE;
            let mut sum = 0;
            for sy in top / side..bottom.div_ceil(side) {
                let h = bottom.min((sy + 1) * side) - top.max(sy * side);
                let row = (PAD + sy) * SIDE + PAD;
                for sx in left / side..right.div_ceil(side) {
                    let w = right.min((sx + 1) * side) - left.max(sx * side);
                    sum += mask[row + sx] as usize * h * w;
                }
            }
            let a = ((sum + SOURCE * SOURCE / 2) / (SOURCE * SOURCE)) as u32;
            let channel = |shift: u32| (((color >> shift) & 255) * a + 127) / 255;
            emit(
                x,
                y,
                (a << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0),
            );
        }
    }
    Some(())
}

struct Sheet {
    dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
    pixels: *mut u32,
    cell: usize,
    cache: [Option<(usize, u32)>; NAMES.len()],
}

impl Sheet {
    unsafe fn create(target: HDC, cell: usize) -> Option<Self> {
        let dc = CreateCompatibleDC(target);
        if dc.is_null() {
            return None;
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = (cell * NAMES.len()) as i32;
        info.bmiHeader.biHeight = -(cell as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        if bitmap.is_null() || pixels.is_null() {
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            DeleteDC(dc);
            return None;
        }
        let original = SelectObject(dc, bitmap);
        if original.is_null() {
            DeleteObject(bitmap);
            DeleteDC(dc);
            return None;
        }
        Some(Self {
            dc,
            bitmap,
            original,
            pixels: pixels.cast(),
            cell,
            cache: [None; NAMES.len()],
        })
    }

    unsafe fn load(&mut self, id: usize, size: usize, color: u32) -> Option<i32> {
        let offset = id * self.cell;
        if self.cache[id] != Some((size, color)) {
            if self.cache[id].is_some() {
                GdiFlush();
            }
            let width = self.cell * NAMES.len();
            let pixels = std::slice::from_raw_parts_mut(self.pixels, width * self.cell);
            raster(id, size, color, |x, y, value| {
                pixels[y * width + offset + x] = value
            })?;
            self.cache[id] = Some((size, color));
        }
        Some(offset as i32)
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.original);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
thread_local! {
    static SHEET: RefCell<Option<Sheet>> = const { RefCell::new(None) };
    static MARKS: RefCell<Option<Sheet>> = const { RefCell::new(None) };
}

pub unsafe fn draw(p: &Pen, name: &str, [x, y, w, h]: [i32; 4], ink: u32, bg: u32, selected: bool) {
    let r = p.g.rect(x, y, w, h);
    if RectVisible(p.dc, &r) == 0 {
        return;
    }
    let small = w.min(h) <= 16;
    let cell = p.g.s(if small { 16 } else { 24 }).clamp(1, 96) as usize;
    let side = (r.right - r.left).min(r.bottom - r.top).min(cell as i32);
    if side < 1 {
        return;
    }
    let mut color = crate::visual_system::resolve(ink);
    if color == crate::visual_system::resolve(bg) {
        color = if selected {
            GetSysColor(COLOR_HIGHLIGHTTEXT)
        } else {
            GetSysColor(COLOR_WINDOWTEXT)
        }
        .swap_bytes()
            >> 8;
    }
    let sheet = if small { &MARKS } else { &SHEET };
    sheet.with(|cache| {
        let Ok(mut sheet) = cache.try_borrow_mut() else {
            return;
        };
        if sheet.as_ref().is_none_or(|s| s.cell != cell) {
            *sheet = Sheet::create(p.dc, cell);
        }
        let Some(sheet) = sheet.as_mut() else { return };
        let Some(src_x) = sheet.load(icon_id(name), side as usize, color) else {
            return;
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        GdiAlphaBlend(
            p.dc,
            r.left + (r.right - r.left - side) / 2,
            r.top + (r.bottom - r.top - side) / 2,
            side,
            side,
            sheet.dc,
            src_x,
            0,
            side,
            side,
            blend,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tdlib_folder_names_have_distinct_masks_and_empty_margins() {
        let mut seen = std::collections::BTreeSet::new();
        for (i, name) in NAMES.iter().enumerate() {
            assert_eq!(icon_id(name), i);
            let mut mask = [0; SIDE * SIDE];
            decode(i, &mut mask).unwrap();
            assert!(mask.iter().any(|&a| a > 200));
            assert!(seen.insert(mask.to_vec()));
            for (p, &a) in mask.iter().enumerate() {
                if a != 0 {
                    assert!((6..SIDE - 6).contains(&(p / SIDE)));
                    assert!((6..SIDE - 6).contains(&(p % SIDE)));
                }
            }
            for side in [16, 20, 22, 24, 28, 30, 32, 33, 36, 42, 48, 96] {
                let mut partial = false;
                raster(i, side, 0xb8cdef, |x, y, pixel| {
                    assert!(x < side && y < side);
                    let a = pixel >> 24;
                    partial |= a > 0 && a < 255;
                    for shift in [0, 8, 16] {
                        assert!((pixel >> shift) & 255 <= a);
                    }
                })
                .unwrap();
                assert!(partial);
            }
        }
        assert_eq!(icon_id("Unknown future icon"), icon_id("Custom"));
    }
}
