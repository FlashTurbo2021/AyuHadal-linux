use super::*;
use pulldown_cmark::LinkType;

pub(super) fn valid_link(url: &str) -> bool {
    if url.len()>8192 || url.chars().any(|c|c.is_control()||c.is_whitespace()||
        matches!(c,'\\'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')){return false;}
    url.split_once("://").is_some_and(|(scheme, rest)| {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        matches!(scheme, "http" | "https")
            && !host.is_empty()
            && !host.contains('@')
            && host != "hadal.invalid"
    })
}

fn wrapper(kind: &str, text: Value) -> Value {
    json!({"@type":kind,"text":text})
}
fn link(url: &str, ty: LinkType, text: Value) -> Result<Value> {
    if url.len() > 8192 || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Проверь адрес ссылки в статье.".into());
    }
    if let Some(email) = url
        .strip_prefix("mailto:")
        .or_else(|| (ty == LinkType::Email).then_some(url))
    {
        Ok(json!({"@type":"richTextEmailAddress","text":text,"email_address":email}))
    } else if let Some(tel) = url.strip_prefix("tel:") {
        Ok(json!({"@type":"richTextPhoneNumber","text":text,"phone_number":tel}))
    } else if let Some(id) = url
        .strip_prefix("tg://user?id=")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| *n > 0)
    {
        Ok(json!({"@type":"richTextMentionName","text":text,"user_id":id}))
    } else if let Some(name) = url.strip_prefix('#').filter(|s| !s.is_empty()) {
        Ok(json!({"@type":"richTextAnchorLink","text":text,"anchor_name":name,"url":""}))
    } else if valid_link(url) {
        Ok(json!({"@type":"richTextUrl","text":text,"url":url,"is_cached":false}))
    } else {
        Err("Недопустимая ссылка в статье. Используй https://, http://, mailto:, tel: или tg://user?id=…".into())
    }
}

// Only a typed URL button is authored here. Never infer an action from
// visible label text, or transfer callback data from pasted markup.
fn button_attrs(s: &str) -> Result<(String, &'static str)> {
    let bad = "Проверь тип, стиль и адрес кнопки-ссылки.";
    let mut attrs = s
        .strip_prefix("<tg-button ")
        .and_then(|s| s.strip_suffix('>'))
        .ok_or(bad)?
        .trim();
    let (mut link, mut style, mut ty) = (None, None, None);
    while !attrs.is_empty() {
        let (key, rest) = attrs.split_once("=\"").ok_or(bad)?;
        let (val, tail) = rest.split_once('"').ok_or(bad)?;
        if !tail.is_empty() && !tail.starts_with(' ') {
            return Err(bad.into());
        }
        match key {
            "url" if link.is_none() => link = Some(val),
            "type" if ty.is_none() => ty = Some(val),
            "style" if style.is_none() => style = Some(val),
            _ => return Err(bad.into()),
        }
        attrs = tail.trim_start();
    }
    let url = link.ok_or(bad)?.replace("&amp;", "&");
    if ty != Some("url") || !valid_link(&url) || url.contains(['<', '>', '"']) {
        return Err(bad.into());
    }
    let style = match style.unwrap_or("default") {
        "default" => "buttonStyleDefault",
        "primary" => "buttonStylePrimary",
        "success" => "buttonStyleSuccess",
        "danger" => "buttonStyleDanger",
        "link" => "buttonStyleLink",
        _ => return Err(bad.into()),
    };
    Ok((url, style))
}

struct Span {
    kind: &'static str,
    marker: &'static str,
    at: usize,
}

#[derive(Default)]
struct Line {
    spans: Vec<Span>,
    items: Vec<Value>,
}

impl Line {
    fn markup(
        &mut self,
        marker: &'static str,
        kind: &'static str,
        end: bool,
        max: usize,
    ) -> Result<()> {
        if end {
            let Some(span) = self.spans.pop().filter(|s| s.marker == marker) else {
                return Err("Проверь порядок открывающих и закрывающих меток Markdown.".into());
            };
            let parts = self.items.split_off(span.at);
            if parts.is_empty() {
                return Err("Пустая область форматирования в статье.".into());
            }
            self.items.push(wrapper(span.kind, sequence(parts)));
        } else {
            if self.spans.len() >= max {
                return Err("Слишком много вложенных стилей в статье.".into());
            }
            self.spans.push(Span {
                marker,
                kind,
                at: self.items.len(),
            });
        }
        Ok(())
    }
    fn tag(&mut self, s: &str, max: usize) -> Result<bool> {
        let lower = s.to_ascii_lowercase();
        let name = lower.trim().trim_start_matches('<').trim_end_matches('>');
        let end = name.starts_with('/');
        let (tag, kind) = match name.trim_start_matches('/') {
            "u" | "ins" => ("u", "richTextUnderline"),
            "code" => ("code", "richTextFixed"),
            "b" | "strong" => ("b", "richTextBold"),
            "i" | "em" => ("i", "richTextItalic"),
            "s" | "del" | "strike" => ("s", "richTextStrikethrough"),
            "sup" => ("sup", "richTextSuperscript"),
            "sub" => ("sub", "richTextSubscript"),
            "mark" => ("mark", "richTextMarked"),
            "tg-spoiler" => ("tg-spoiler", "richTextSpoiler"),
            "br" | "br/" | "br /" => {
                self.items.push(plain("\n"));
                return Ok(true);
            }
            _ => return Ok(false),
        };
        self.markup(tag, kind, end, max)?;
        Ok(true)
    }
    fn text(
        &mut self,
        article: &mut Article<'_>,
        mut s: &str,
        escaped: bool,
        max: usize,
    ) -> Result<()> {
        if escaped && !s.is_empty() {
            let first = s.chars().next().unwrap().len_utf8();
            article.text(&s[..first])?;
            self.items.push(plain(&s[..first]));
            s = &s[first..];
        }
        while !s.is_empty() {
            let next = s
                .as_bytes()
                .windows(2)
                .position(|w| w == b"||" || w == b"==")
                .unwrap_or(s.len());
            if next > 0 {
                article.text(&s[..next])?;
                self.items.push(plain(&s[..next]));
            }
            if next == s.len() {
                break;
            }
            s = &s[next..];
            let (marker, kind) = if s.starts_with("||") {
                ("||", "richTextSpoiler")
            } else {
                ("==", "richTextMarked")
            };
            let closing = self.spans.last().is_some_and(|p| p.marker == marker);
            self.markup(marker, kind, closing, max)?;
            s = &s[2..];
        }
        Ok(())
    }
}

impl Article<'_> {
    pub(super) fn inline(&mut self, nodes: &[Node<'_>]) -> Result<Value> {
        self.spans(nodes, self.nested)
    }

    fn spans(&mut self, nodes: &[Node<'_>], depth: usize) -> Result<Value> {
        if depth > self.limits.depth {
            return Err("Слишком много вложенных стилей в статье.".into());
        }
        let mut line = Line::default();
        let mut tail = nodes;
        while let Some((n, rest)) = tail.split_first() {
            tail = rest;
            let sub = &n.children;
            let inner = depth + line.spans.len() + 1;
            let max = self.limits.depth - depth;
            let value = match &n.event {
                Event::Text(s) => {
                    line.text(self, s, n.escaped, max)?;
                    continue;
                }
                Event::SoftBreak | Event::HardBreak => {
                    self.text("\n")?;
                    plain("\n")
                }
                Event::Code(code) => {
                    self.text(code)?;
                    wrapper("richTextFixed", plain(code))
                }
                Event::InlineMath(source) | Event::DisplayMath(source) => {
                    self.text(source)?;
                    json!({"@type":"richTextMathematicalExpression","expression":source.as_ref()})
                }
                Event::InlineHtml(s) if s.starts_with("<tg-button ") => {
                    let (url, style) = button_attrs(s)?;
                    let end = tail
                        .iter()
                        .position(
                            |v| matches!(&v.event,Event::InlineHtml(tag) if &**tag=="</tg-button>"),
                        )
                        .ok_or("Не закрыта кнопка-ссылка.")?;
                    let label = &tail[..end];
                    if label.is_empty() || label.iter().any(|n| !matches!(n.event, Event::Text(_)))
                    {
                        return Err("Для кнопки укажи короткую подпись без разметки.".into());
                    }
                    let mut text = String::new();
                    for n in label {
                        if let Event::Text(s) = &n.event {
                            text.push_str(s)
                        }
                    }
                    if text.trim().is_empty() {
                        return Err("У кнопки нет подписи.".into());
                    }
                    self.text(&text)?;
                    tail = &tail[end + 1..];
                    json!({"@type":"richTextButton","button":{"@type":"inlineButton",
                        "text":plain(&text),"style":{"@type":style},
                        "type":{"@type":"inlineKeyboardButtonTypeUrl","url":url}}})
                }
                Event::InlineHtml(s) if &**s == "</tg-button>" => {
                    return Err("Проверь начало кнопки-ссылки.".into())
                }
                Event::InlineHtml(s) => {
                    if line.tag(s, max)? {
                        continue;
                    }
                    self.text(s)?;
                    plain(s)
                }
                Event::Start(Tag::Strong) => wrapper("richTextBold", self.spans(sub, inner)?),
                Event::Start(Tag::Emphasis) => wrapper("richTextItalic", self.spans(sub, inner)?),
                Event::Start(Tag::Strikethrough) => {
                    wrapper("richTextStrikethrough", self.spans(sub, inner)?)
                }
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    ..
                }) => link(dest_url, *link_type, self.spans(sub, inner)?)?,
                Event::Start(Tag::Image { dest_url, .. }) => {
                    let alt = sub
                        .iter()
                        .filter_map(|n| match &n.event {
                            Event::Text(s) => Some(&**s),
                            _ => None,
                        })
                        .collect::<String>();
                    self.text(&alt)?;
                    if let Some(id) = dest_url
                        .strip_prefix("tg://emoji?id=")
                        .and_then(|v| v.parse::<i64>().ok())
                        .filter(|&v| v != 0)
                    {
                        json!({"@type":"richTextCustomEmoji","custom_emoji_id":id.to_string(),"alternative_text":alt})
                    } else if let Some(query) = dest_url.strip_prefix("tg://time?") {
                        let param = |key: &str| {
                            query.split('&').find_map(|p| {
                                p.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v)
                            })
                        };
                        let unix = param("unix")
                            .and_then(|s| s.parse::<i32>().ok())
                            .filter(|&v| v > 0)
                            .ok_or("Некорректная дата в статье.")?;
                        let style = param("format").unwrap_or("dt");
                        let precision = |c: char| {
                            if style.contains(c) {
                                "dateTimePartPrecisionShort"
                            } else if style.contains(c.to_ascii_uppercase()) {
                                "dateTimePartPrecisionLong"
                            } else {
                                "dateTimePartPrecisionNone"
                            }
                        };
                        let fmt = if style == "r" {
                            json!({"@type":"dateTimeFormattingTypeRelative"})
                        } else {
                            json!({"@type":"dateTimeFormattingTypeAbsolute","show_day_of_week":style.contains('w'),"date_precision":{"@type":precision('d')},"time_precision":{"@type":precision('t')}})
                        };
                        json!({"@type":"richTextDateTime","text":plain(&alt),"unix_time":unix,"formatting_type":fmt})
                    } else {
                        return Err("Помести вложение в отдельную строку статьи.".into());
                    }
                }
                Event::FootnoteReference(name) => {
                    let number = self.reference(name);
                    let label = format!("[{number}]");
                    self.text(&label)?;
                    json!({"@type":"richTextReferenceLink","text":plain(&label),"reference_name":name.as_ref(),"url":""})
                }
                Event::TaskListMarker(_) => continue,
                _ => return Err("Проверь вложенное форматирование Markdown.".into()),
            };
            line.items.push(value);
        }
        if let Some(last) = line.spans.last() {
            return Err(format!("Не закрыта метка «{}» в статье.", last.marker));
        }
        Ok(sequence(line.items))
    }
}
