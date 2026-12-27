//! A deterministic travel illustration for the hidden channel fixture.
//! The sky and water are visibly different even at thumbnail resolution.
use crate::spoiler_data::mix;
use serde_json::{json, Value};
use std::{fs, io::Write, path::PathBuf};

const W: u32 = 1180;
const H: u32 = 590;

pub(super) struct Landscape(PathBuf);

impl Drop for Landscape {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) fn pixel(x: u32, y: u32) -> u32 {
    let u = x as f32 / W as f32;
    let v = y as f32 / H as f32;
    let sun = ((u - 0.63) * 2.0).hypot(v - 0.34);
    let mut color = mix(0x485aab, 0xffaf9d, (v * 440.0) as u32);
    color = mix(color, 0xffcc86, (190.0 - 290.0 * sun) as u32);
    if sun < 0.118 {
        color = 0xfff0be;
    }
    // Three ridgelines receding into the haze.
    for (i, (base, x0, slope, ink)) in [
        (0.32, 0.36, 0.48, 0xc0778e),
        (0.41, 0.83, 0.71, 0x915e8e),
        (0.37, 0.16, 0.69, 0x514985),
    ]
    .into_iter()
    .enumerate()
    {
        let a = u + i as f32;
        if v > base
            + (u - x0).abs() * slope
            + 0.037 * (a * 29.).sin()
            + 0.015 * (a * 71.).cos()
            + 0.003 * (a * 410.).sin()
        {
            color = ink;
        }
    }
    if v > 0.615 {
        let ripple = (x as f32 * 0.09 + (y as f32 * 2.35).cos() * 18.).sin();
        let width = 0.045 + (v - 0.615) * 0.14 + ripple * 0.025;
        color = mix(0xe4a2ad, 0x294784, ((v - 0.615) * 665.) as u32);
        if (u - 0.63).abs() < width && y % 7 < 5 {
            color = mix(color, 0xffdfa4, (180. + 59. * ripple) as u32);
        }
    }
    // Serrated spruce silhouettes frame the reflection.
    let shore = 0.59 + u.min(1.0 - u) * 0.83;
    let crown = (x % 28).abs_diff(14) as f32 / 14.;
    let height = (0.035 + 0.11 * ((x / 28 * 73) % 29) as f32 / 29.)
        * (1. - crown)
        * (1. - 2. * u.min(1. - u));
    if v > shore - height && (u < 0.34 || u > 0.77) && v < 0.665 + 0.35 * (u - 0.62).abs() {
        color = 0x243465;
    }
    if v > 0.78 + (u * 9.).sin() * 0.035 + u.min(1. - u) * 0.72 - height * 1.7 {
        color = 0x172648;
    }
    color
}

impl Landscape {
    pub(super) fn create() -> Self {
        Self::frame(0)
    }

    pub(super) fn frame(frame: u32) -> Self {
        let mut bmp = Vec::with_capacity((54 + W * H * 3) as usize);
        bmp.extend(*b"BM");
        for field in [54 + W * H * 3, 0, 54, 40, W, H] {
            bmp.extend(field.to_le_bytes());
        }
        bmp.extend(1u16.to_le_bytes());
        bmp.extend(24u16.to_le_bytes());
        bmp.extend(0u32.to_le_bytes());
        bmp.extend((W * H * 3).to_le_bytes());
        bmp.extend([0; 16]);
        for y in (0..H).rev() {
            for x in 0..W {
                let color = match frame {
                    1 => mix(pixel((W - x) * 2 / 3, y), 0xfac37d, 45),
                    2 => mix(pixel(W / 4 + x / 2, H / 8 + y * 3 / 4), 0x782b72, 64),
                    3 => mix(pixel(W / 3 + x * 2 / 3, y), 0x071447, 135),
                    _ => pixel(x, y),
                };
                bmp.extend_from_slice(&color.to_le_bytes()[..3]);
            }
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("hadal-lake-{}-{stamp}.bmp", std::process::id()));
        let mut file = fs::File::create_new(&path).unwrap();
        let image = Self(path);
        file.write_all(&bmp).unwrap();
        image
    }

    pub(super) fn photo(&self, id: i64, caption: &str) -> Value {
        let file = json!({"@type":"file", "id":id, "size":54 + W * H * 3,
            "local":{"is_downloading_completed":true, "path":self.0.to_str().unwrap()}});
        json!({"@type":"messagePhoto","photo":{"sizes":[{"type":"x","width":W,"height":H,"photo":file}]},
            "caption":{"@type":"formattedText","text":caption,"entities":[]}})
    }

    pub(super) fn video(&self) -> Value {
        let thumbnail = self.photo(1003, "")["photo"]["sizes"][0]["photo"].clone();
        json!({"@type":"messageVideo","video":{"@type":"video","duration":73,
            "width":W,"height":H,"video":{"@type":"file","id":1004,"size":7200000},
            "thumbnail":{"@type":"thumbnail","file":thumbnail,"width":W,"height":H}},
            "caption":{"@type":"formattedText","text":"Один вечер на озере. Сняли с пристани, пока ждали последний паром."}})
    }

    pub(super) fn article(&self) -> Value {
        let photo = self.photo(1042, "")["photo"].clone();
        json!({"@type":"messageRichMessage","message":{"@type":"richMessage","is_full":true,"blocks":[
            {"@type":"pageBlockSectionHeading","text":{"@type":"richTextPlain","text":"К озеру на вечерней электричке"}},
            {"@type":"pageBlockParagraph","text":{"@type":"richTexts","texts":[
                {"@type":"richTextBold","text":{"@type":"richTextPlain","text":"Три километра пешком."}},
                {"@type":"richTextPlain","text":" Маршрут вдоль воды для тех, у кого есть всего пара часов до заката."}]}},
            {"@type":"pageBlockPhoto","photo":photo,"caption":{"@type":"pageBlockCaption",
                "text":{"@type":"richTextPlain","text":"Вид на залив с деревянной пристани"}}},
            {"@type":"pageBlockSectionHeading","size":3,"text":{"@type":"richTextPlain","text":"За старой лодочной станцией"}},
            {"@type":"pageBlockParagraph","text":{"@type":"richTextPlain",
                "text":"С платформы сверните к реке. Пройдите вдоль лодочных сараев и выберите левую тропу у моста."}},
            {"@type":"pageBlockParagraph","text":{"@type":"richTextPlain",
                "text":"Через десять минут сосны расступятся. Слева от пристани на камнях ещё тепло, а за мысом уже видны огни парома."}}
        ]}})
    }
}

pub(super) const CHAT: i64 = -907;
pub(super) const POST: i64 = 633;
pub(super) const ORIGINAL: i64 = 612;

pub(super) fn conversation(a: &crate::App, image: &Landscape) -> Value {
    let mut m = a.model.borrow_mut();
    m.ready = true;
    m.connected = true;
    m.me = 22;
    for (id, name, text, count) in [
        (61, "Соня Речная", "Захвачу термос с чаем", 2),
        (62, "Ян Лесной", "Встретимся у вокзала?", 0),
        (63, "Инга Лукина", "Пришли, пожалуйста, трек", 1),
        (64, "Саша Орлов", "Уже дома", 0),
        (65, "Лена Маркова", "Свет был потрясающий!", 0),
    ] {
        m.users.insert(id, name.to_owned());
        m.handle(&json!({"@type":"chat","id":id,"title":name,
            "type":{"@type":"chatTypePrivate","user_id":id},
            "unread_count":count,"positions":[{"list":crate::folders::list(0),"order":(100-id).to_string()}],
            "last_message":{"@type":"message","id":id*100,"chat_id":id,"date":1797931800-(id-60)*630,
                "sender_id":{"@type":"messageSenderUser","user_id":id},"can_be_saved":true,
                "content":{"@type":"messageText","text":{"text":text}}}}));
    }
    let title = "Вдоль берега";
    let sender = json!({"@type":"messageSenderChat","chat_id":CHAT});
    m.handle(&json!({"@type":"chat","id":CHAT,"title":title,
        "type":{"@type":"chatTypeSupergroup","supergroup_id":907,"is_channel":true},
        "positions":[{"list":crate::folders::list(0),"order":"900"}]}));
    m.sort_live();
    let i = m.ids[&CHAT];
    m.choose(i, String::new());
    m.chats[i].verified = true;
    let quote = "Где лучше встречать закат у озера?";
    let source = json!({"@type":"message","id":ORIGINAL,"chat_id":CHAT,"date":1797915300,
        "is_channel_post":true,"sender_id":sender,"can_be_saved":true,
        "content":image.photo(1001,quote)});
    // The original is outside the visible history page, already resolved by
    // the same correlated response path used for a getRepliedMessage result.
    let headline = "Последний свет на озере";
    let caption = format!("{headline}\nОт старой пристани идите по тропе вдоль воды. Через десять минут за соснами откроется вид на весь залив.");
    let mut content = image.photo(1002, &caption);
    content["caption"]["entities"] = json!([{"@type":"textEntity","offset":0,
        "length":headline.encode_utf16().count(),"type":{"@type":"textEntityTypeBold"}}]);
    let reactions: Vec<_> = [
        ("❤", 183, true),
        ("🔥", 52, false),
        ("👍", 29, false),
        ("😍", 8, false),
    ]
    .into_iter()
    .map(|(emoji, n, chosen)| {
        json!({"type":{"@type":"reactionTypeEmoji","emoji":emoji},
            "total_count":n,"is_chosen":chosen})
    })
    .collect();
    let post = json!({"@type":"message","chat_id":CHAT,"id":POST,"date":1797931800,
        "is_channel_post":true,"sender_id":sender,"can_be_saved":true,
        "reply_to":{"@type":"messageReplyToMessage","chat_id":CHAT,"message_id":ORIGINAL,
            "quote":{"@type":"textQuote","text":{"@type":"formattedText","text":quote}}},
        "content":content,"interaction_info":{"@type":"messageInteractionInfo","view_count":18305,
            "reactions":{"reactions":reactions},
            "reply_info":{"@type":"messageReplyInfo","reply_count":24,
                "recent_replier_ids":[{"@type":"messageSenderUser","user_id":61},
                    {"@type":"messageSenderUser","user_id":62},{"@type":"messageSenderUser","user_id":63}],
                "last_read_inbox_message_id":617,"last_read_outbox_message_id":620,"last_message_id":631}}});
    m.handle(&post);
    drop(m);
    let mut ui = a.ui.borrow_mut();
    ui.quote_targets.insert(POST, (CHAT, ORIGINAL));
    ui.quote_pending.insert(POST, 77);
    drop(ui);
    let mut source = source;
    source["@extra"] = json!({"op":"quote","chat":CHAT,"id":POST,"token":77});
    unsafe { a.quote_response(&source) };
    post
}
