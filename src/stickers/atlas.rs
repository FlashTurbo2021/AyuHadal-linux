//! Single picker-owned bitmap. Only immutable Unicode artwork from the
//! built-in catalog enters it. No downloaded previews or chat pixels.
use super::*;

const COLUMNS: usize = 12;
const MAX_BYTES: usize = 2 * 1024 * 1024;
type Key = (&'static str, u32);

struct Tiles {
    dc: HDC,
    bitmap: HBITMAP,
    original: HGDIOBJ,
    side: i32,
    dpi: i32,
    theme: (u32, bool),
    slots: Vec<Option<Key>>,
    index: HashMap<Key, usize>,
    cursor: usize,
}

impl Drop for Tiles {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.original);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

#[derive(Default)]
pub(super) struct Atlas(Option<Tiles>);

fn capacity(side: i32, expanded: bool) -> usize {
    let desired = if expanded { 336 } else { 156 };
    let bytes = 4 * (side.max(1) as usize).pow(2);
    (MAX_BYTES / bytes).min(desired) / COLUMNS * COLUMNS
}

impl Tiles {
    unsafe fn new(target: HDC, side: i32, dpi: i32, count: usize, theme: (u32, bool)) -> Option<Self> {
        if count == 0 {
            return None;
        }
        let dc = CreateCompatibleDC(target);
        if dc.is_null() {
            return None;
        }
        let bitmap = CreateCompatibleBitmap(target, side * COLUMNS as i32, side * (count / COLUMNS) as i32);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let original = SelectObject(dc, bitmap);
        if original.is_null() || original as isize == -1 {
            DeleteObject(bitmap);
            DeleteDC(dc);
            return None;
        }
        Some(Self {
            dc,
            bitmap,
            original,
            side,
            dpi,
            theme,
            slots: vec![None; count],
            index: HashMap::with_capacity(count),
            cursor: 0,
        })
    }

    fn tile(&self, n: usize) -> RECT {
        let left = self.side * (n % COLUMNS) as i32;
        let top = self.side * (n / COLUMNS) as i32;
        RECT { left, top, right: left + self.side, bottom: top + self.side }
    }

    unsafe fn lookup(&mut self, text: &'static str, ink: u32, bg: u32) -> Option<RECT> {
        let key = (text, rgb(bg));
        if let Some(&n) = self.index.get(&key) {
            return Some(self.tile(n));
        }
        let n = self.cursor;
        self.cursor = (n + 1) % self.slots.len();
        if let Some(old) = self.slots[n].take() {
            self.index.remove(&old);
        }
        let rect = self.tile(n);
        let ok = if let Some(asset) = crate::emoji_art::lookup(text) {
            crate::emoji_art::draw(self.dc, rect, asset, scale(26, self.dpi), Some(bg))
        } else {
            // A few valid catalog sequences are only available via DirectWrite.
            crate::rich_layout::draw_emoji_sized(self.dc, rect, text, self.dpi, ink, bg, 24)
        };
        if !ok {
            return None;
        }
        self.slots[n] = Some(key);
        self.index.insert(key, n);
        Some(rect)
    }
}

impl Atlas {
    pub(super) unsafe fn emoji(&mut self, p: &Pen, rect: [i32; 4], text: &'static str, bg: u32, expanded: bool) {
        let [x, y, w, h] = rect;
        let g = p.g;
        let cell = g.rect(x, y, w, h);
        let side = g.s(28).min(cell.bottom - cell.top).min(cell.right - cell.left);
        if side <= 0 {
            return;
        }
        let left = cell.left + (cell.right - cell.left - side) / 2;
        let top = cell.top + (cell.bottom - cell.top - side) / 2;
        let dst = RECT { left, top, right: left + side, bottom: top + side };
        // A visible row can have all its glyphs just outside the dirty clip.
        // Never ask the font renderer to handle clipped-out sprite artwork.
        if RectVisible(p.dc, &dst) == 0 {
            return;
        }
        let ink = view::theme().ink;
        let theme = (rgb(ink), crate::visual_system::high_contrast());
        let count = capacity(side, expanded);
        if self
            .0
            .as_ref()
            .is_none_or(|t| t.side != side || t.dpi != g.dpi || t.theme != theme || t.slots.len() != count)
        {
            self.0.take();
            self.0 = Tiles::new(p.dc, side, g.dpi, count, theme);
        }
        if let Some(t) = self.0.as_mut() {
            if let Some(src) = t.lookup(text, ink, bg) {
                if BitBlt(p.dc, left, top, side, side, t.dc, src.left, src.top, SRCCOPY) != 0 {
                    return;
                }
            }
        }
        if !crate::rich_layout::draw_emoji(p.dc, dst, text, g.dpi, ink, bg) {
            p.text(x, y, w, h, text, NAME, ink, DT_CENTER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tile_storage_is_bounded_even_at_high_dpi() {
        for dpi in [96, 120, 144, 168, 192, 240, 288, 384] {
            for expanded in [false, true] {
                let side = scale(28, dpi);
                let n = capacity(side, expanded);
                assert!(n > 0 && n % COLUMNS == 0);
                assert!(n * (side as usize).pow(2) * 4 <= MAX_BYTES);
            }
        }
    }

    #[test]
    fn native_tiles_reuse_glyphs_and_separate_hover_and_clipped_pixels() {
        unsafe {
            let screen = GetDC(null_mut());
            let mut t = Tiles::new(screen, 28, 96, 12, (rgb(view::theme().ink), false)).unwrap();
            ReleaseDC(null_mut(), screen);
            let ink = view::theme().ink;
            let bg = view::theme().base;
            let first = t.lookup("😀", ink, bg).unwrap();
            assert_eq!(t.cursor, 1);
            let second = t.lookup("😀", ink, bg).unwrap();
            assert_eq!(first.left, second.left);
            assert_eq!(t.cursor, 1);
            assert_eq!(GetPixel(t.dc, first.left, first.top), rgb(bg));
            let hover = t.lookup("😀", ink, view::theme().picked).unwrap();
            assert_eq!(GetPixel(t.dc, hover.left, hover.top), rgb(view::theme().picked));
            for text in catalog_index().groups[0].iter().take(24) {
                assert!(t.lookup(text, ink, bg).is_some());
            }
            assert!(t.index.len() <= 12);
            let mut atlas = Atlas::default();
            let fonts = Fonts::new(96);
            let p = Pen { dc: t.dc, g: Geo::from_pixels(320, 200, 96), fonts: &fonts, underlay: None };
            IntersectClipRect(t.dc, 0, 0, 28, 1);
            atlas.emoji(&p, [0, 0, 36, 36], "😀", bg, false);
            assert!(atlas.0.is_none());
        }
    }
}
