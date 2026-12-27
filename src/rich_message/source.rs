//! Round-trip a received article without reuploading local files.
use super::*;
fn kind(v: &Value) -> &str {
    v["@type"].as_str().unwrap_or("")
}

fn media(b: &mut Value, ty: &str) -> Result<()> {
    let field = match ty {
        "Photo" => "photo",
        "Video" => "video",
        "VoiceNote" => "voice_note",
        "Document" => "document",
        "Animation" => "animation",
        "Audio" => "audio",
        _ => return Err("Невозможно изменить эту статью без потери блока.".into()),
    };
    let source = b[field].take();
    let info = if ty == "Photo" {
        source["sizes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| {
                s["photo"]["remote"]["id"]
                    .as_str()
                    .is_some_and(|id| !id.is_empty())
            })
            .max_by_key(|s| {
                s["width"]
                    .as_i64()
                    .unwrap_or(0)
                    .saturating_mul(s["height"].as_i64().unwrap_or(0))
            })
            .ok_or("Нет исходной фотографии. Открой статью заново.")?
    } else {
        &source
    };
    let id = info[field]["remote"]["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 8192 && !s.contains("://"))
        .ok_or("Вложение статьи больше недоступно. Открой статью заново.")?;
    let mut file = json!({"@type":format!("input{ty}")});
    file[field] = json!({"@type":"inputFileRemote","id":id});
    for name in [
        "duration",
        "width",
        "height",
        "title",
        "performer",
        "waveform",
        "supports_streaming",
    ] {
        if !info[name].is_null() {
            file[name] = info[name].clone();
        }
    }
    b[field] = file;
    if let Some(obj) = b.as_object_mut() {
        obj.retain(|k, _| k == field || matches!(k.as_str(), "@type" | "caption" | "has_spoiler"));
    }
    Ok(())
}

pub(super) fn make_input(blocks: &mut Value, fmt: &Value) -> Result<()> {
    for b in blocks
        .as_array_mut()
        .ok_or("Не удалось восстановить блоки статьи.")?
    {
        if b.get(crate::article_media_data::TOKEN).is_some() {
            *b = crate::article_media_data::input_block(b, fmt)?;
            continue;
        }
        let ty = kind(b)
            .strip_prefix("pageBlock")
            .ok_or("Неизвестный тип блока статьи.")?
            .to_owned();
        match ty.as_str() {
            "BlockQuote" | "ExpandableBlockQuote" | "Details" | "Collage" | "Slideshow" => {
                make_input(&mut b["blocks"], fmt)?
            }
            "List" => {
                let items = b["items"]
                    .as_array_mut()
                    .ok_or("В статье повреждён список.")?;
                for item in items {
                    item["@type"] = json!("inputPageBlockListItem");
                    if let Some(o) = item.as_object_mut() {
                        o.remove("label");
                    }
                    make_input(&mut item["blocks"], fmt)?;
                }
            }
            "SectionHeading"
            | "Paragraph"
            | "Preformatted"
            | "Footer"
            | "Thinking"
            | "Divider"
            | "MathematicalExpression"
            | "Anchor"
            | "PullQuote"
            | "Table"
            | "Map"
            | "ButtonRow" => (),
            _ => media(b, &ty)?,
        }
        b["@type"] = json!(format!("inputPageBlock{ty}"));
    }
    Ok(())
}

fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "\\*`_~<>[]#|=$!+-.".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
fn code_fence(text: &str, min: usize) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat((longest + 1).max(min))
}
fn inline(v: &Value) -> Option<String> {
    let tag = kind(v);
    let s = match tag {
        "richTextPlain" => escape(v["text"].as_str()?),
        "richTextButton" => {
            let b = &v["button"];
            if kind(&b["type"]) != "inlineKeyboardButtonTypeUrl"
                || kind(&b["text"]) != "richTextPlain"
            {
                return None;
            }
            let url = b["type"]["url"].as_str()?;
            let label = b["text"]["text"].as_str()?;
            if !super::inline::valid_link(url)
                || url.contains(['"', '<', '>'])
                || label.contains(['\r', '\n'])
                || label.trim().is_empty()
            {
                return None;
            }
            let style = match kind(&b["style"]) {
                "buttonStyleDefault" | "" => "default",
                "buttonStyleLink" => "link",
                "buttonStylePrimary" => "primary",
                "buttonStyleSuccess" => "success",
                "buttonStyleDanger" => "danger",
                _ => return None,
            };
            let url = url.replace('&', "&amp;");
            format!(
                "<tg-button type=\"url\" url=\"{url}\" style=\"{style}\">{}</tg-button>",
                escape(label).replace('&', "&amp;")
            )
        }
        "richTexts" => v["texts"]
            .as_array()?
            .iter()
            .map(inline)
            .collect::<Option<String>>()?,
        "richTextCustomEmoji" => {
            let id = v["custom_emoji_id"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| v["custom_emoji_id"].as_i64().map(|n| n.to_string()))?;
            format!(
                "![{}](tg://emoji?id={id})",
                escape(v["alternative_text"].as_str()?)
            )
        }
        "richTextMathematicalExpression" => format!("${}$", v["expression"].as_str()?),
        "richTextFixed" if kind(&v["text"]) == "richTextPlain" => {
            let code = v["text"]["text"].as_str()?;
            if code.contains('\n') {
                return None;
            }
            let pad = if code.starts_with('`')
                || code.ends_with('`')
                || (code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty())
            {
                " "
            } else {
                ""
            };
            let fence = code_fence(code, 1);
            format!("{fence}{pad}{code}{pad}{fence}")
        }
        _ => {
            let inner = inline(&v["text"])?;
            let marker = match tag {
                "richTextBold" => "**",
                "richTextItalic" => "*",
                "richTextStrikethrough" => "~~",
                "richTextSpoiler" => "||",
                "richTextMarked" => "==",
                "richTextSuperscript" => return Some(format!("<sup>{inner}</sup>")),
                "richTextSubscript" => return Some(format!("<sub>{inner}</sub>")),
                "richTextUnderline" => return Some(format!("<u>{inner}</u>")),
                "richTextUrl"
                | "richTextEmailAddress"
                | "richTextPhoneNumber"
                | "richTextMentionName"
                | "richTextAnchorLink" => {
                    let url = match tag {
                        "richTextUrl" => v["url"].as_str()?.to_owned(),
                        "richTextEmailAddress" => {
                            format!("mailto:{}", v["email_address"].as_str()?)
                        }
                        "richTextPhoneNumber" => format!("tel:{}", v["phone_number"].as_str()?),
                        "richTextAnchorLink" => format!("#{}", v["anchor_name"].as_str()?),
                        _ => format!("tg://user?id={}", v["user_id"].as_i64()?),
                    };
                    if url.contains(['<', '>', '\n', '\r']) {
                        return None;
                    }
                    return Some(format!("[{inner}](<{url}>)"));
                }
                "richTextMention"
                | "richTextHashtag"
                | "richTextBotCommand"
                | "richTextCashtag"
                | "richTextBankCardNumber"
                | "richTextTonAddress" => return Some(inner),
                _ => return None,
            };
            format!("{marker}{inner}{marker}")
        }
    };
    Some(s)
}
fn nested(v: &Value) -> Option<String> {
    Some(
        v["blocks"]
            .as_array()?
            .iter()
            .map(markdown)
            .collect::<Option<Vec<_>>>()?
            .join("\n\n"),
    )
}
fn table(b: &Value) -> Option<String> {
    let rows = b["cells"].as_array()?;
    let first = rows.first()?.as_array()?;
    if !b["caption"].is_null() || first.is_empty() || b["is_compact"] == true {
        return None;
    }
    let mut lines = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let cells = row.as_array()?;
        if cells.len() != first.len() {
            return None;
        }
        let mut line = vec![];
        for (j, cell) in cells.iter().enumerate() {
            if cell["is_header"] != (i == 0)
                || cell["rowspan"] != 1
                || cell["colspan"] != 1
                || cell["align"] != first[j]["align"]
            {
                return None;
            }
            let text = inline(&cell["text"])?;
            if text.contains('\n') || text.contains("||") {
                return None;
            }
            line.push(text);
        }
        lines.push(format!("| {} |", line.join(" | ")));
        if i == 0 {
            let align = first
                .iter()
                .map(|c| match kind(&c["align"]) {
                    "pageBlockHorizontalAlignmentRight" => "---:",
                    "pageBlockHorizontalAlignmentCenter" => ":---:",
                    _ => ":---",
                })
                .collect::<Vec<_>>();
            lines.push(format!("| {} |", align.join(" | ")));
        }
    }
    Some(lines.join("\n"))
}
fn markdown(b: &Value) -> Option<String> {
    Some(match kind(b) {
        "pageBlockParagraph" => inline(&b["text"])?,
        "pageBlockSectionHeading" => format!(
            "{} {}",
            "#".repeat(b["size"].as_u64()?.clamp(1, 6) as usize),
            inline(&b["text"])?
        ),
        "pageBlockDivider" => "---".into(),
        "pageBlockFooter" => format!("-# {}", inline(&b["footer"])?),
        "pageBlockPullQuote" if b["credit"].is_null() => {
            let text = inline(&b["text"])?;
            if text.contains(['\n', '\r']) {
                return None;
            }
            format!(">! {text}")
        }
        "pageBlockPreformatted" if kind(&b["text"]) == "richTextPlain" => {
            let code = b["text"]["text"].as_str()?;
            let fence = code_fence(code, 3);
            let lang = b["language"].as_str()?;
            if lang.contains(['`', '\r', '\n']) || lang == "math" {
                return None;
            }
            format!("{fence}{lang}\n{code}\n{fence}")
        }
        "pageBlockMathematicalExpression" => {
            format!("$$\n{}\n$$", b["expression"].as_str()?.trim_matches('\n'))
        }
        "pageBlockBlockQuote" if b["credit"].is_null() => nested(b)?
            .split('\n')
            .map(|s| format!("> {s}"))
            .collect::<Vec<_>>()
            .join("\n"),
        "pageBlockTable" => table(b)?,
        "pageBlockDetails" => {
            let header = inline(&b["header"])?;
            if header.trim().is_empty() || header.contains(['\n', '\r']) {
                return None;
            }
            let open = if b["is_open"] == true { " open" } else { "" };
            format!(
                "<details{open}><summary>{header}</summary>\n\n{}\n\n</details>",
                nested(b)?
            )
        }
        "pageBlockList" => {
            let mut list = Vec::new();
            for item in b["items"].as_array()? {
                let prefix = match item["type"].as_str()? {
                    "" => "- ".to_string(),
                    "1" => format!("{}. ", item["value"].as_i64()?),
                    _ => return None,
                };
                let check = if item["has_checkbox"] != true {
                    ""
                } else if item["is_checked"] == true {
                    "[x] "
                } else {
                    "[ ] "
                };
                let indent = format!("\n{}", " ".repeat(prefix.len()));
                list.push(format!(
                    "{prefix}{check}{}",
                    nested(item)?.replace('\n', &indent)
                ));
            }
            list.join("\n")
        }
        _ => return None,
    })
}

// A non-Markdown block stays attached to an explicit, single-use token in the
// draft. Strip local paths before retaining a Telegram file in that draft.
fn clean(v: &mut Value) -> Result<()> {
    match v {
        Value::Array(values) => {
            for value in values {
                clean(value)?
            }
        }
        Value::Object(o) => {
            if o.get("@type").is_some_and(|v| v == "file") {
                let remote = o
                    .remove("remote")
                    .and_then(|mut v| v.get_mut("id").map(Value::take))
                    .unwrap_or_default();
                o.clear();
                o.insert("@type".into(), json!("file"));
                o.insert("remote".into(), json!({"id":remote}));
            } else {
                if o.get("@type").is_some_and(|t| t == "richTextIcon") {
                    return Err(
                        "Статья содержит значок, который нельзя перенести без потерь.".into(),
                    );
                }
                o.remove("@extra");
                o.remove(crate::article_media_data::TOKEN);
                for v in o.values_mut() {
                    clean(v)?
                }
            }
        }
        _ => (),
    }
    Ok(())
}
pub(crate) fn to_markdown(message: &Value) -> Result<(String, Value)> {
    if message["is_full"] != true {
        return Err("Сначала загрузи статью целиком.".into());
    }
    let mut kept = Vec::new();
    let mut lines = vec![];
    for block in message["blocks"]
        .as_array()
        .ok_or("Нет блоков для редактирования.")?
    {
        if let Some(s) = markdown(block).filter(|s| !s.trim().is_empty()) {
            lines.push(s);
        } else {
            let mut item = block.clone();
            clean(&mut item)?;
            make_input(&mut json!([item]), &Value::Null)?;
            let label = match kind(&item) {
                "pageBlockPhoto" => "Фото",
                "pageBlockVideo" => "Видео",
                "pageBlockTable" => "Таблица",
                "pageBlockDetails" => "Подробности",
                "pageBlockAudio" => "Аудио",
                "pageBlockButtonRow" => "Кнопки",
                _ => "Блок",
            };
            kept.push(item);
            lines.push(format!("![{label}](hadal-block:{})", kept.len()));
        }
    }
    let text = lines.join("\n\n");
    if text.trim().is_empty() || text.encode_utf16().count() > SOURCE_LIMIT || text.contains('\0') {
        return Err("Исходный текст статьи не помещается в редактор.".into());
    }
    let mut fmt = format(&text, &Value::Null);
    fmt["_hadal_article_rtl"] = json!(message["is_rtl"] == true);
    if !kept.is_empty() {
        if serde_json::to_vec(&kept).map_or(true, |v| v.len() > 512 * 1024) {
            return Err("Слишком большой объём вложенных данных для правки статьи.".into());
        }
        fmt[KEEP] = Value::Array(kept);
    }
    Ok((text, fmt))
}
