//! Live Markdown styles are a projection onto the original UTF-16 buffer.
//! No RTF import, text replacement, external object or network lookup here.
use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use windows::core::{IUnknown, Interface, BSTR};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Style {
    Heading(u8),
    Bold,
    Italic,
    Underline,
    Strike,
    Spoiler,
    Sup,
    Sub,
    Highlight,
    Small,
    Quote,
    PullQuote,
    Code,
    Formula,
    Link,
    Media,
    Marker,
    Hidden,
}

#[derive(Debug)]
struct Span {
    units: Range<usize>,
    style: Style,
}

struct Plan<'a> {
    source: &'a str,
    offsets: Vec<u32>,
    // Reveal the syntax on the line under the caret. Never hide a paragraph
    // break or let editing a link require a blind jump into its URL.
    active: Range<usize>,
    spans: Vec<Span>,
    pairs: Vec<(Style, Range<usize>)>,
}

const MAX_SPANS: usize = 1024;

impl<'a> Plan<'a> {
    fn new(source: &'a str, caret: usize) -> Self {
        let at = byte_at(source, caret).unwrap_or(source.len());
        let start = source[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = source[at..].find('\n').map_or(source.len(), |i| at + i);
        let mut offsets = vec![0; source.len() + 1];
        let mut n = 0;
        for (i, c) in source.char_indices() {
            offsets[i] = n;
            n += c.len_utf16() as u32;
        }
        offsets[source.len()] = n;
        Self {
            source,
            offsets,
            active: start..end,
            spans: Vec::new(),
            pairs: Vec::new(),
        }
    }

    fn range(&self, bytes: Range<usize>) -> Range<usize> {
        self.offsets[bytes.start] as usize..self.offsets[bytes.end] as usize
    }
    fn push(&mut self, bytes: Range<usize>, style: Style) {
        if !bytes.is_empty()
            && self.spans.len() <= MAX_SPANS
            && self.source.get(bytes.clone()).is_some()
        {
            self.spans.push(Span {
                units: self.range(bytes),
                style,
            })
        }
    }

    fn marker(&mut self, bytes: Range<usize>) {
        let Some(s) = self.source.get(bytes.clone()) else {
            return;
        };
        let show =
            s.contains('\n') || (bytes.end > self.active.start && bytes.start < self.active.end);
        self.push(bytes, if show { Style::Marker } else { Style::Hidden });
    }

    fn wrap(&mut self, r: Range<usize>, style: Style, open: usize, close: usize) {
        if r.len() <= open + close {
            return;
        }
        self.push(r.start + open..r.end - close, style);
        self.marker(r.start..r.start + open);
        self.marker(r.end - close..r.end);
    }

    fn pair(&mut self, r: Range<usize>, style: Style, end: bool) {
        if end {
            if self.pairs.last().is_some_and(|p| p.0 == style) {
                let (_, left) = self.pairs.pop().unwrap();
                self.wrap(left.start..r.end, style, left.len(), r.len());
            }
        } else if self.pairs.len() < 32 {
            self.pairs.push((style, r))
        }
    }

    fn inline_tag(&mut self, r: Range<usize>, tag: &str) {
        use Style::*;
        let lower = tag.to_ascii_lowercase();
        let name = lower.trim_start_matches('<').trim_end_matches('>');
        let style = match name.trim_start_matches('/') {
            "u" | "ins" => Underline,
            "b" | "strong" => Bold,
            "i" | "em" => Italic,
            "s" | "del" | "strike" => Strike,
            "sup" => Sup,
            "sub" => Sub,
            "code" => Code,
            "mark" => Highlight,
            "tg-spoiler" => Spoiler,
            "tg-button" => Link,
            s if s.starts_with("tg-button ") => Link,
            _ => return,
        };
        self.pair(r, style, name.starts_with('/'))
    }

    fn custom_text(&mut self, r: Range<usize>, text: &str) {
        if self.source.get(r.clone()) != Some(text) {
            return;
        }
        let mut i = if self.source[..r.start].ends_with('\\') {
            1
        } else {
            0
        };
        while i + 1 < text.len() && self.spans.len() <= MAX_SPANS {
            let style = match &text.as_bytes()[i..i + 2] {
                b"||" => Style::Spoiler,
                b"==" => Style::Highlight,
                _ => {
                    i += 1;
                    continue;
                }
            };
            let closing = self.pairs.last().is_some_and(|p| p.0 == style);
            self.pair(r.start + i..r.start + i + 2, style, closing);
            i += 2;
        }
    }

    fn parse(&mut self) {
        use Style::*;
        let flags = Options::ENABLE_TABLES
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_MATH;
        let mut fenced = false;
        for (event, r) in Parser::new_ext(self.source, flags).into_offset_iter() {
            if self.spans.len() > MAX_SPANS {
                // Very dense input is still fully editable as source.
                self.spans.clear();
                return;
            }
            let Some(s) = self.source.get(r.clone()) else {
                continue;
            };
            let end = r.start + s.trim_end_matches('\n').len();
            match event {
                Event::Start(Tag::Heading { level, .. }) => {
                    let (_, n) = tools::prefix(s);
                    self.push(r.start + n..end, Heading(level as u8));
                    self.marker(r.start..r.start + n);
                }
                Event::Start(Tag::Strong) => self.wrap(r, Bold, 2, 2),
                Event::Start(Tag::Emphasis) => self.wrap(r, Italic, 1, 1),
                Event::Start(Tag::Strikethrough) => {
                    let n = if s.starts_with("~~") { 2 } else { 1 };
                    self.wrap(r, Strike, n, n);
                }
                Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                    let media = s.starts_with("![");
                    let style = if media { Media } else { Link };
                    let n = if media { 2 } else { 1 };
                    if (media || s.starts_with('[')) && s.ends_with(')') {
                        if let Some(i) = s.find("](").filter(|&i| i > n) {
                            self.wrap(r, style, n, s.len() - i);
                            continue;
                        }
                    }
                    self.push(r, style);
                }
                Event::Start(Tag::BlockQuote(_)) => {
                    if s.starts_with(">! ") {
                        self.push(r.start + 3..end, PullQuote);
                        self.marker(r.start..r.start + 3);
                    } else {
                        self.push(r.start..end, Quote);
                        if s.starts_with("> ") {
                            self.marker(r.start..r.start + 2)
                        }
                    }
                }
                Event::Start(Tag::Paragraph) if s.starts_with("-# ") => {
                    self.push(r.start + 3..end, Small);
                    self.marker(r.start..r.start + 3);
                }
                Event::Start(Tag::Item) => {
                    let (_, n) = tools::prefix(s);
                    self.push(r.start..r.start + n, Marker);
                }
                Event::Start(Tag::Table(_)) => self.push(r.start..end, Code),
                Event::Start(Tag::TableHead) => self.push(r.start..end, Bold),
                Event::Start(Tag::CodeBlock(_)) => {
                    fenced = true;
                    self.push(r.start..end, Code)
                }
                Event::End(TagEnd::CodeBlock) => fenced = false,
                Event::Code(_) => {
                    let n = s.bytes().take_while(|&b| b == b'`').count();
                    self.wrap(r, Code, n, n)
                }
                Event::InlineMath(_) => self.wrap(r, Formula, 1, 1),
                Event::DisplayMath(_) => self.wrap(r, Formula, 2, 2),
                Event::InlineHtml(tag) => self.inline_tag(r, &tag),
                Event::Text(text) if !fenced => self.custom_text(r, &text),
                Event::End(
                    TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::TableCell,
                ) => self.pairs.clear(),
                Event::Rule => self.push(r.start..end, Marker),
                _ => {}
            }
        }
        if self.spans.len() > MAX_SPANS {
            self.spans.clear()
        }
    }
}

pub(super) unsafe fn document(field: HWND) -> Option<rich::ITextDocument> {
    let mut object = null_mut::<std::ffi::c_void>();
    if SendMessageW(
        field,
        rich::EM_GETOLEINTERFACE,
        0,
        (&mut object as *mut _) as isize,
    ) == 0
        || object.is_null()
    {
        return None;
    }
    // EM_GETOLEINTERFACE returns an AddRef'd IRichEditOle. The temporary
    // releases that reference after QueryInterface, including on failure.
    IUnknown::from_raw(object).cast().ok()
}

// Formatting a *range* via TOM never moves the live selection. Suspend undo
// before touching a single font and balance the pair on every error path.
// EM_EMPTYUNDOBUFFER (or disabling undo) here would destroy native history.
struct Update<'a> {
    field: HWND,
    doc: &'a rich::ITextDocument,
    modified: usize,
    frozen: bool,
    scroll: POINT,
}

impl Drop for Update<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.doc.Undo(rich::tomResume.0);
            if self.frozen {
                let _ = self.doc.Unfreeze();
            }
            SendMessageW(self.field, EM_SETMODIFY, self.modified, 0);
            SendMessageW(
                self.field,
                rich::EM_SETSCROLLPOS,
                0,
                (&self.scroll as *const _) as isize,
            );
        }
    }
}

fn points(px: i32) -> f32 {
    ((px * i32::from(visual::text_scale()) + 50) / 100) as f32 * 0.75
}

unsafe fn paint(
    doc: &rich::ITextDocument,
    plan: &Plan<'_>,
    raw: bool,
) -> windows::core::Result<()> {
    use Style::*;
    let yes = rich::tomTrue.0;
    let no = rich::tomFalse.0;
    let rgb = |c| gdi::rgb(c) as i32;
    let mono = BSTR::from("Consolas");
    let formula = BSTR::from("Cambria Math");
    let face = windows::core::PCWSTR(gdi::text_face());
    let regular = BSTR::from_wide(face.as_wide())?;
    let range = doc.Range(0, plan.offsets[plan.source.len()] as i32)?;
    // Set a complete baseline in a detached copy. A single assignment
    // also resets marks left behind by a deleted closing delimiter.
    let baseline = range.GetFont()?.GetDuplicate()?;
    baseline.SetHidden(no)?;
    baseline.SetBold(no)?;
    baseline.SetItalic(no)?;
    baseline.SetStrikeThrough(no)?;
    baseline.SetSubscript(no)?;
    baseline.SetSuperscript(no)?;
    baseline.SetUnderline(no)?;
    baseline.SetName(if raw { &mono } else { &regular })?;
    baseline.SetSize(points(if raw { 15 } else { 16 }))?;
    baseline.SetForeColor(rgb(tone::INK))?;
    baseline.SetBackColor(rich::tomAutoColor.0)?;
    range.SetFont(&baseline)?;
    for span in &plan.spans {
        let f = doc
            .Range(span.units.start as i32, span.units.end as i32)?
            .GetFont()?;
        match span.style {
            Heading(level) => {
                f.SetBold(yes)?;
                f.SetSize(points(match level {
                    1 => 25,
                    2 => 21,
                    3 => 19,
                    4 => 18,
                    5 => 17,
                    _ => 16,
                }))?;
            }
            Bold => f.SetBold(yes)?,
            Italic => f.SetItalic(yes)?,
            Underline => f.SetUnderline(rich::tomSingle.0)?,
            Strike => f.SetStrikeThrough(yes)?,
            Sup => f.SetSuperscript(yes)?,
            Sub => f.SetSubscript(yes)?,
            Highlight => f.SetBackColor(rgb(tone::PICKED))?,
            Spoiler => {
                f.SetBackColor(rgb(tone::HOVER))?;
                f.SetForeColor(rgb(tone::SOFT))?;
            }
            Small => {
                f.SetSize(points(13))?;
                f.SetForeColor(rgb(tone::SOFT))?;
            }
            Quote | PullQuote => {
                f.SetItalic(yes)?;
                if span.style == PullQuote {
                    f.SetSize(points(19))?
                }
                f.SetForeColor(rgb(if span.style == PullQuote {
                    tone::ACCENT
                } else {
                    tone::SECONDARY
                }))?;
            }
            Code => {
                f.SetName(&mono)?;
                f.SetSize(points(15))?;
                f.SetBackColor(rgb(tone::FIELD))?;
            }
            Formula => {
                f.SetName(&formula)?;
                f.SetItalic(yes)?;
            }
            Link => {
                f.SetForeColor(rgb(tone::ACCENT))?;
                f.SetUnderline(rich::tomSingle.0)?;
            }
            Media => {
                f.SetBold(yes)?;
                f.SetForeColor(rgb(tone::ACCENT))?;
                f.SetBackColor(rgb(tone::PICKED))?;
            }
            Marker => f.SetForeColor(rgb(tone::SOFT))?,
            Hidden => f.SetHidden(yes)?,
        }
    }
    Ok(())
}

pub(super) unsafe fn apply(field: HWND, source: &str, caret: usize, raw: bool) -> Range<usize> {
    let mut plan = Plan::new(source, caret);
    let active = plan.range(plan.active.clone());
    if source.is_empty() {
        return active;
    }
    let Some(doc) = document(field) else {
        return active;
    };
    if !raw {
        plan.parse()
    }
    let mut scroll = POINT { x: 0, y: 0 };
    SendMessageW(
        field,
        rich::EM_GETSCROLLPOS,
        0,
        (&mut scroll as *mut _) as isize,
    );
    let modified = SendMessageW(field, EM_GETMODIFY, 0, 0) as usize;
    if doc.Undo(rich::tomSuspend.0).is_ok() {
        let _update = Update {
            field,
            doc: &doc,
            modified,
            frozen: doc.Freeze().is_ok(),
            scroll,
        };
        if paint(&doc, &plan, raw).is_err() {
            // Unsupported font effects must never leave invisible text.
            if let Ok(font) = doc
                .Range(0, plan.offsets[source.len()] as i32)
                .and_then(|r| r.GetFont())
            {
                let _ = font.SetHidden(rich::tomFalse.0);
            }
        }
    }
    active
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fragments<'a>(plan: &Plan<'a>, style: Style) -> Vec<&'a str> {
        let s = plan.source;
        plan.spans
            .iter()
            .filter(|span| span.style == style)
            .map(|span| {
                &s[byte_at(s, span.units.start).unwrap()..byte_at(s, span.units.end).unwrap()]
            })
            .collect()
    }

    #[test]
    fn visual_ranges_keep_unicode_and_only_hide_matched_syntax_away_from_caret() {
        let s="🌊 **текст**\n\n## Заголовок\n\n<u>низ</u> и ==цвет==\n\n![Фото](hadal-media:0123456789abcdef0123456789abcdef \"Подпись\")\n\n~~незакрыто";
        let mut p = Plan::new(s, 4);
        p.parse();
        assert_eq!(fragments(&p, Style::Bold), ["текст"]);
        assert_eq!(fragments(&p, Style::Heading(2)), ["Заголовок"]);
        assert_eq!(fragments(&p, Style::Underline), ["низ"]);
        assert_eq!(fragments(&p, Style::Highlight), ["цвет"]);
        assert_eq!(fragments(&p, Style::Media), ["Фото"]);
        assert_eq!(fragments(&p, Style::Marker), ["**", "**"]);
        let hidden = fragments(&p, Style::Hidden);
        assert!(hidden.contains(&"## ") && hidden.contains(&"<u>") && hidden.contains(&"</u>"));
        assert!(hidden
            .iter()
            .all(|s| !s.contains('\n') && !s.contains("незакрыто")));
    }

    #[test]
    fn code_and_overly_dense_documents_keep_literal_content() {
        let source = "Текст\n\n~~~\n==цвет== **код** ||тайна||\n~~~";
        let mut plan = Plan::new(source, 0);
        plan.parse();
        assert_eq!(plan.spans.len(), 1);
        assert_eq!(plan.spans[0].style, Style::Code);
        let dense = "**ж** ".repeat(MAX_SPANS);
        let mut plan = Plan::new(&dense, 0);
        plan.parse();
        assert!(plan.spans.is_empty());
    }
}
