//! Identity and actions shared by user, group and channel profile cards.
use super::*;

pub(super) const TILE_LABELS: [&str; 14] = [
    "Звук",
    "Обсуждение",
    "Управление",
    "Ещё",
    "Написать",
    "Звонок",
    "Видео",
    "Поиск",
    "Медиа",
    "Истории",
    "Видеочат",
    "Сменить",
    "Настройки",
    "Фото",
];

pub(super) fn tile_title(r: &Row) -> &str {
    match r.action {
        Action::Mute => "Звук",
        Action::VoiceCall(_) => "Звонок",
        Action::VideoCall(_) => "Видео",
        Action::Search => "Поиск",
        Action::List(_, _) => "Медиа",
        Action::StoryIndex | Action::Stories(_) => "Истории",
        Action::GroupCall(_) => "Видеочат",
        Action::Avatar => "Сменить",
        Action::Photos(_) => "Фото",
        Action::Server => "Настройки",
        _ => &r.name,
    }
}

fn group_key(chat: &Value) -> Option<(bool, i64)> {
    let kind = &chat["type"];
    let key = match kind["@type"].as_str()? {
        "chatTypeBasicGroup" => (false, number(&kind["basic_group_id"])),
        "chatTypeSupergroup" => (true, number(&kind["supergroup_id"])),
        _ => return None,
    };
    (key.1 > 0).then_some(key)
}

// Zero in a TDLib supergroup update can mean that the count is unknown.
// Never infer a total from a partially loaded supergroup member page.
fn member_total(info: &Value, basic: bool) -> Option<i64> {
    info["member_count"]
        .as_i64()
        .or_else(|| if basic { info["members"].as_array().map(|list| list.len() as i64) } else { None })
        .filter(|n| (1..=i32::MAX as i64).contains(n))
}

pub(super) fn audience_text(n: i64, channel: bool) -> String {
    let names = if channel {
        ["подписчик", "подписчика", "подписчиков"]
    } else {
        ["участник", "участника", "участников"]
    };
    let form = if (11..=14).contains(&(n % 100)) {
        2
    } else {
        match n % 10 {
            1 => 0,
            2..=4 => 1,
            _ => 2,
        }
    };
    format!("{n} {}", names[form])
}

impl State {
    fn identity_status(&self, m: &Model) -> Option<crate::model::peer_status::EmojiStatus> {
        if !m.ready || m.stream || m.demo || self.user["have_access"] == false
            || self.user["type"]["@type"] == "userTypeDeleted"
            || !self.chat["block_list"].is_null() || !self.full["block_list"].is_null()
        {
            return None;
        }
        match self.page {
            Some(Page::Own) => m.user_status(m.me),
            Some(Page::User(id)) => m.user_status(id),
            Some(Page::Chat(id)) => {
                if let Some(chat) = m.ids.get(&id).and_then(|i| m.chats.get(*i)) {
                    // This includes an authoritative removal while another
                    // profile was on top of the navigation stack.
                    return m.chat_status(chat);
                }
                if id == 0 || number(&self.chat["id"]) != id { return None }
                match self.chat["type"]["@type"].as_str() {
                    Some("chatTypePrivate") => m.user_status(number(&self.chat["type"]["user_id"])),
                    Some("chatTypeSupergroup") => crate::model::peer_status::EmojiStatus::current(&self.chat["emoji_status"]),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn remember_count(&mut self, key: (bool, i64), info: &Value) {
        if key.1 <= 0 {
            return;
        }
        if let Some(n) = member_total(info, !key.0) {
            if self.audience.len() >= 4096 && !self.audience.contains_key(&key) {
                self.audience.clear();
            }
            self.audience.insert(key, n);
        } else if info["member_count"].is_number() || !info["status"].is_null() {
            self.audience.remove(&key);
        }
    }

    pub(super) fn audience_update(&mut self, event: &Value) {
        let kind = event["@type"].as_str();
        let (key, info) = match kind {
            Some("updateBasicGroup") => ((false, number(&event["basic_group"]["id"])), &event["basic_group"]),
            Some("updateSupergroup") => ((true, number(&event["supergroup"]["id"])), &event["supergroup"]),
            Some("updateBasicGroupFullInfo") => {
                ((false, number(&event["basic_group_id"])), &event["basic_group_full_info"])
            }
            Some("updateSupergroupFullInfo") => {
                ((true, number(&event["supergroup_id"])), &event["supergroup_full_info"])
            }
            _ => return,
        };
        if key.1 <= 0 {
            return;
        }
        self.remember_count(key, info);
        if kind == Some("updateSupergroupFullInfo") {
            self.apply_member_access(key.1, info);
            return;
        }
        // A metadata change may arrive while a child view is on screen.
        // Back must never restore old administrator privileges or a balance.
        let basic_full = kind == Some("updateBasicGroupFullInfo");
        let lost_admin = key.0 && !channel_admin(&info["status"]);
        let update = |group: &mut Value, meta: &mut Value, context: &mut Value| {
            if basic_full {
                *group = info.clone();
            } else {
                *meta = info.clone();
                if lost_admin && context.is_object() {
                    context["channel_stars"] = Value::Null;
                }
            }
        };
        if group_key(&self.chat) == Some(key) {
            update(&mut self.group, &mut self.group_meta, &mut self.context);
        }
        let mut revoke_list = false;
        for saved in &mut self.back {
            if group_key(&saved.chat) == Some(key) {
                update(&mut saved.group, &mut saved.group_meta, &mut saved.context);
                revoke_list |= lost_admin && self.page == Some(Page::Admins(number(&saved.chat["id"])));
            }
        }
        if revoke_list {
            self.members_failed(MemberFailure::Denied);
        }
    }

    pub(super) fn profile_count(&mut self, info: &Value) {
        let Some(key) = group_key(&self.chat) else { return };
        if info["id"].as_i64().is_some_and(|id| id != key.1) {
            return;
        }
        self.remember_count(key, info);
    }

    pub(super) fn total_members(&self) -> Option<i64> {
        let key = group_key(&self.chat)?;
        self.audience
            .get(&key)
            .copied()
            .or_else(|| member_total(&self.group, !key.0))
            .or_else(|| member_total(&self.group_meta, !key.0))
    }

    pub(super) fn photo_user(&self) -> Option<i64> {
        let id = number(&self.user["id"]);
        (id > 0
            && !self.pending
            && self.user["type"]["@type"] != "userTypeDeleted"
            && (self.user["have_access"] == true || self.page == Some(Page::Own)))
        .then_some(id)
    }

    pub(super) fn profile_error(&mut self, kind: &str, failure: MemberFailure) {
        // A card restored with Back can contain the last successful reply.
        // Do not keep privileged actions or profile data after access is lost.
        if matches!(failure, MemberFailure::Denied | MemberFailure::Missing) {
            if matches!(kind, "chat" | "group" | "group_meta") {
                if let Some(key) = group_key(&self.chat) {
                    self.audience.remove(&key);
                }
                self.group = Value::Null;
                self.group_meta = Value::Null;
                self.context = Value::Null;
            }
            if matches!(kind, "chat" | "user" | "full") {
                self.full = Value::Null;
            }
            if matches!(kind, "chat" | "user") {
                self.user = Value::Null;
            }
            if kind == "chat" {
                self.chat = Value::Null;
                self.scope = Value::Null;
            }
            self.reset_buttons();
        }
        self.context["profile_retry"] = json!(failure.retry());
        self.note = match failure {
            MemberFailure::Denied => "Доступ к информации ограничен",
            MemberFailure::Offline => "Нет подключения к Telegram",
            _ => "Не удалось получить информацию",
        }
        .into();
    }

    fn subtitle(&self, m: &Model) -> (String, bool) {
        let own = self.page == Some(Page::Own);
        let id = number(&self.user["id"]);
        let channel = is_channel_profile(self);
        let mut online = false;
        let mut parts = Vec::with_capacity(2);
        if own {
            parts.push("Мой профиль".to_owned());
        } else if channel || group_key(&self.chat).is_some() {
            parts.push(
                self.total_members()
                    .map(|n| audience_text(n, channel))
                    .unwrap_or_else(|| if channel { "Канал" } else { "Группа" }.to_owned()),
            );
            let role = &self.group_meta["status"];
            if channel_admin(role) && (channel || username(&self.group_meta).is_empty()) {
                parts.push(
                    if role["@type"] == "chatMemberStatusCreator" {
                        "Владелец"
                    } else {
                        "Администратор"
                    }
                    .to_owned(),
                );
            }
        } else if id > 0 {
            if id == m.me {
                parts.push("Личные заметки".to_owned());
            } else if self.user["type"]["@type"] == "userTypeBot" {
                parts.push("Бот".to_owned());
            } else if let Some(label) = m
                .connected
                .then(|| self.status.get(&id).unwrap_or(&self.user["status"]))
                .and_then(|v| status_label(v, now()))
            {
                online = label == "В сети";
                parts.push(label);
            } else if self.user["is_contact"] == true {
                parts.push("В контактах".to_owned());
            }
        }
        let tag = if self.user.is_object() { username(&self.user) } else { username(&self.group_meta) };
        let already_title = self.user.is_object()
            && self.user["first_name"].as_str().unwrap_or("").trim().is_empty()
            && self.user["last_name"].as_str().unwrap_or("").trim().is_empty();
        if !channel && !already_title && !tag.is_empty() && parts.len() < 2 {
            parts.push(tag)
        }
        (parts.join(" · "), online)
    }
}

pub(super) fn profile_section(a: &Action) -> u8 {
    match a {
        Action::RetryProfile
        | Action::Detail(_)
        | Action::Members(_)
        | Action::Name
        | Action::Bio
        | Action::Username => 0,
        Action::List(..) => 1,
        Action::Photos(_)
        | Action::Stories(_)
        | Action::VoiceCall(_)
        | Action::VideoCall(_)
        | Action::SecretChat(_)
        | Action::Add(_)
        | Action::EmojiStatus
        | Action::GroupCall(_) => 2,
        Action::Pin | Action::LocalLabel(_) | Action::LocalNote(_) => 3,
        Action::Block | Action::BlockChat(_) | Action::Remove(_) | Action::Report(_) => 5,
        _ => 4,
    }
}

fn profile_actions(s: &State, mut rows: Vec<Row>) -> (Vec<Row>, Vec<Row>) {
    // All controls start with the same permission-checked rows as the list.
    // Moving a row into the toolbar keeps its exact target and accessible name.
    let mut quick = Vec::with_capacity(4);
    let mut take = |matches: fn(&Action) -> bool| {
        if quick.len() < 4 {
            if let Some(i) = rows.iter().position(|r| matches(&r.action)) {
                quick.push(rows.remove(i));
            }
        }
    };
    if s.page == Some(Page::Own) {
        take(|a| matches!(a, Action::Avatar));
        take(|a| matches!(a, Action::Photos(_)));
        take(|a| matches!(a, Action::StoryIndex));
        take(|a| matches!(a, Action::Server));
    } else {
        take(|a| matches!(a, Action::Write(_)));
        take(|a| matches!(a, Action::VoiceCall(_) | Action::GroupCall(_)));
        take(|a| matches!(a, Action::VideoCall(_)));
        take(|a| matches!(a, Action::Search));
        take(|a| matches!(a, Action::List(_, "searchMessagesFilterPhotoAndVideo")));
        take(|a| matches!(a, Action::Mute));
        take(|a| matches!(a, Action::Stories(_)));
    }
    rows.sort_by_key(|r| profile_section(&r.action));
    (quick, rows)
}

impl App {
    pub(crate) fn contact_audience(&self, chat: &model::Chat) -> Option<String> {
        if self.locked.get() || self.model.try_borrow().ok()?.stream {
            return None;
        }
        let channel = chat.real.as_ref()?.kind == "channel";
        let key = if chat.supergroup > 0 {
            (true, chat.supergroup)
        } else if chat.basic_group > 0 {
            (false, chat.basic_group)
        } else {
            return None;
        };
        self.contact_ui.borrow().audience.get(&key).map(|&n| audience_text(n, channel))
    }

    pub(super) fn contact_card(&self, g: Geo, m: &Model, s: &State, fonts: &Fonts) -> Option<ProfilePanel> {
        if !s.page.is_some_and(page_is_profile) {
            return None;
        }
        if is_channel_profile(s) {
            return Some(ProfilePanel::new(g, s, fonts));
        }
        let (tiles, rows) = profile_actions(s, self.contact_rows(m, s));
        Some(ProfilePanel::build(g, s, fonts, tiles, rows))
    }

    pub(super) unsafe fn draw_identity(&self, p: &Pen, m: &Model, s: &State, area: [i32; 4]) {
        let t = view::theme();
        let [x, y, w, _] = area;
        let title = match s.page {
            Some(Page::Chat(id)) => s.chat["title"]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .or_else(|| m.ids.get(&id).and_then(|&i| m.chats.get(i)).map(|c| c.name.clone()))
                .unwrap_or_default(),
            Some(Page::User(id)) if s.user.is_null() => m.users.get(&id).cloned().unwrap_or_default(),
            _ => name(&s.user),
        };
        let photo = if s.user["have_access"] == false || s.user["type"]["@type"] == "userTypeDeleted" {
            None
        } else {
            media::avatar(&s.chat["photo"]).or_else(|| media::avatar(&s.user["profile_photo"]))
        };
        let pic = profile_photo(x, y, s);
        let [l, top, d, _] = pic;
        let hot = s.photo_user().is_some() && s.button(pic);
        // Keep the entire hover ring in the region invalidated by contact_pointer.
        let face = [l + 2, top + 2, d - 4, d - 4];
        if hot {
            p.pill(l, top, d, d, d / 2, t.accent, t.base)
        }
        let (subtitle, online) = s.subtitle(m);
        let painted = if s.page == Some(Page::Own) {
            self.account_avatar(p, m, face)
        } else {
            self.preferences.get().effective_avatars() && photo.is_some_and(|f| self.avatar_preview(p, &f, face))
        };
        if !painted {
            p.pill(face[0], face[1], face[2], face[3], face[2] / 2, t.picked, if hot { t.accent } else { t.base });
            if title.is_empty() {
                p.text(l, top, d, d, "\u{e77b}", ICON, t.accent, DT_CENTER);
            } else {
                p.text(l, top, d, d, &live::initials(&title), NAME, t.accent, DT_CENTER);
            }
        }
        if online {
            p.pill(l + d - 15, top + d - 15, 16, 16, 8, t.base, t.base);
            p.pill(l + d - 12, top + d - 12, 10, 10, 5, 0x71cf9a, t.base);
        }
        let tx = l + d + 12;
        let tw = x + w - 56 - tx;
        let title_y = top + if subtitle.is_empty() { (d - 26) / 2 } else { 2 };
        let verified = !title.is_empty()
            && !m.stream
            && match s.page {
                Some(Page::Chat(id)) => m.verified_chat(id),
                Some(Page::User(id)) => m.verified_peers.contains(&(false, id)),
                Some(Page::Own) => m.verified_peers.contains(&(false, m.me)),
                _ => false,
            };
        let emoji = if !title.is_empty() && self.identity_visible(m)
            && self.preferences.get().effective_thumbnails() && tw >= 26 + 24 * i32::from(verified) + 52
        {
            s.identity_status(m)
        } else {
            None
        };
        let text_width = tw - 24 * i32::from(verified) - 26 * i32::from(emoji.is_some());
        let fallback = if s.note.is_empty() { "Загрузка…" } else { "Профиль" };
        p.text(tx, title_y, text_width, 26, if title.is_empty() { fallback } else { &title }, NAME, t.ink, 0);
        if verified || emoji.is_some() {
            let mark_x = tx + p.label_width(&title, NAME, 26).min(text_width) + 4;
            if verified {
                crate::chat_preview::verified_mark(p, [mark_x, title_y + 4, 18, 18], t.base);
            }
            if let Some(status) = emoji {
                self.draw_emoji_status(p, m, status, [mark_x + 23 * i32::from(verified), title_y + 2, 22, 22], t.base);
            }
        }
        p.text(tx, top + 28, tw, 22, &subtitle, SMALL, if online { t.accent } else { t.secondary }, 0);
        if !s.note.is_empty() {
            p.text(x + 16, y + 68, w - 32, 24, &s.note, SMALL, t.secondary, DT_CENTER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_removal_wins_over_stale_profile_and_unknown_channels_use_their_own_snapshot() {
        let mut m = Model::login("Тест", false, 0);
        m.ready = true;
        let mut s = State {
            page: Some(Page::Chat(-501)),
            chat: json!({"@type":"chat","id":-501,"title":"Канал",
                "type":{"@type":"chatTypeSupergroup","supergroup_id":501,"is_channel":true},
                "emoji_status":{"@type":"emojiStatus","custom_emoji_id":"8877"}}),
            ..Default::default()
        };
        assert_eq!(s.identity_status(&m).unwrap().id, 8877);
        m.stream = true;
        assert!(s.identity_status(&m).is_none());
        m.stream = false;
        m.handle(&s.chat);
        m.handle(&json!({"@type":"updateChatEmojiStatus","chat_id":-501,"emoji_status":null}));
        assert!(s.identity_status(&m).is_none());
        s.page = Some(Page::User(57));
        s.user = json!({"@type":"user","id":57,"first_name":"Тест",
            "emoji_status":{"@type":"emojiStatus","custom_emoji_id":"123"}});
        m.observe_user_identity(&s.user);
        assert_eq!(s.identity_status(&m).unwrap().id, 123);
        s.full = json!({"block_list":{"@type":"blockListMain"}});
        assert!(s.identity_status(&m).is_none());
        s.full = Value::Null;
        m.observe_user_identity(&json!({"id":57,"first_name":"Тест"}));
        assert!(s.identity_status(&m).is_none());
    }

    #[test]
    fn audience_requires_authoritative_counts_and_the_correct_group_kind() {
        let mut s =
            State { chat: json!({"type":{"@type":"chatTypeSupergroup","supergroup_id":51}}), ..Default::default() };
        s.audience_update(&json!({"@type":"updateBasicGroup","basic_group":{"id":51,"member_count":34}}));
        assert_eq!(s.total_members(), None);
        s.profile_count(&json!({"id":52,"member_count":47}));
        assert_eq!(s.total_members(), None);
        s.audience_update(&json!({"@type":"updateSupergroup","supergroup":{"id":51,"member_count":123}}));
        assert_eq!(s.total_members(), Some(123));
        s.audience_update(&json!({"@type":"updateSupergroup","supergroup":{"id":51,"member_count":0}}));
        assert_eq!(s.total_members(), None);
        s.chat = json!({"type":{"@type":"chatTypeBasicGroup","basic_group_id":51}});
        assert_eq!(s.total_members(), Some(34));
        assert_eq!(member_total(&json!({"members":[{},{}]}), true), Some(2));
        assert_eq!(member_total(&json!({"members":[{},{}]}), false), None);
        for (n, subscribers, members) in [
            (1, "1 подписчик", "1 участник"),
            (12, "12 подписчиков", "12 участников"),
            (22, "22 подписчика", "22 участника"),
            (111, "111 подписчиков", "111 участников"),
        ] {
            assert_eq!(audience_text(n, true), subscribers);
            assert_eq!(audience_text(n, false), members);
        }
    }

    #[test]
    fn revocation_also_updates_the_saved_channel_card() {
        let mut s = State {
            page: Some(Page::Chat(-17)),
            chat: json!({"id":-17,"type":{"@type":"chatTypeSupergroup","supergroup_id":17,"is_channel":true}}),
            group_meta: json!({"status":{"@type":"chatMemberStatusAdministrator"}}),
            context: json!({"channel_stars":{"star_count":800}}),
            ..Default::default()
        };
        let prior = s.snapshot().unwrap();
        s.back.push(prior);
        s.page = Some(Page::Admins(-17));
        s.results.push(row("Участник", "", Action::User(81)));
        s.audience_update(&json!({"@type":"updateSupergroup","supergroup":{"id":17,"member_count":34,
            "status":{"@type":"chatMemberStatusMember"}}}));
        assert!(s.results.is_empty());
        assert_eq!(s.member_failure, Some(MemberFailure::Denied));
        let prior = s.back.pop().unwrap();
        s.restore(prior);
        assert!(s.context["channel_stars"].is_null());
        assert!(!channel_admin(&s.group_meta["status"]));
        assert_eq!(s.total_members(), Some(34));
    }

    #[test]
    fn denied_profile_cannot_keep_old_management_or_balance_controls() {
        let mut s = State {
            page: Some(Page::Chat(-17)),
            chat: json!({"id":-17,"type":{"@type":"chatTypeSupergroup","supergroup_id":17,"is_channel":true}}),
            group_meta: json!({"status":{"@type":"chatMemberStatusAdministrator"}}),
            group: json!({"can_get_members":true,"can_get_star_revenue_statistics":true,"member_count":250}),
            context: json!({"channel_stars":{"star_count":800}}),
            ..Default::default()
        };
        assert!(channel_rows(&s).iter().any(|r| matches!(r.action, Action::Members(-17))));
        s.profile_error("group", MemberFailure::Denied);
        assert!(s.total_members().is_none());
        assert!(!channel_rows(&s)
            .iter()
            .any(|r| matches!(r.action, Action::Members(_) | Action::ChannelManage(_)) || r.name == "Баланс"));
        assert!(!s.context["profile_retry"].as_bool().unwrap());
        s.profile_error("group", MemberFailure::Temporary);
        assert_eq!(s.context["profile_retry"], true);
    }
}
