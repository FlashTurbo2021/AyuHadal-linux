//! TDLib Rich Messages. Markdown is parsed only on preview, save and submit.
//! A personal account accepts typed page blocks. Bot accounts may hand the
//! original Markdown to Telegram. No input from Markdown opens a local file.
use crate::text_data::{Limits, EDITOR_LIMIT};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag};
use serde_json::{json, Value};

#[path = "rich_message/inline.rs"]
mod inline;
#[path = "rich_message/source.rs"]
mod source;
pub(crate) use source::to_markdown;
pub(crate) const SOURCE_LIMIT: usize = EDITOR_LIMIT;
pub(crate) const MARK: &str = "_hadal_markdown";
pub(crate) const KEEP: &str = "_hadal_article_blocks";
type Result<T> = std::result::Result<T, String>;

pub(crate) fn active(format: &Value) -> bool {
    format[MARK] == true
}
pub(crate) fn format(text: &str, previous: &Value) -> Value {
    let mut format = if previous.is_object() {
        previous.clone()
    } else {
        json!({})
    };
    format["text"] = json!(text);
    format["entities"] = json!([]);
    format[MARK] = json!(true);
    format
}

#[derive(Clone)]
struct Node<'a> {
    event: Event<'a>,
    children: Vec<Node<'a>>,
    escaped: bool,
    // Set only for a Markdown-bearing <details> block. Its first child is
    // the summary paragraph and the remaining children form its body.
    details_open: Option<bool>,
}

impl Node<'_> {
    fn is_inline(&self) -> bool {
        matches!(
            self.event,
            Event::Start(
                Tag::Emphasis
                    | Tag::Strong
                    | Tag::Strikethrough
                    | Tag::Link { .. }
                    | Tag::Image { .. }
            ) | Event::Text(_)
                | Event::Code(_)
                | Event::InlineHtml(_)
                | Event::FootnoteReference(_)
                | Event::SoftBreak
                | Event::HardBreak
                | Event::InlineMath(_)
                | Event::DisplayMath(_)
        )
    }
}

fn tree(text: &str, limits: Limits) -> Result<Vec<Node<'_>>> {
    if text.trim().is_empty() {
        return Err("Добавь текст статьи.".into());
    }
    if text.encode_utf16().count() > SOURCE_LIMIT {
        return Err(format!(
            "Исходный текст превышает {SOURCE_LIMIT} единиц UTF-16."
        ));
    }
    let mut budget = 32_768;
    let (nodes, _) = region(text, limits, 0, &mut budget)?;
    Ok(nodes)
}

// CommonMark treats the contents of <details> as opaque HTML. Telegram
// instead parses a Markdown summary and body. Split only at HTML *blocks*
// reported by the parser, so tags inside code fences stay literal.
fn region<'a>(
    mut text: &'a str,
    limits: Limits,
    depth: usize,
    budget: &mut usize,
) -> Result<(Vec<Node<'a>>, &'a str)> {
    if depth >= limits.depth {
        return Err("Слишком много вложенных раскрывающихся разделов.".into());
    }
    let flags = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH;
    let mut root = Vec::new();
    let mut stack: Vec<Node<'_>> = Vec::new();
    'region: while !text.is_empty() {
        for (event, range) in Parser::new_ext(text, flags).into_offset_iter() {
            if *budget == 0 {
                return Err("В статье слишком много фрагментов форматирования.".into());
            }
            *budget -= 1;
            if stack.is_empty() && matches!(event, Event::Start(Tag::HtmlBlock)) {
                let tail = text[range.start..].trim_start();
                if let Some(after) = tail.strip_prefix("</details>") {
                    if depth == 0 {
                        return Err("Лишняя метка </details>.".into());
                    }
                    return Ok((root, after));
                }
                let opening = tail
                    .strip_prefix("<details open>")
                    .map(|s| (s, true))
                    .or_else(|| tail.strip_prefix("<details>").map(|s| (s, false)));
                if let Some((rest, open)) = opening {
                    let (title, body) = rest
                        .trim_start()
                        .strip_prefix("<summary>")
                        .and_then(|s| s.split_once("</summary>"))
                        .filter(|(s, _)| !s.trim().is_empty() && !s.contains(['\n', '\r']))
                        .ok_or("Укажи название раздела в <summary>…</summary> на одной строке.")?;
                    let (mut children, _) = region(title, limits, 0, budget)?;
                    if children.len() != 1
                        || !matches!(children[0].event, Event::Start(Tag::Paragraph))
                    {
                        return Err(
                            "Заголовок раздела должен состоять из одной строки текста.".into()
                        );
                    }
                    let (blocks, after) = region(body, limits, depth + 1, budget)?;
                    children.extend(blocks);
                    root.push(Node {
                        event,
                        children,
                        escaped: false,
                        details_open: Some(open),
                    });
                    text = after;
                    continue 'region;
                }
            }
            let node = match event {
                Event::End(_) => stack
                    .pop()
                    .ok_or("Не удалось разобрать структуру статьи.")?,
                _ => {
                    let start = matches!(event, Event::Start(_));
                    let escaped = range.start > 0 && text.as_bytes()[range.start - 1] == b'\\';
                    let item = Node {
                        event,
                        children: vec![],
                        escaped,
                        details_open: None,
                    };
                    if start {
                        if stack.len() + depth >= limits.depth + 2 {
                            return Err(format!(
                                "В статье больше {} уровней вложенности.",
                                limits.depth
                            ));
                        }
                        stack.push(item);
                        continue;
                    }
                    item
                }
            };
            if let Some(parent) = stack.last_mut() {
                parent.children.push(node)
            } else {
                root.push(node)
            }
        }
        break;
    }
    if depth != 0 {
        return Err("В конце раскрывающегося раздела нужна метка </details>.".into());
    }
    if !stack.is_empty() {
        return Err("Не удалось завершить разбор статьи.".into());
    }
    Ok((root, ""))
}

// Pulldown can split punctuation and words into adjacent text runs.
// Consume only a literal prefix at the start of a paragraph. Code spans
// and escaped punctuation stay ordinary content.
fn marked<'a>(nodes: &[Node<'a>], mut prefix: &str) -> Option<Vec<Node<'a>>> {
    for (i, node) in nodes.iter().enumerate() {
        let Event::Text(s) = &node.event else {
            return None;
        };
        if node.escaped {
            return None;
        }
        if let Some(tail) = s.strip_prefix(prefix) {
            let mut out = nodes[i + 1..].to_vec();
            if !tail.is_empty() {
                let mut first = node.clone();
                first.event = Event::Text(tail.to_string().into());
                out.insert(0, first);
            }
            return (!out.is_empty()).then_some(out);
        }
        prefix = prefix.strip_prefix(s.as_ref())?;
    }
    None
}

fn plain(text: &str) -> Value {
    json!({"@type":"richTextPlain","text":text})
}
fn sequence(mut v: Vec<Value>) -> Value {
    match v.len() {
        0 => plain(""),
        1 => v.pop().unwrap(),
        _ => json!({"@type":"richTexts","texts":v}),
    }
}
fn paragraph(text: Value) -> Value {
    json!({"@type":"pageBlockParagraph","text":text})
}

struct Article<'a> {
    limits: Limits,
    chars: usize,
    blocks: usize,
    media: usize,
    nested: usize,
    kept: &'a [Value],
    format: &'a Value,
    local: std::collections::BTreeSet<String>,
    reused: Vec<bool>,
    bot: bool,
    footnotes: Vec<String>,
}

impl Article<'_> {
    fn count(&mut self, n: usize) -> Result<()> {
        self.blocks += n;
        if self.blocks > self.limits.blocks {
            return Err(format!(
                "Telegram разрешает до {} блоков, включая строки таблиц и элементы списков.",
                self.limits.blocks
            ));
        }
        Ok(())
    }
    fn text(&mut self, text: &str) -> Result<()> {
        self.chars += text.chars().count();
        if self.chars > self.limits.article {
            return Err(format!(
                "Сократи статью до {} знаков без разметки.",
                self.limits.article
            ));
        }
        Ok(())
    }
    fn blocks(&mut self, mut nodes: &[Node<'_>]) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        self.nested += 1;
        if self.nested > self.limits.depth {
            return Err("Слишком глубокая вложенность блоков.".into());
        }
        while let Some(node) = nodes.first() {
            if matches!(node.event, Event::TaskListMarker(_)) {
                nodes = &nodes[1..];
                continue;
            }
            // CommonMark omits paragraph wrappers in compact list items.
            let inline_count = nodes.iter().take_while(|n| n.is_inline()).count();
            if inline_count > 0 {
                out.extend(self.paragraphs(&nodes[..inline_count])?);
                nodes = &nodes[inline_count..];
                continue;
            }
            nodes = &nodes[1..];
            let sub = &node.children;
            if matches!(node.event, Event::Start(Tag::Paragraph)) {
                if let Some(rest) = marked(sub, "-# ") {
                    self.count(1)?;
                    out.push(json!({"@type":"pageBlockFooter","footer":self.inline(&rest)?}));
                } else {
                    out.extend(self.paragraphs(sub)?);
                }
                continue;
            }
            self.count(1)?;
            let block = match &node.event {
                Event::Start(Tag::Heading { level, .. }) => {
                    json!({"@type":"pageBlockSectionHeading","size":*level as u8,"text":self.inline(sub)?})
                }
                Event::Start(Tag::CodeBlock(kind)) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(x) => x.split_whitespace().next().unwrap_or(""),
                        _ => "",
                    };
                    let mut code = String::new();
                    for c in sub {
                        if let Event::Text(t) = &c.event {
                            code.push_str(t);
                        }
                    }
                    if code.ends_with('\n') {
                        code.pop();
                    }
                    self.text(&code)?;
                    if lang == "math" {
                        json!({"@type":"pageBlockMathematicalExpression","expression":code})
                    } else {
                        json!({"@type":"pageBlockPreformatted","text":plain(&code),"language":lang})
                    }
                }
                Event::Rule => json!({"@type":"pageBlockDivider"}),
                Event::Start(Tag::BlockQuote(_)) => {
                    let pull = match sub.as_slice() {
                        [line] if matches!(line.event, Event::Start(Tag::Paragraph)) => {
                            marked(&line.children, "! ")
                        }
                        _ => None,
                    };
                    if let Some(rest) = pull {
                        json!({"@type":"pageBlockPullQuote","text":self.inline(&rest)?,"credit":null})
                    } else {
                        let blocks = self.blocks(sub)?;
                        if blocks.is_empty() {
                            return Err("В цитате нет текста.".into());
                        }
                        json!({"@type":"pageBlockBlockQuote","blocks":blocks,"credit":null})
                    }
                }
                Event::Start(Tag::List(start)) => {
                    self.count(sub.len())?;
                    let mut items = Vec::new();
                    for (n, item) in sub.iter().enumerate() {
                        let first = item.children.first().and_then(|n| {
                            if matches!(n.event, Event::Start(Tag::Paragraph)) {
                                n.children.first()
                            } else {
                                Some(n)
                            }
                        });
                        let check = first.and_then(|n| {
                            if let Event::TaskListMarker(v) = n.event {
                                Some(v)
                            } else {
                                None
                            }
                        });
                        let blocks = self.blocks(&item.children)?;
                        if blocks.is_empty() {
                            return Err("В списке есть пустой пункт.".into());
                        }
                        let value = start.map(|v| v.saturating_add(n as u64)).unwrap_or(0);
                        if value > i32::MAX as u64 {
                            return Err("Слишком большое число в нумерованном списке.".into());
                        }
                        let label = if start.is_some() {
                            format!("{value}.")
                        } else {
                            "•".to_string()
                        };
                        items.push(
                            json!({"@type":"pageBlockListItem","label":label,"blocks":blocks,
                            "has_checkbox":check.is_some(),"is_checked":check.unwrap_or(false),
                            "value":value,"type":if start.is_some(){"1"}else{""}}),
                        );
                    }
                    json!({"@type":"pageBlockList","items":items})
                }
                Event::Start(Tag::Table(align)) => self.table(align, sub)?,
                Event::Start(Tag::FootnoteDefinition(name)) => {
                    let mut lines = vec![];
                    for child in sub {
                        if !matches!(child.event, Event::Start(Tag::Paragraph)) {
                            return Err("Поддерживаются текстовые сноски.".into());
                        }
                        if !lines.is_empty() {
                            lines.push(plain("\n"));
                        }
                        lines.push(self.inline(&child.children)?);
                    }
                    let number = self.reference(name);
                    let body = sequence(vec![plain(&format!("[{number}] ")), sequence(lines)]);
                    paragraph(json!({"@type":"richTextReference","name":name.as_ref(),"text":body}))
                }
                Event::Start(Tag::HtmlBlock) if node.details_open.is_some() => {
                    let header = self.inline(&sub[0].children)?;
                    let blocks = self.blocks(&sub[1..])?;
                    if blocks.is_empty() {
                        return Err("Добавь содержимое раскрывающегося раздела.".into());
                    }
                    json!({"@type":"pageBlockDetails", "header":header, "blocks":blocks, "is_open":node.details_open})
                }
                Event::Start(Tag::HtmlBlock) | Event::Html(_) => {
                    return Err(
                        "Используй Markdown. HTML-блоки в этой статье не поддерживаются.".into(),
                    )
                }
                _ => return Err("Этот блок Markdown нельзя представить в статье Telegram.".into()),
            };
            out.push(block);
        }
        self.nested -= 1;
        Ok(out)
    }
    fn reference(&mut self, name: &str) -> usize {
        if let Some(i) = self.footnotes.iter().position(|k| k == name) {
            i + 1
        } else {
            self.footnotes.push(name.into());
            self.footnotes.len()
        }
    }
    fn paragraphs(&mut self, nodes: &[Node<'_>]) -> Result<Vec<Value>> {
        let skip = usize::from(
            nodes
                .first()
                .is_some_and(|n| matches!(n.event, Event::TaskListMarker(_))),
        );
        let nodes = &nodes[skip..];
        let mut out = Vec::new();
        let mut first = 0;
        for (i, node) in nodes.iter().enumerate() {
            let block = match &node.event {
                Event::DisplayMath(value) => {
                    self.text(value)?;
                    json!({"@type":"pageBlockMathematicalExpression","expression":value.as_ref()})
                }
                Event::Start(Tag::Image {
                    dest_url, title, ..
                }) if !dest_url.starts_with("tg://emoji?")
                    && !dest_url.starts_with("tg://time?") =>
                {
                    self.media_block(dest_url, title)?
                }
                _ => continue,
            };
            let mut end = i;
            while end > first && matches!(nodes[end - 1].event, Event::SoftBreak | Event::HardBreak)
            {
                end -= 1;
            }
            if first < end {
                self.count(1)?;
                out.push(paragraph(self.inline(&nodes[first..end])?));
            }
            self.count(1)?;
            out.push(block);
            first = i + 1;
            while first < nodes.len()
                && matches!(nodes[first].event, Event::SoftBreak | Event::HardBreak)
            {
                first += 1;
            }
        }
        if first < nodes.len() {
            self.count(1)?;
            out.push(paragraph(self.inline(&nodes[first..])?));
        }
        Ok(out)
    }

    fn media_block(&mut self, url: &str, title: &str) -> Result<Value> {
        if let Some(i) = url
            .strip_prefix("hadal-block:")
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
        {
            let item = self
                .kept
                .get(i)
                .ok_or("Блок из другой статьи недоступен.")?;
            if self.reused[i] {
                return Err("Сохранённый блок нельзя дублировать.".into());
            }
            self.reused[i] = true;
            return Ok(item.clone());
        }
        self.media += 1;
        if self.media > self.limits.media {
            return Err(format!(
                "В статье допустимо до {} вложений.",
                self.limits.media
            ));
        }
        if let Some(key) = url.strip_prefix("hadal-media:") {
            if !self.local.insert(key.to_owned()) {
                return Err("Файл повторяется. Для второй копии выбери его повторно.".into());
            }
            self.text(title)?;
            return crate::article_media_data::draft_block(self.format, key, title);
        }
        if crate::article_media_data::attached(self.format) {
            return Err("Вложение по адресу нельзя объединить с локальными файлами. Выбери файл с компьютера.".into());
        }
        if !self.kept.is_empty() {
            return Err("Нельзя смешивать новые медиа по ссылке с сохранёнными блоками.".into());
        }
        if !self.bot
            || !(url.starts_with("https://") || url.starts_with("http://"))
            || !inline::valid_link(url)
        {
            return Err("Медиа по URL доступны при отправке от бота. Для обычной ссылки убери ! перед [текстом].".into());
        }
        self.text(title)?;
        // Telegram resolves this URL after the user explicitly sends. A local
        // preview must never contact an arbitrary server.
        Ok(paragraph(plain(&format!(
            "Вложение по ссылке · {url}\n{title}"
        ))))
    }

    fn table(&mut self, align: &[Alignment], rows: &[Node<'_>]) -> Result<Value> {
        if align.len() > self.limits.columns {
            return Err(format!(
                "В таблице допустимо до {} столбцов.",
                self.limits.columns
            ));
        }
        self.count(rows.len())?;
        let mut cells = Vec::new();
        for row in rows {
            let header = matches!(row.event, Event::Start(Tag::TableHead));
            let mut line = Vec::new();
            for (i, cell) in row.children.iter().enumerate() {
                let align = match align.get(i) {
                    Some(Alignment::Center) => "pageBlockHorizontalAlignmentCenter",
                    Some(Alignment::Right) => "pageBlockHorizontalAlignmentRight",
                    _ => "pageBlockHorizontalAlignmentLeft",
                };
                line.push(
                    json!({"@type":"pageBlockTableCell","text":self.inline(&cell.children)?,
                    "is_header":header,"colspan":1,"rowspan":1,"align":{"@type":align},
                    "valign":{"@type":"pageBlockVerticalAlignmentTop"}}),
                );
            }
            cells.push(line);
        }
        Ok(
            json!({"@type":"pageBlockTable","cells":cells,"caption":null,
            "is_bordered":true,"is_striped":true,"is_compact":false}),
        )
    }
}

fn use_markdown(text: &str, bot: bool, format: &Value) -> bool {
    bot && !crate::article_media_data::attached(format)
        && format[KEEP].as_array().is_none_or(|a| a.is_empty())
        && !text.contains("<tg-button ")
        && !text
            .lines()
            .any(|s| s.trim_start().starts_with(">! ") || s.trim_start().starts_with("-# "))
}

pub(crate) fn parse(text: &str, limits: Limits, bot: bool, format: &Value) -> Result<Value> {
    let nodes = tree(text, limits)?;
    let kept = format[KEEP]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if kept.len() > limits.blocks {
        return Err("Слишком много сохранённых блоков статьи.".into());
    }
    let mut parser = Article {
        limits,
        bot: use_markdown(text, bot, format),
        kept,
        format,
        local: Default::default(),
        reused: vec![false; kept.len()],
        chars: 0,
        blocks: 0,
        media: 0,
        nested: 0,
        footnotes: vec![],
    };
    let blocks = parser.blocks(&nodes)?;
    if blocks.is_empty() {
        return Err("В статье нет содержимого.".into());
    }
    if parser.local.len()
        != format[crate::article_media_data::LOCAL]
            .as_object()
            .map_or(0, |m| m.len())
        || text.matches("hadal-media:").count() != parser.local.len()
    {
        return Err(
            "Ссылка на вложение статьи повреждена. Открой редактор и выбери файл заново.".into(),
        );
    }
    if parser.reused.iter().any(|&v| !v) {
        return Err("В статье пропал сохранённый блок. Верни его через отмену изменения.".into());
    }
    Ok(
        json!({"@type":"richMessage","blocks":blocks,"is_full":true,"is_rtl":format["_hadal_article_rtl"]==true}),
    )
}

pub(crate) fn input(text: &str, mut page: Value, bot: bool, format: &Value) -> Result<Value> {
    let source = if use_markdown(text, bot, format) {
        json!({"@type":"richMessageSourceMarkdown","text":text,"media":[]})
    } else {
        let mut blocks = page["blocks"].take();
        source::make_input(&mut blocks, format)?;
        json!({"@type":"richMessageSourceBlocks","blocks":blocks})
    };
    Ok(
        json!({"@type":"inputMessageRichMessage","clear_draft":false,
       "message":{"@type":"inputRichMessage","source":source,"detect_automatic_blocks":true,"is_rtl":page["is_rtl"]==true}}),
    )
}

#[cfg(test)]
#[path = "rich_message/tests.rs"]
mod tests;
