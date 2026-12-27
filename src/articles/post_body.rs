//! Inline rendering of native Telegram articles. The full reader and the
//! conversation share the TDLib parser, text shaper and merged-cell geometry.
//! Rows own their DirectWrite layouts. Scrolling never reparses the article.
use super::{data, Block, Grid, Kind, Page, Preview, Reader};
use crate::{
    dialogs::Message,
    gdi::{Geo, Pen, BODY, SUB},
    reader_media_data::Kind as MediaKind,
    rich_layout::Layout as Run,
    visual_system,
};
use windows_sys::Win32::Graphics::Gdi::SelectObject;

#[path = "post_body/actions.rs"]
mod actions;
#[path = "post_body/paint.rs"]
mod paint;
pub(crate) use actions::Hit;

const MAX_ROWS: usize = 32;
const MAX_CELLS: usize = 32;
const MAX_TEXT: usize = 8192;
const GAP: i32 = 6;
type BoxDip = [i32; 4];

pub(crate) struct Layout {
    rows: Vec<Part>,
    height: i32,
}

struct Part {
    rect: BoxDip,
    body: Body,
}

struct Text {
    run: Run,
    kind: Kind,
    inset: i32,
    pad: i32,
    marker: String,
    gutter: i32,
    icons: Vec<(i64, crate::media::File)>,
    buttons: bool,
    whole_button: bool,
    rtl: bool,
    continued: bool,
}

enum Body {
    Text(Text),
    Media(Box<data::Visual>),
    Table { table: data::Table, grid: Grid },
    Divider,
    Date(String),
    Expand(String),
    Link(String, String),
}

fn logical(g: Geo, n: i32) -> i32 {
    (n.saturating_mul(96) + g.dpi - 1) / g.dpi.max(1)
}

unsafe fn shape(p: &Pen, rich: &data::Rich, kind: Kind, width: i32, size: f32) -> Run {
    let old = SelectObject(p.dc, p.fonts.0[Reader::font(kind)]);
    let run = Run::new_article(
        p.dc,
        &rich.text,
        &rich.format(kind),
        p.g.s(width.max(12)),
        p.g.dpi,
        &Default::default(),
        false,
        size,
    );
    SelectObject(p.dc, old);
    run
}

impl Text {
    unsafe fn new(
        p: &Pen,
        mut content: data::Rich,
        kind: Kind,
        width: i32,
        budget: i32,
    ) -> Option<(Self, i32)> {
        let size = match kind {
            Kind::Title | Kind::Section(1) => 21.,
            Kind::Heading | Kind::Section(2) => 18.,
            Kind::Section(3) => 16.,
            Kind::Detail => 12.,
            Kind::Code | Kind::Actions | Kind::Formula => 13.,
            _ => 14.,
        };
        let (inset, pad) = match kind {
            Kind::Quote => (10, 6),
            Kind::Code | Kind::Actions | Kind::Formula => (9, 7),
            _ if content.buttons => (9, 5),
            _ => (0, 0),
        };
        let gutter = if content.marker.is_empty() {
            0
        } else {
            (p.label_width(&content.marker, BODY, 20) + 6).clamp(16, (width / 3).max(16))
        };
        let w = width - 2 * inset - gutter;
        if w < 24 || budget < 24 + 2 * pad {
            return None;
        }
        // Never slice the source mid-entity, particularly at a spoiler.
        let run = shape(p, &content, kind, w, size);
        let full = logical(p.g, run.height).max(18);
        let mut h = full + 2 * pad;
        let continued = h > budget;
        if continued {
            if budget < 64 {
                return None;
            }
            // Avoid cutting through the bottom of a glyph in a large paragraph.
            let shown = run.complete_lines(p.g.s(budget - 2 * pad));
            if shown <= 0 {
                return None;
            }
            h = logical(p.g, shown).min(budget - 2 * pad) + 2 * pad;
        }
        let text = Self {
            run,
            kind,
            inset,
            pad,
            gutter,
            marker: std::mem::take(&mut content.marker),
            icons: std::mem::take(&mut content.icons),
            buttons: content.buttons,
            whole_button: content.whole_button(),
            rtl: content.rtl,
            continued,
        };
        Some((text, h))
    }
}

fn visual_height(v: &data::Visual, width: i32, budget: i32) -> Option<i32> {
    let item = &v.item;
    if v.spoiler
        || !matches!(
            item.kind,
            MediaKind::Photo | MediaKind::Video | MediaKind::Animation
        )
    {
        return (budget >= 52).then_some(52);
    }
    let h = if item.width > 0 && item.height > 0 {
        ((i64::from(item.height) * i64::from(width) + i64::from(item.width) / 2)
            / i64::from(item.width))
        .min(4096) as i32
    } else {
        width * 9 / 16
    };
    // If a picture cannot fit the remaining space, shrink both dimensions.
    // The paint code always scales to fit; no center crop is performed.
    if budget < h.min(104) {
        return None;
    }
    Some(h.clamp(36, width * 3 / 2).min(budget))
}

unsafe fn table_body(p: &Pen, table: data::Table, width: i32, budget: i32) -> Option<(Body, i32)> {
    if table.cells.is_empty() || table.cols == 0 || table.rows == 0 {
        return None;
    }
    let expand = || {
        (
            Body::Expand(format!("Таблица · {} × {}", table.rows, table.cols)),
            34,
        )
    };
    if table.cols > 6
        || table.cells.len() > MAX_CELLS
        || table.rows > 12
        || table.cells.iter().any(|c| c.rich.text.len() > 1024)
    {
        return Some(expand());
    }
    let pad = 6;
    let mut natural = vec![0; table.cols];
    for cell in &table.cells {
        if cell.span_x == 1 {
            let w = p.label_width(&cell.rich.text, SUB, 20) + 2 * pad + 4;
            natural[cell.col] = natural[cell.col].max(w);
        }
    }
    let columns = Grid::columns(&natural, width, true, visual_system::text_scale());
    if columns.last().is_none_or(|&n| n > width) {
        return Some(expand());
    }
    let grid = Grid::measured(p.g, &table, columns, pad, 5, |_, cell, kind, w, _| {
        shape(p, &cell.rich, kind, w, 13.)
    });
    let height = grid.height;
    if height > budget {
        return Some(expand());
    }
    Some((Body::Table { table, grid }, height))
}

impl Layout {
    pub(crate) unsafe fn new(p: &Pen, msg: &Message, width: i32, max_h: i32) -> Option<Self> {
        if width < 100 || max_h < 94 || msg.local_deleted || msg.restricted || msg.protected {
            return None;
        }
        let bytes = msg.article.as_ref()?.rich.as_ref()?;
        let source: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        if source["@type"] != "richMessage" || !source["is_full"].is_boolean() {
            return None;
        }
        let blocks = Page::inline(&source);
        let max_h = max_h.min(2400) - Preview::READ_HEIGHT - GAP;
        let mut rows = Vec::new();
        let mut top = 0;
        let mut text = 0;
        let mut cells = 0;
        let mut skip = 0;
        for (i, block) in blocks.into_iter().enumerate() {
            if i < skip {
                continue;
            }
            if rows.len() >= MAX_ROWS || max_h - top < 24 {
                break;
            }
            let inset = (block.depth().clamp(0, 4) * 10).min(width / 5);
            let budget = max_h - top;
            let w = width - inset;
            let (body, height) = match block {
                Block::Anchor { .. } => continue,
                Block::Text {
                    kind: Kind::Divider,
                    ..
                } => (Body::Divider, 7),
                Block::Text { content, kind, .. } => {
                    text += content.text.len();
                    if text > MAX_TEXT && !rows.is_empty() {
                        break;
                    }
                    let Some((t, h)) = Text::new(p, content, kind, w, budget) else {
                        break;
                    };
                    (Body::Text(t), h)
                }
                Block::Media { visual, .. } => {
                    let Some(h) = visual_height(&visual, w, budget) else {
                        break;
                    };
                    (Body::Media(Box::new(visual)), h)
                }
                Block::Table { table, .. } => {
                    cells += table.cells.len();
                    if cells > MAX_CELLS {
                        (Body::Expand("Открыть таблицу".into()), 34)
                    } else {
                        let Some(pair) = table_body(p, table, w, budget) else {
                            continue;
                        };
                        pair
                    }
                }
                Block::Details {
                    end, open, content, ..
                } => {
                    if !open {
                        skip = end
                    }
                    // Preserve concealment in summaries, even with nested spoilers.
                    if open && !content.text.is_empty() {
                        let Some((t, h)) = Text::new(p, content, Kind::Heading, w, budget) else {
                            break;
                        };
                        (Body::Text(t), h)
                    } else {
                        (Body::Expand("Развернуть в статье".into()), 34)
                    }
                }
                Block::Link { label, url, .. } => (Body::Link(label, url), 34),
                Block::Album { items, .. } => (
                    Body::Expand(format!("Открыть альбом · {}", items.len())),
                    34,
                ),
                Block::Date { timestamp, .. } => (Body::Date(super::article_date(timestamp)), 21),
                Block::Map { .. } | Block::DirectEmbed { .. } => {
                    (Body::Expand("Открыть в статье".into()), 34)
                }
            };
            if height > budget {
                break;
            }
            let end = matches!(&body,Body::Text(t) if t.continued);
            rows.push(Part {
                rect: [inset, top, w, height],
                body,
            });
            top += height + GAP;
            if end {
                break;
            }
        }
        (!rows.is_empty()).then_some(Self {
            rows,
            height: top + Preview::READ_HEIGHT,
        })
    }

    pub(crate) fn height(&self) -> i32 {
        self.height
    }

    pub(crate) fn read_rect(&self, [x, y, w, h]: BoxDip) -> BoxDip {
        [
            x,
            y + h - Preview::READ_HEIGHT,
            w.min(Preview::read_width()),
            Preview::READ_HEIGHT,
        ]
    }
}
