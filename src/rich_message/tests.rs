use super::*;
fn page(text: &str) -> Value {
    parse(text, Limits::default(), false, &Value::Null).unwrap()
}

#[test]
fn one_native_article_for_a_long_post_and_two_account_kinds() {
    let text = format!(
        "# Заголовок 🦀\n\n{}Конец 🦀",
        "Очень длинная строка. ".repeat(440)
    );
    let article = page(&text);
    let account = input(&text, article.clone(), false, &Value::Null).unwrap();
    assert_eq!(account["@type"], "inputMessageRichMessage");
    let source = &account["message"]["source"];
    assert_eq!(source["@type"], "richMessageSourceBlocks");
    assert_eq!(source["blocks"][0]["@type"], "inputPageBlockSectionHeading");
    assert_eq!(source["blocks"][0]["size"], 1);
    assert_eq!(
        source["blocks"][1]["text"]["text"],
        text.split_once("\n\n").unwrap().1
    );
    let bot = input(&text, article, true, &Value::Null).unwrap();
    assert_eq!(
        bot["message"]["source"]["@type"],
        "richMessageSourceMarkdown"
    );
    assert_eq!(bot["message"]["source"]["text"], text);
}

#[test]
fn markdown_layout_normalizes_final_spaces_but_draft_and_bot_keep_the_source() {
    let source = "Заметка  ";
    let fmt = format(source, &Value::Null);
    let parsed = page(source);
    assert_eq!(parsed["blocks"][0]["text"]["text"], "Заметка");
    assert_eq!(fmt["text"], source);
    let bot = input(source, parsed, true, &fmt).unwrap();
    assert_eq!(bot["message"]["source"]["text"], source);
}

#[test]
fn telegram_styles_and_nested_blocks() {
    let s = "## Раздел\n\n**жирный _курсив_** <u>линия</u> ~~удалено~~ ==маркер== ||скрыто|| \
        [сайт](https://telegram.org/) [друг](tg://user?id=234) ![👍](tg://emoji?id=545) $x+1$ \
        H<sub>2</sub>O, 2<sup>3</sup>\n\n> Текст со сноской[^n].\n\n\
        - [x] Первый\n- [ ] Второй\n\n1. Номер\n2. Номер\n\n\
        | Один | Два |\n|:-----|----:|\n| 1 | 2 |\n\n\
        ```rust\nlet a = b || c;\n```\n\n---\n\n$$x^2$$\n\n[^n]: Подробнее";
    let p = page(s);
    let input = input(s, p, false, &Value::Null).unwrap();
    let b = &input["message"]["source"]["blocks"];
    let tokens = b.to_string();
    for kind in [
        "Bold",
        "Italic",
        "Strikethrough",
        "Underline",
        "Superscript",
        "Subscript",
        "Marked",
        "Spoiler",
        "MentionName",
        "Url",
        "CustomEmoji",
        "MathematicalExpression",
        "Reference",
        "ReferenceLink",
    ] {
        assert!(
            tokens.contains(&format!("\"richText{kind}\"")),
            "missing {kind}"
        );
    }
    for kind in [
        "SectionHeading",
        "BlockQuote",
        "List",
        "ListItem",
        "Table",
        "Preformatted",
        "Divider",
        "MathematicalExpression",
    ] {
        assert!(
            tokens.contains(&format!("\"inputPageBlock{kind}\"")),
            "missing {kind}"
        );
    }
    assert_eq!(b[3]["items"][0]["is_checked"], true);
    assert_eq!(b[3]["items"][1]["has_checkbox"], true);
    assert_eq!(b[4]["items"][1]["value"], 2);
    assert_eq!(
        b[5]["cells"][1][1]["align"]["@type"],
        "pageBlockHorizontalAlignmentRight"
    );
    assert_eq!(b[6]["text"]["text"], "let a = b || c;");
    assert_eq!(b[6]["language"], "rust");
}

#[test]
fn links_and_placeholders_do_not_gain_file_access() {
    for s in [
        "![](file:///private.txt)",
        "[x](javascript:alert)",
        "![](hadal-block:1)",
        "[x](https://host@target/)",
        "||секрет",
    ] {
        assert!(
            parse(s, Limits::default(), true, &Value::Null).is_err(),
            "{s}"
        );
    }
    let photo = "![](https://example.org/a.jpg \"Подпись\")";
    assert!(parse(photo, Limits::default(), false, &Value::Null).is_err());
    let p = parse(photo, Limits::default(), true, &Value::Null).unwrap();
    assert_eq!(
        input(photo, p, true, &Value::Null).unwrap()["message"]["source"]["text"],
        photo
    );
}

#[test]
fn editing_keeps_a_telegram_photo_and_strips_paths() {
    let mut p = page("# Публикация\n\n**Первое** слово");
    p["blocks"].as_array_mut().unwrap().push(json!({"@type":"pageBlockPhoto","photo":{"sizes":[
        {"width":80,"height":48,"photo":{"@type":"file","remote":{"id":"small"}}},
        {"width":800,"height":480,"photo":{"@type":"file","remote":{"id":"full"},"local":{"path":"private.jpg"}}}
    ]},"caption":null,"has_spoiler":true}));
    let (text, fmt) = to_markdown(&p).unwrap();
    assert!(active(&fmt) && text.contains("hadal-block:1"));
    assert!(!fmt.to_string().contains("private.jpg"));
    let edited = text.replace("Первое", "Новое");
    let p = parse(&edited, Limits::default(), false, &fmt).unwrap();
    let req = input(&edited, p, false, &fmt).unwrap();
    let blocks = &req["message"]["source"]["blocks"];
    assert!(blocks[1].to_string().contains("Новое"));
    assert_eq!(
        blocks[2]["photo"]["photo"],
        json!({"@type":"inputFileRemote","id":"full"})
    );
    assert_eq!(blocks[2]["has_spoiler"], true);
    assert!(parse("Пропало", Limits::default(), false, &fmt).is_err());
    assert!(parse(&format!("{text}\n\n{text}"), Limits::default(), false, &fmt).is_err());
}

#[test]
fn server_limits_and_source_escaping() {
    let mut limits = Limits::default();
    limits.article = 3;
    assert!(parse("**Да**!", limits, false, &Value::Null).is_ok());
    assert!(parse("**Да**!!", limits, false, &Value::Null).is_err());
    limits = Limits::default();
    limits.blocks = 2;
    assert!(parse("a\n\nb\n\nc", limits, false, &Value::Null).is_err());
    limits = Limits::default();
    limits.columns = 1;
    assert!(parse("A | B\n---|---\n1|2", limits, false, &Value::Null).is_err());
    assert!(parse(
        &"😀".repeat(SOURCE_LIMIT / 2 + 1),
        limits,
        false,
        &Value::Null
    )
    .is_err());
    let p = page("```rust\nlet x = ```;\n```\n\n\\*слово\\*");
    let (s, fmt) = to_markdown(&p).unwrap();
    let parsed = parse(&s, Limits::default(), false, &fmt).unwrap();
    assert_eq!(parsed["blocks"][0], p["blocks"][0]);
    assert!(!parsed.to_string().contains("richTextItalic"));
}

#[test]
fn telegram_nested_details_keep_markdown_and_literal_code() {
    let source = "# Прогулка\n\n<details open><summary>**Маршрут**</summary>\n\
        ### Причал\n- Питьевая вода\n- <ins>Билет</ins>\n\n\
        <details>\n<summary>Координаты</summary>\n\n<code>55.751</code>\n\n\
        ```html\n</details>\n```\n</details>\n</details>\n\nКонец";
    let p = page(source);
    let details = &p["blocks"][1];
    assert_eq!(details["@type"], "pageBlockDetails");
    assert_eq!(details["is_open"], true);
    assert_eq!(details["header"]["@type"], "richTextBold");
    let nested = &details["blocks"][2];
    assert_eq!(nested["is_open"], false);
    assert_eq!(nested["blocks"][0]["text"]["@type"], "richTextFixed");
    assert_eq!(nested["blocks"][1]["text"]["text"], "</details>");
    assert_eq!(p["blocks"][2]["text"]["text"], "Конец");
    let (text, fmt) = to_markdown(&p).unwrap();
    assert!(text.contains("<details open>") && !text.contains("hadal-block"));
    let send = input(&text, page(&text), false, &fmt).unwrap();
    assert_eq!(
        send["message"]["source"]["blocks"][1]["blocks"][2]["@type"],
        "inputPageBlockDetails"
    );
}

#[test]
fn telegram_details_reject_malformed_or_excessive_nesting() {
    for s in [
        "<details>\nбез заголовка\n</details>",
        "<details><summary>Тема</summary>\nНе закрыт",
        "</details>",
        "<details><summary>Пустой</summary>\n</details>",
    ] {
        assert!(parse(s, Limits::default(), false, &Value::Null).is_err());
    }
    let deep = format!(
        "{}текст\n{}",
        "<details><summary>Тема</summary>\n".repeat(17),
        "</details>\n".repeat(17)
    );
    assert!(parse(&deep, Limits::default(), false, &Value::Null).is_err());
}
