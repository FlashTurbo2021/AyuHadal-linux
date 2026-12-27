use super::*;

const AVAILABLE: &str = "picker_reactions";
const ICONS: &str = "picker_reaction_icons";
const LABELS: &str = "picker_reaction_labels";

impl App {
    pub(crate) fn reaction_picker_open(&self) -> bool {
        let s = self.stickers.borrow();
        s.open && s.reaction.is_some()
    }

    pub(crate) unsafe fn open_message_reactions(
        &self,
        chat: i64,
        id: i64,
        anchor: Option<(i32, i32)>,
        list: Option<Value>,
    ) {
        if self.locked.get() || self.busy.get() {
            return;
        }
        let Some(target) = Reactions::new(&self.model.borrow(), chat, id, anchor, self.premium_reactions()) else {
            return;
        };
        self.picker_close();
        {
            let mut s = self.stickers.borrow_mut();
            s.open = true;
            s.pack_view = false;
            s.reaction = Some(Box::new(target));
            s.tab = Tab::Emoji;
            s.source = Source::Recent;
            s.query.clear();
            s.catalog_return = None;
            s.restore_scroll = None;
            s.refresh_pending = false;
            s.packs.clear();
            s.recent_list.clear();
            s.groups = &[];
            s.filtered.clear();
            s.begin();
        }
        self.picker_create_input();
        let input = self.picker_input();
        if !input.is_null() {
            SetFocus(input);
        }
        if let Some(list) = list.filter(|v| {
            v["@type"] == "availableReactions"
                && (v["@extra"].is_null() || number(&v["@extra"]["chat"]) == chat && number(&v["@extra"]["id"]) == id)
        }) {
            self.reaction_list(&list);
        } else {
            self.request_reaction_list();
        }
        self.redraw();
    }

    pub(in crate::stickers) unsafe fn request_reaction_list(&self) {
        let (chat, id, token) = {
            let mut s = self.stickers.borrow_mut();
            let premium = s.premium;
            let Some(r) = s.reaction.as_mut() else { return };
            if !r.valid(self, premium) {
                drop(s);
                self.picker_close();
                return;
            }
            r.token = NEXT.fetch_add(1, Ordering::Relaxed);
            r.requested = Some(Instant::now());
            r.failed = false;
            let context = (r.scope.chat, r.message, r.token);
            s.waiting = true;
            s.message.clear();
            context
        };
        let mut req = social::available(chat, id);
        req["@extra"] = json!({"op":AVAILABLE, "token":token, "chat":chat, "id":id});
        if !self.send(req) {
            self.reaction_list(&Value::Null);
        }
        self.picker_refresh();
    }

    unsafe fn reaction_list(&self, list: &Value) {
        let (token, custom, labels, source, icons) = {
            let mut s = self.stickers.borrow_mut();
            let premium = s.premium;
            let Some(r) = s.reaction.as_mut() else { return };
            if !r.valid(self, premium) {
                drop(s);
                self.picker_close();
                return;
            }
            let mine = self
                .model
                .borrow()
                .row(r.message)
                .map(|row| {
                    row.data
                        .reactions
                        .iter()
                        .filter(|(key, _, own)| *own && key != social::PAID_KEY)
                        .take(512)
                        .map(|(key, _, _)| key.clone())
                        .collect()
                })
                .unwrap_or_default();
            r.load(list, mine);
            let (token, custom, labels, failed) = (r.token, r.custom, r.tags && !r.entries.is_empty(), r.failed);
            let icons = s
                .reaction
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .filter_map(|e| social::custom_id(&e.key))
                .filter(|id| !s.cache.contains_key(id))
                .take(100)
                .collect::<Vec<_>>();
            s.begin();
            s.waiting = false;
            if failed {
                s.message = "Не удалось получить список".into();
            }
            s.source = if s.query.is_empty() { Source::Recent } else { Source::Search };
            s.filter_reactions();
            (token, custom, labels, s.source, icons)
        };
        self.picker_layout_search();
        if !icons.is_empty() {
            self.reaction_icons(token, &icons);
        }
        if labels {
            if let Some((_, _, topic)) = self.saved_tag_scope() {
                self.send(json!({"@type":"getSavedMessagesTags","saved_messages_topic_id":topic,
                    "@extra":{"op":LABELS,"token":token}}));
            }
        }
        if custom {
            self.picker_load(source);
        }
        self.redraw();
    }

    fn reaction_icons(&self, token: u64, icons: &[i64]) {
        self.send(json!({"@type":"getCustomEmojiStickers",
            "custom_emoji_ids":icons.iter().map(i64::to_string).collect::<Vec<_>>(),
            "@extra":{"op":ICONS,"token":token}}));
    }

    pub(in crate::stickers) unsafe fn reaction_picker_event(&self, op: &str, v: &Value) -> bool {
        if !matches!(op, AVAILABLE | ICONS | LABELS) {
            return false;
        }
        let mut s = self.stickers.borrow_mut();
        let premium = s.premium;
        let Some(r) = s.reaction.as_mut() else { return true };
        let ex = &v["@extra"];
        if ex["token"].as_u64() != Some(r.token) {
            return true;
        }
        if !r.valid(self, premium) {
            drop(s);
            self.picker_close();
            return true;
        }
        match op {
            AVAILABLE => {
                if r.requested.is_none() || number(&ex["chat"]) != r.scope.chat || number(&ex["id"]) != r.message {
                    return true;
                }
                drop(s);
                self.reaction_list(v);
                return true;
            }
            ICONS if v["@type"] == "stickers" => {
                let found = v["stickers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(100)
                    .filter_map(Sticker::parse)
                    .filter(|st| {
                        st.custom != 0 && r.entries.iter().any(|e| social::custom_id(&e.key) == Some(st.custom))
                    })
                    .collect::<Vec<_>>();
                for sticker in found {
                    s.cache(sticker);
                }
            }
            LABELS if r.tags && v["@type"] == "savedMessagesTags" => {
                for tag in v["tags"].as_array().into_iter().flatten().take(512) {
                    let Some(key) = crate::saved_tags::tag_key(&tag["tag"]) else { continue };
                    if let Some(e) = r.entries.iter_mut().find(|e| e.key == key) {
                        e.label =
                            tag["label"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(24).collect();
                    }
                }
            }
            _ => return true,
        }
        if !s.query.is_empty() {
            s.filter_reactions();
        }
        drop(s);
        self.picker_refresh();
        true
    }

    pub(in crate::stickers) unsafe fn reaction_picker_tick(&self) {
        let s = self.stickers.borrow();
        if let Some(target) = s.reaction.as_ref() {
            if !target.valid(self, s.premium) {
                drop(s);
                self.picker_close();
            } else if target.requested.is_some_and(|t| t.elapsed() > Duration::from_secs(12)) {
                drop(s);
                self.reaction_list(&Value::Null);
            }
        }
    }

    pub(in crate::stickers) unsafe fn reaction_stars(&self) {
        let s = self.stickers.borrow();
        let Some(r) = s.reaction.as_ref().filter(|r| r.paid && r.valid(self, s.premium)) else { return };
        let (chat, id) = (r.scope.chat, r.message);
        drop(s);
        self.picker_close();
        self.paid_reaction(chat, id);
    }

    pub(in crate::stickers) unsafe fn reaction_choose(&self, key: &str) {
        let s = self.stickers.borrow();
        let Some(r) = s.reaction.as_ref() else { return };
        if !r.valid(self, s.premium) {
            drop(s);
            self.picker_close();
            return;
        }
        if key == social::PAID_KEY || r.requested.is_some() || self.busy.get() {
            return;
        }
        let (chat, id) = (r.scope.chat, r.message);
        let entry = r.entries.iter().find(|e| e.key == key);
        let mine = self
            .model
            .borrow()
            .row(id)
            .is_some_and(|row| row.data.reactions.iter().any(|(k, _, own)| *own && k == key));
        if mine != entry.is_some_and(|e| e.mine) {
            drop(s);
            self.request_reaction_list();
            return;
        }
        if !mine && !entry.is_some_and(|e| e.allowed) && !(r.custom && social::custom_id(key).is_some()) {
            return;
        }
        drop(s);
        self.picker_close();
        self.react_choice(chat, id, key);
    }

    pub(in crate::stickers) unsafe fn reaction_unknown(&self, key: &str) {
        let Some(icon) = social::custom_id(key) else {
            self.reaction_choose(key);
            return;
        };
        let token = self.stickers.borrow().reaction.as_ref().map(|r| r.token);
        if let Some(token) = token {
            self.reaction_icons(token, &[icon]);
        }
    }
}
