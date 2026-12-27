use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(i32)]
pub(super) enum Tool {
    Undo,
    Redo,
    ParagraphMenu,
    FormatMenu,
    ListMenu,
    Table,
    Link,
    Picture,
    Formula,
    Emoji,
    Paragraph,
    Heading,
    Heading2,
    Heading3,
    Heading4,
    Heading5,
    Heading6,
    Quote,
    PullQuote,
    BlockCode,
    Small,
    Divider,
    Source,
    Bold,
    Italic,
    Underline,
    Strike,
    Spoiler,
    Sup,
    Sub,
    Highlight,
    Code,
    List,
    Ordered,
    Task,
    CheckedTask,
    LinkButton,
}

pub(super) const TOOLS: [(Tool, &str, &str); 10] = [
    (Tool::Undo, "Отменить действие", "Отменить действие, Ctrl+Z"),
    (
        Tool::Redo,
        "Повторить действие",
        "Повторить действие, Ctrl+Y",
    ),
    (
        Tool::ParagraphMenu,
        "Стиль абзаца",
        "Абзац, заголовок, цитата и вид Markdown",
    ),
    (Tool::FormatMenu, "Формат текста", "Форматирование текста"),
    (Tool::ListMenu, "Список", "Списки и задачи"),
    (Tool::Table, "Вставить таблицу", "Таблица с двумя столбцами"),
    (Tool::Link, "Вставить ссылку", "Вставить ссылку, Ctrl+K"),
    (Tool::Picture, "Добавить медиа", "Добавить фото или файл"),
    (Tool::Formula, "Вставить формулу", "Формула в LaTeX"),
    (Tool::Emoji, "Вставить эмодзи", "Эмодзи"),
];

const PARAGRAPHS: &[(Tool, &str)] = &[
    (Tool::Paragraph, "Обычный текст"),
    (Tool::Heading, "Заголовок 1"),
    (Tool::Heading2, "Заголовок 2"),
    (Tool::Heading3, "Заголовок 3"),
    (Tool::Heading4, "Заголовок 4"),
    (Tool::Heading5, "Заголовок 5"),
    (Tool::Heading6, "Заголовок 6"),
    (Tool::Quote, "Цитата"),
    (Tool::PullQuote, "Выносная цитата"),
    (Tool::BlockCode, "Блок кода"),
    (Tool::Small, "Мелкий шрифт"),
    (Tool::Divider, "Разделитель"),
    (Tool::Source, "Показать Markdown  ·  Ctrl+Shift+M"),
];

const FORMATS: &[(Tool, &str)] = &[
    (Tool::Bold, "Жирный  ·  Ctrl+B"),
    (Tool::Italic, "Курсив  ·  Ctrl+I"),
    (Tool::Underline, "Подчёркнутый  ·  Ctrl+U"),
    (Tool::Strike, "Зачёркнутый"),
    (Tool::Spoiler, "Скрытый текст"),
    (Tool::Sup, "Верхний индекс"),
    (Tool::Sub, "Нижний индекс"),
    (Tool::Highlight, "Подсветка"),
    (Tool::Code, "Код"),
    (Tool::LinkButton, "Кнопка-ссылка"),
];
const LISTS: &[(Tool, &str)] = &[
    (Tool::List, "Маркированный список"),
    (Tool::Ordered, "Нумерованный список"),
    (Tool::Task, "Задачи"),
    (Tool::CheckedTask, "Выполненные задачи"),
];
pub(super) const EMOJI: &[&str] = &[
    "😀", "😄", "😂", "🥰", "😍", "😎", "🤔", "🙃", "🥳", "😅", "😳", "😢", "😴", "😱", "🤩", "🤗",
    "👍", "👎", "👏", "🙌", "🤝", "💪", "👌", "🙏", "❤️", "💛", "💙", "💜", "🔥", "⭐", "✨", "🎉",
    "☀️", "🍀", "🌊", "🌍", "🌙", "🌷", "🐈", "🐶", "💡", "📌", "📎", "✍️", "🗓️", "📷", "🚀", "🎯",
    "✅", "❌", "❗", "❓", "🔔", "🔗", "💬", "📚",
];

impl Tool {
    pub(super) fn id(self) -> i32 {
        FIRST_TOOL + self as i32
    }
    pub(super) fn from_id(id: i32) -> Option<Self> {
        TOOLS
            .iter()
            .map(|t| t.0)
            .chain(PARAGRAPHS.iter().chain(FORMATS).chain(LISTS).map(|t| t.0))
            .find(|t| t.id() == id)
    }
    pub(super) fn menu(self) -> Option<&'static [(Tool, &'static str)]> {
        match self {
            Self::ParagraphMenu => Some(PARAGRAPHS),
            Self::FormatMenu => Some(FORMATS),
            Self::ListMenu => Some(LISTS),
            _ => None,
        }
    }
    fn block(self) -> Option<(&'static str, &'static str)> {
        use Tool::*;
        Some(match self {
            Paragraph => ("", ""),
            Heading => ("# ", "Заголовок"),
            Heading2 => ("## ", "Заголовок"),
            Heading3 => ("### ", "Заголовок"),
            Heading4 => ("#### ", "Заголовок"),
            Heading5 => ("##### ", "Заголовок"),
            Heading6 => ("###### ", "Заголовок"),
            Quote => ("> ", "Цитата"),
            PullQuote => (">! ", "Цитата"),
            Small => ("-# ", "Текст"),
            List => ("- ", "Пункт"),
            Ordered => ("1. ", "Пункт"),
            Task => ("- [ ] ", "Задача"),
            CheckedTask => ("- [x] ", "Задача"),
            _ => return None,
        })
    }
    fn inline(self) -> Option<(&'static str, &'static str, &'static str)> {
        use Tool::*;
        Some(match self {
            Bold => ("**", "**", "текст"),
            Italic => ("*", "*", "текст"),
            Spoiler => ("||", "||", "скрытый текст"),
            Underline => ("<u>", "</u>", "текст"),
            Strike => ("~~", "~~", "текст"),
            Sup => ("<sup>", "</sup>", "индекс"),
            Sub => ("<sub>", "</sub>", "индекс"),
            Highlight => ("==", "==", "текст"),
            Code => ("`", "`", "код"),
            Formula => ("$", "$", "x^2"),
            _ => return None,
        })
    }
}

// A block style replaces another block style. Strip one recognized prefix
// only. Deeper nesting and unrelated punctuation are part of the content.
pub(super) fn prefix(line: &str) -> (Tool, usize) {
    for &(tool, _) in PARAGRAPHS.iter().chain(LISTS.iter().rev()) {
        if let Some((marker, _)) = tool.block() {
            if !marker.is_empty() && line.starts_with(marker) {
                return (tool, marker.len());
            }
        }
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && line[digits..].starts_with(". ") {
        return (Tool::Ordered, digits + 2);
    }
    (Tool::Paragraph, 0)
}

pub(super) fn checked(source: &str, selection: &Range<usize>, tool: Tool, raw: bool) -> bool {
    if tool == Tool::Source {
        return raw;
    }
    let Some(a) = byte_at(source, selection.start) else {
        return false;
    };
    if tool.block().is_some() {
        let start = source[..a].rfind('\n').map_or(0, |i| i + 1);
        return prefix(&source[start..]).0 == tool;
    }
    let Some((left, right, _)) = tool.inline() else {
        return false;
    };
    let Some(b) = byte_at(source, selection.end) else {
        return false;
    };
    wraps(source, a, b, tool, left, right)
}

fn wraps(source: &str, a: usize, b: usize, tool: Tool, left: &str, right: &str) -> bool {
    let before = &source[..a];
    let after = &source[b..];
    let bold_only = tool == Tool::Italic
        && before.ends_with("**")
        && !before.ends_with("***")
        && after.starts_with("**")
        && !after.starts_with("***");
    before.ends_with(left) && after.starts_with(right) && !bold_only
}

fn block_text(lines: &str, tool: Tool) -> Option<(String, Range<usize>)> {
    let (marker, placeholder) = tool.block()?;
    if lines.is_empty() {
        return Some((
            format!("{marker}{placeholder}"),
            marker.len()..marker.len() + placeholder.len(),
        ));
    }
    // Both Telegram extensions are recognized only at the beginning of a
    // paragraph. Continuation lines must not acquire a literal "! " or "-# ".
    let standalone = matches!(tool, Tool::PullQuote | Tool::Small);
    let remove = tool == Tool::Paragraph
        || if standalone {
            lines.split("\n\n").all(|line| prefix(line).0 == tool)
        } else {
            lines.split('\n').all(|line| prefix(line).0 == tool)
        };
    let mut out = String::new();
    let mut first = true;
    for (i, line) in lines.split('\n').enumerate() {
        if i != 0 {
            out.push('\n')
        }
        if standalone && line.is_empty() {
            first = true;
            continue;
        }
        if !remove {
            if tool == Tool::Ordered {
                out.push_str(&format!("{}. ", i + 1));
            } else if standalone && !first {
                if tool == Tool::PullQuote {
                    out.push_str("> ")
                }
            } else {
                out.push_str(marker);
            }
        }
        let (kind, n) = prefix(line);
        let continuation = standalone && !first;
        if continuation && remove && !(tool == Tool::PullQuote && kind == Tool::Quote) {
            out.push_str(line);
        } else {
            out.push_str(&line[n..]);
        }
        first = false;
    }
    let start = if !remove && !lines.contains('\n') {
        marker.len()
    } else {
        0
    };
    let end = out.len();
    Some((out, start..end))
}

pub(super) fn insertion(
    source: &str,
    selection: Range<usize>,
    value: &str,
    block: bool,
) -> Option<Change> {
    if value.contains(['\0', '\r']) || selection.start > selection.end {
        return None;
    }
    let a = byte_at(source, selection.start)?;
    let b = byte_at(source, selection.end)?;
    let (at, insert, skip) = if block {
        // Keep selected text intact and put a block after it.
        let left = if b == 0 {
            0
        } else {
            2usize.saturating_sub(
                source[..b]
                    .bytes()
                    .rev()
                    .take_while(|&b| b == b'\n')
                    .count(),
            )
        };
        let skip = source[b..]
            .bytes()
            .take(2)
            .take_while(|&b| b == b'\n')
            .count();
        (
            b,
            format!("{}{value}{}", "\n".repeat(left), "\n".repeat(2 - skip)),
            skip,
        )
    } else {
        (a, value.to_owned(), 0)
    };
    let end = insert.len();
    let mut result = change(source, at, b, insert, end..end)?;
    // Reuse pre-existing blank lines while placing the caret after the
    // separator, clear of the closing parenthesis or rule.
    let caret = result.select.end + skip;
    result.select = caret..caret;
    Some(result)
}

// Each operation is one EM_REPLACESEL, including all lines of a quotation.
// The selection is left inside the delimiters, ready to type or toggle.
pub(super) fn format_change(source: &str, selection: Range<usize>, tool: Tool) -> Option<Change> {
    use Tool::*;
    if selection.start > selection.end {
        return None;
    }
    let mut a = byte_at(source, selection.start)?;
    let mut b = a + byte_at(&source[a..], selection.end - selection.start)?;
    if tool == BlockCode && a == b {
        a = source[..a].rfind('\n').map_or(0, |i| i + 1);
        b += source[b..].find('\n').unwrap_or(source.len() - b);
    }
    let selected = &source[a..b];
    let (insert, inside) = match tool {
        Divider => return insertion(source, selection, "---", true),
        t if t.block().is_some() => {
            a = source[..a].rfind('\n').map_or(0, |i| i + 1);
            if selected.ends_with('\n') {
                b -= 1;
            } else {
                b += source[b..].find('\n').unwrap_or(source.len() - b);
            }
            let (mut value, mut selected) = block_text(&source[a..b], tool)?;
            if matches!(tool, PullQuote | Small) && prefix(&value).0 == tool {
                if a > 1 && !source[..a].ends_with("\n\n") {
                    value.insert(0, '\n');
                    selected.start += 1;
                    selected.end += 1;
                }
                if source[b..].len() > 1 && !source[b..].starts_with("\n\n") {
                    value.push('\n')
                }
            }
            (value, selected)
        }
        LinkButton => {
            if selected.contains(['\r', '\n', '<', '>', '"']) {
                return None;
            }
            let as_url = selected.starts_with("https://") || selected.starts_with("http://");
            let label = if as_url || selected.is_empty() {
                "Открыть"
            } else {
                selected
            };
            let url = if as_url {
                selected.replace('&', "&amp;")
            } else {
                "https://".to_owned()
            };
            let start = "<tg-button type=\"url\" url=\"";
            let head = format!("{start}{url}\">");
            let inside = if as_url {
                head.len()..head.len() + label.len()
            } else {
                start.len()..start.len() + url.len()
            };
            (format!("{head}{label}</tg-button>"), inside)
        }
        Link => {
            let is_url = (selected.starts_with("https://") || selected.starts_with("http://"))
                && !selected.contains(['(', ')'])
                && !selected.chars().any(char::is_whitespace);
            let label = if is_url || selected.is_empty() {
                "текст"
            } else {
                selected
            };
            let url = if is_url { selected } else { "https://" };
            let target = label.len() + 3;
            let range = if is_url {
                1..1 + label.len()
            } else {
                target..target + url.len()
            };
            (format!("[{label}]({url})"), range)
        }
        Table => {
            let mut out = String::new();
            if a > 0 && !source[..a].ends_with('\n') {
                out.push('\n');
            }
            let name = "Столбец 1";
            let pos = out.len() + 2;
            out.push_str("| Столбец 1 | Столбец 2 |\n| --- | --- |");
            let rows = if selected.is_empty() {
                "Значение\tЗначение"
            } else {
                selected
            };
            for row in rows.lines() {
                let (left, right) = row.split_once('\t').unwrap_or((row, ""));
                out.push_str("\n| ");
                out.push_str(&left.replace('|', "\\|"));
                out.push_str(" | ");
                out.push_str(&right.replace('|', "\\|"));
                out.push_str(" |");
            }
            if selected.ends_with('\n') || (b < source.len() && !source[b..].starts_with('\n')) {
                out.push('\n');
            }
            (out, pos..pos + name.len())
        }
        Code | BlockCode if tool == BlockCode || selected.contains(['\n', '`']) => {
            let selected = if selected.is_empty() {
                "код"
            } else {
                selected
            };
            let ticks = selected
                .split(|ch| ch != '`')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let fence = "`".repeat((ticks + 1).max(3));
            let head = if a > 0 && !source[..a].ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let tail = if b < source.len() && !source[b..].starts_with('\n') {
                "\n"
            } else {
                ""
            };
            let pos = head.len() + fence.len() + 1;
            let separator = if selected.ends_with('\n') { "" } else { "\n" };
            (
                format!("{head}{fence}\n{selected}{separator}{fence}{tail}"),
                pos..pos + selected.len(),
            )
        }
        _ => {
            let (left, right, placeholder) = if tool == Formula && selected.contains('\n') {
                ("$$", "$$", "x^2")
            } else {
                tool.inline()?
            };
            if !selected.is_empty() && wraps(source, a, b, tool, left, right) {
                a -= left.len();
                b += right.len();
                (selected.to_owned(), 0..selected.len())
            } else {
                let text = if selected.is_empty() {
                    placeholder
                } else {
                    selected
                };
                (
                    format!("{left}{text}{right}"),
                    left.len()..left.len() + text.len(),
                )
            }
        }
    };
    change(source, a, b, insert, inside)
}

fn change(
    source: &str,
    a: usize,
    b: usize,
    insert: String,
    inside: Range<usize>,
) -> Option<Change> {
    let start = units(&source[..a]);
    let end = start + units(&source[a..b]);
    if start + units(&insert) + units(&source[b..]) > SOURCE_LIMIT {
        return None;
    }
    let from = start + units(&insert[..inside.start]);
    let to = from + units(&insert[inside]);
    Some(Change {
        replace: start..end,
        insert,
        select: from..to,
    })
}
