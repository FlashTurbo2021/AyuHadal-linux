//! DPI-independent geometry. Only rows crossing the viewport are enumerated.
pub const HEADER: i32 = 110;
pub const BAR: i32 = 44;
pub const TITLE: i32 = 26;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub columns: usize,
    pub width: i32,
    pub cell_h: i32,
}
#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub top: i32,
    pub count: usize,
    pub grid: Grid,
}
impl Band {
    pub fn height(self) -> i32 {
        TITLE + self.count.div_ceil(self.grid.columns) as i32 * self.grid.cell_h + 6
    }
    pub fn cell(self, index: usize) -> [i32; 4] {
        // Distribute the remainder between columns. Hit testing below uses
        // the exact inverse of these half-open bounds, including the last pixel.
        let cols = self.grid.columns as i32;
        let col = index as i32 % cols;
        let left = col * self.grid.width / cols;
        let right = (col + 1) * self.grid.width / cols;
        [left, self.top + TITLE + index as i32 / cols * self.grid.cell_h, right - left, self.grid.cell_h]
    }
    pub fn visible(self, scroll: i32, view: i32) -> std::ops::Range<usize> {
        let row = (scroll - self.top - TITLE).max(0) / self.grid.cell_h;
        if view <= 0 {
            return 0..0;
        }
        let end = (scroll + view - self.top - TITLE).max(0) as usize;
        let end = end.div_ceil(self.grid.cell_h as usize);
        (row as usize * self.grid.columns).min(self.count)..(end * self.grid.columns).min(self.count)
    }
    pub fn hit(self, x: i32, y: i32) -> Option<usize> {
        let y = y - self.top - TITLE;
        if x < 0 || x >= self.grid.width || y < 0 {
            return None;
        }
        let col = ((x + 1) * self.grid.columns as i32 - 1) / self.grid.width;
        let n = (y / self.grid.cell_h) as usize * self.grid.columns + col as usize;
        (n < self.count).then_some(n)
    }
}
#[cfg(test)]
pub fn bands(counts: &[(usize, Grid)]) -> (Vec<Band>, i32) {
    let mut at = 0;
    let mut out = Vec::with_capacity(counts.len());
    for &(count, grid) in counts {
        let band = Band { top: at, count, grid };
        at += band.height();
        out.push(band);
    }
    (out, at)
}
pub fn scroll_limit(content: i32, view: i32) -> i32 {
    (content - view).max(0)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn viewport_edges_never_enqueue_a_hidden_row() {
        let b = Band { top: 64, count: 1024, grid: Grid { columns: 9, width: 326, cell_h: 36 } };
        let y = b.top + TITLE;
        assert!(b.visible(y - 60, 60).is_empty());
        assert_eq!(b.visible(y, 36), 0..9);
        assert_eq!(b.visible(y + 1, 36), 0..18);
        assert_eq!(b.visible(y + 36, 36), 9..18);
        assert!(b.visible(y + 36, 0).is_empty());
        for width in 288..540 {
            let b = Band { grid: Grid { columns: (width / 36) as usize, width, cell_h: 36 }, ..b };
            for x in 0..width {
                let i = b.hit(x, y).unwrap();
                let [l, _, w, _] = b.cell(i);
                assert!(x >= l && x < l + w);
            }
            assert!(b.hit(width, y).is_none());
            assert!(b.hit(0, y - 1).is_none());
        }
    }
    #[test]
    fn dense_grid_visible_and_hit_same_coordinates() {
        let g = Grid { columns: 9, width: 324, cell_h: 36 };
        let (b, total) = bands(&[(10, g), (3781, g)]);
        assert_eq!(b[0].height(), 104);
        assert!(total > 15000);
        let b = b[1];
        let cell = b.cell(901);
        assert_eq!(b.hit(cell[0] + 2, cell[1] + 4), Some(901));
        assert!(b.visible(cell[1], 300).contains(&901));
        assert!(b.visible(cell[1], 300).len() <= 99);
        assert_eq!(b.hit(325, cell[1]), None);
        assert_eq!(scroll_limit(total, 400), total - 400);
    }
}
