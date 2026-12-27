//! Telegram articles use TDLib page blocks but do not have a web URL.
use super::{field, thumbnail, Preview, Value};
use std::io::{self, Write};
use std::sync::Arc;

// Retain a bounded serialized copy instead of a JSON tree on every row.
// Requests for truncated articles bind to the original chat and message ID.
const INLINE_BYTES: usize = 96 * 1024;
struct Body(Vec<u8>);
impl Write for Body {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > INLINE_BYTES.saturating_sub(self.0.len()) {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct Excerpt {
    title: String,
    description: String,
    nodes: usize,
}

impl Excerpt {
    fn append(text: &mut String, s: &str) {
        for c in s.chars().take(640) {
            if text.len() >= 640 {
                break;
            }
            if c.is_whitespace() || c.is_control() {
                if !text.is_empty() && !text.ends_with(' ') {
                    text.push(' ');
                }
            } else {
                text.push(c);
            }
        }
    }

    fn inline(&mut self, text: &mut String, v: &Value, depth: u8) {
        if depth > 20 || self.nodes >= 256 || text.len() >= 640 {
            return;
        }
        self.nodes += 1;
        match field(v, "@type") {
            "richTextSpoiler" => Self::append(text, "•••"),
            "richTextPlain" => Self::append(text, field(v, "text")),
            "richTextCustomEmoji" => Self::append(text, field(v, "alternative_text")),
            "richTextMathematicalExpression" => Self::append(text, field(v, "expression")),
            "richTexts" => {
                for part in v["texts"].as_array().into_iter().flatten().take(256) {
                    if self.nodes >= 256 || text.len() >= 640 {
                        break;
                    }
                    self.inline(text, part, depth + 1);
                }
            }
            _ if v["text"].is_object() => self.inline(text, &v["text"], depth + 1),
            _ => {}
        }
    }

    fn blocks(&mut self, list: &Value, depth: u8) {
        if depth > 16 {
            return;
        }
        for block in list.as_array().into_iter().flatten().take(64) {
            if self.nodes >= 256 || !self.description.is_empty() {
                break;
            }
            self.nodes += 1;
            let mut line = String::new();
            match field(block, "@type") {
                "pageBlockBlockQuote" => self.blocks(&block["blocks"], depth + 1),
                "pageBlockList" => self.blocks(&block["items"][0]["blocks"], depth + 1),
                "pageBlockExpandableBlockQuote" | "pageBlockThinking" => continue,
                "pageBlockDetails" => self.inline(&mut line, &block["header"], 0),
                "pageBlockFooter" => self.inline(&mut line, &block["footer"], 0),
                "pageBlockMathematicalExpression" => {
                    Self::append(&mut line, field(block, "expression"))
                }
                "pageBlockTable" => {
                    self.inline(&mut line, &block["caption"], 0);
                    if line.is_empty() {
                        line.push_str("Таблица");
                    }
                }
                _ if block["text"].is_object() => self.inline(&mut line, &block["text"], 0),
                _ if block["has_spoiler"] != true => {
                    self.inline(&mut line, &block["caption"]["text"], 0)
                }
                _ => {}
            }
            if line.trim().is_empty() {
                continue;
            }
            if self.title.is_empty() {
                self.title = line;
            } else {
                self.description = line;
            }
        }
    }

    fn new(message: &Value) -> Self {
        let mut out = Self::default();
        out.blocks(&message["blocks"], 0);
        out
    }
}

impl Preview {
    pub fn summary(message: &Value) -> String {
        let excerpt = Excerpt::new(message);
        match (excerpt.title.trim(), excerpt.description.trim()) {
            ("", _) => "Статья Telegram".into(),
            (title, "") => format!("Статья · {title}"),
            (title, description) => format!("Статья · {title} — {description}"),
        }
    }
    pub(super) fn telegram_article(message: &Value) -> Self {
        let mut body = Body(Vec::new());
        if !message["is_full"].is_boolean()
            || !message["blocks"].is_array()
            || serde_json::to_writer(&mut body, message).is_err()
        {
            body.0.clear();
        }
        let excerpt = Excerpt::new(message);
        let thumb = message["blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
            .filter(|b| b["@type"] == "pageBlockPhoto" && b["has_spoiler"] != true)
            .find_map(|b| thumbnail(&b["photo"]));
        Self {
            rich: Some(Arc::from(body.0)),
            instant: true,
            site: "Статья".into(),
            title: if excerpt.title.is_empty() {
                "Статья Telegram".into()
            } else {
                excerpt.title
            },
            description: excerpt.description,
            thumb,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn article_preview_does_not_expose_spoilers_or_treat_links_as_pages() {
        let mut content = json!({"@type":"messageRichMessage","message":{"@type":"richMessage",
          "is_full":true,"blocks":[{"@type":"pageBlockSectionHeading","text":{"@type":"richTextPlain","text":"Новости"}},
          {"@type":"pageBlockParagraph","text":{"@type":"richTexts","texts":[
            {"@type":"richTextUrl","url":"https://example.org/secret","text":{"@type":"richTextPlain","text":"Сайт"}},
            {"@type":"richTextSpoiler","text":{"@type":"richTextPlain","text":"secret"}}]}}]}});
        let p = Preview::parse(&content).unwrap();
        assert_eq!(p.title, "Новости");
        assert!(p.url.is_empty() && p.instant && !p.description.contains("secret"));
        assert!(!Preview::summary(&content["message"]).contains("secret"));
        assert_eq!(
            serde_json::from_slice::<Value>(p.rich.as_ref().unwrap()).unwrap(),
            content["message"]
        );
        content["message"]["is_full"] = json!(false);
        let partial = Preview::parse(&content).unwrap().rich.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&partial).unwrap(),
            content["message"]
        );
        content["message"]["is_full"] = json!(true);
        content["message"]["blocks"][1]["text"]["texts"][0]["url"] =
            json!("a".repeat(INLINE_BYTES));
        assert!(Preview::parse(&content).unwrap().rich.unwrap().is_empty());
    }
}
