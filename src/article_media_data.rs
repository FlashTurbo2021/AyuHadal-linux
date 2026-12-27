//! Pure conversion of isolated draft references to typed TDLib blocks.
use crate::media_input::{self, Info, Kind};
use serde_json::{json, Value};
use std::path::Path;

pub(crate) const LOCAL: &str = "_hadal_article_files";
pub(crate) const TOKEN: &str = "_hadal_selected_media";
pub(crate) const CHANGED: &str =
    "Вложение изменилось или недоступно. Убери его из статьи и выбери файл заново.";
pub(crate) fn kind(entry: &Value) -> Result<Kind, String> {
    match entry["kind"].as_str() {
        Some("photo") => Ok(Kind::Photo),
        Some("video") => Ok(Kind::Video),
        Some("animation") => Ok(Kind::Animation),
        Some("audio") => Ok(Kind::Audio),
        Some("document") => Ok(Kind::Document),
        _ => Err("Неизвестный тип вложения статьи.".into()),
    }
}

pub(crate) fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Photo => "Фото",
        Kind::Video => "Видео",
        Kind::Animation => "Анимация",
        Kind::Audio => "Аудио",
        _ => "Файл",
    }
}

pub(crate) fn valid_key(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn selected(fmt: &Value) -> impl Iterator<Item = (&str, &Value)> {
    fmt[LOCAL]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v))
}

pub(crate) fn attached(fmt: &Value) -> bool {
    selected(fmt).next().is_some()
}

fn label(entry: &Value) -> Result<String, String> {
    let path = entry["path"].as_str().ok_or(CHANGED)?;
    let file = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(CHANGED)?;
    Ok(format!("{} · {}", name(kind(entry)?), file))
}

/// Parsing never reads a file. The preview marker contains neither local path
/// nor a TDLib file ID and is replaced before serializing input page blocks.
pub(crate) fn draft_block(fmt: &Value, key: &str, title: &str) -> Result<Value, String> {
    if !valid_key(key) {
        return Err("Недопустимая ссылка на вложение.".into());
    }
    let entry = &fmt[LOCAL][key];
    if !entry.is_object() {
        return Err("Файл из другой статьи недоступен. Выбери его заново.".into());
    }
    let text = if title.is_empty() {
        label(entry)?
    } else {
        title.to_owned()
    };
    Ok(
        json!({"@type":"pageBlockParagraph",(TOKEN):key,"_hadal_caption":title,
        "text":{"@type":"richTextPlain","text":text}}),
    )
}

pub(crate) fn input_block(block: &Value, fmt: &Value) -> Result<Value, String> {
    let key = block[TOKEN]
        .as_str()
        .filter(|s| valid_key(s))
        .ok_or(CHANGED)?;
    let entry = &fmt[LOCAL][key];
    let kind = kind(entry)?;
    let path = entry["path"].as_str().ok_or(CHANGED)?;
    let info = Info::from_json(&entry["info"]);
    let mut input =
        media_input::request(0, path, "", kind, info, false, 0, 0)["input_message_content"].take();
    let ty = input["@type"]
        .as_str()
        .and_then(|t| t.strip_prefix("inputMessage"))
        .ok_or(CHANGED)?;
    let caption = block["_hadal_caption"].as_str().unwrap_or_default();
    let mut result = json!({"@type":format!("inputPageBlock{ty}"),
        "caption":{"@type":"pageBlockCaption","text":{"@type":"richTextPlain","text":caption},"credit":null}});
    result[kind.key()] = input[kind.key()].take();
    if kind.spoiler() {
        result["has_spoiler"] = json!(false);
    }
    Ok(result)
}
