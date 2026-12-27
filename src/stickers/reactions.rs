//! A short-lived view of one message's available reactions. Display aliases
//! never replace the exact TDLib key used to add or remove a reaction.
use super::*;
use crate::{reaction_sync::Scope, social};
use std::sync::atomic::{AtomicU64, Ordering};

mod actions;
mod keyboard;
#[cfg(test)]
mod tests;

static NEXT: AtomicU64 = AtomicU64::new(1);

struct Entry {
    key: String,
    glyph: Option<usize>,
    label: String,
    mine: bool,
    allowed: bool,
}

pub(super) struct Reactions {
    scope: Scope,
    message: i64,
    token: u64,
    pub anchor: Option<(i32, i32)>,
    premium: bool,
    pub custom: bool,
    pub paid: bool,
    pub tags: bool,
    requested: Option<Instant>,
    failed: bool,
    premium_only: bool,
    entries: Vec<Entry>,
    recent: Vec<usize>,
    groups: [Vec<usize>; 9],
    other: Vec<usize>,
    filtered: Vec<usize>,
    pub focus: Option<(Section, usize)>,
}

fn glyph(key: &str) -> Option<usize> {
    if social::custom_id(key).is_some() {
        return None;
    }
    let entries = &catalog_index().entries;
    entries.iter().position(|v| v.emoji == key).or_else(|| {
        let short = key.trim_end_matches('\u{fe0f}');
        entries.iter().position(|v| v.emoji.trim_end_matches('\u{fe0f}') == short)
    })
}

fn current_message(m: &Model, chat: i64, id: i64) -> Option<&dialogs::Message> {
    if m.demo
        || m.bot
        || m.stream
        || !m.ready
        || m.me <= 0
        || id <= 0
        || m.current_id() != Some(chat)
        || crate::secret_data::is_secret(chat)
    {
        return None;
    }
    let msg = &m.row(id)?.data;
    let c = m.selected()?;
    (msg.chat_id == chat && !msg.pending && !msg.failed && !msg.restricted && !msg.local_deleted && c.forum.accept(msg))
        .then_some(msg)
}

impl Reactions {
    fn new(m: &Model, chat: i64, id: i64, anchor: Option<(i32, i32)>, premium: bool) -> Option<Self> {
        current_message(m, chat, id)?;
        Some(Self {
            scope: Scope { profile: m.profile.clone(), account: m.me, chat, topic: m.selected()?.forum.target() },
            message: id,
            anchor,
            premium,
            tags: chat == m.me,
            token: NEXT.fetch_add(1, Ordering::Relaxed),
            custom: false,
            paid: false,
            requested: None,
            failed: false,
            premium_only: false,
            entries: Vec::new(),
            recent: Vec::new(),
            groups: Default::default(),
            other: Vec::new(),
            filtered: Vec::new(),
            focus: None,
        })
    }

    pub fn valid(&self, a: &App, premium: bool) -> bool {
        if a.locked.get() || self.premium != premium {
            return false;
        }
        let Ok(m) = a.model.try_borrow() else { return false };
        self.scope.profile == m.profile
            && self.scope.account == m.me
            && current_message(&m, self.scope.chat, self.message).is_some()
            && m.selected().is_some_and(|c| c.forum.target() == self.scope.topic)
    }

    fn load(&mut self, response: &Value, mine: Vec<String>) {
        self.requested = None;
        self.entries.clear();
        self.recent.clear();
        self.other.clear();
        self.filtered.clear();
        self.focus = None;
        for g in &mut self.groups {
            g.clear();
        }
        self.failed = response["@type"] != "availableReactions";
        let available = !self.failed && response["unavailability_reason"].is_null();
        self.custom = available && self.premium && response["allow_custom_emoji"] == true;
        self.paid = available && !self.tags && social::paid_available(response);
        let keys = if available { social::all_candidates(response, self.premium) } else { Vec::new() };
        self.premium_only = available
            && !self.premium
            && keys.is_empty()
            && (response["allow_custom_emoji"] == true || !social::all_candidates(response, true).is_empty());

        // Preserve the server's top and recent order, even when the ordinary
        // composer has an unrelated recent history. Own choices stay removable.
        let recommendations = if available {
            social::all_candidates(
                &json!({"top_reactions":response["top_reactions"],
                "recent_reactions":response["recent_reactions"]}),
                self.premium,
            )
            .len()
        } else {
            0
        };
        let mut all = mine.clone();
        all.extend(keys.iter().filter(|key| !mine.contains(key)).cloned());
        let compact = all.len() <= 16;
        for key in all {
            if key == social::PAID_KEY || key.is_empty() || key.len() > 256 || key.chars().any(char::is_control) {
                continue;
            }
            let index = self.entries.len();
            let mine = mine.contains(&key);
            let glyph = glyph(&key);
            let order = keys.iter().position(|k| k == &key);
            if compact || mine || order.is_some_and(|i| i < recommendations.min(18)) {
                self.recent.push(index);
            }
            if !compact {
                let group = glyph.and_then(|i| CATEGORIES.get(i)).map(|&n| n as usize);
                if let Some(items) = group.and_then(|i| self.groups.get_mut(i)) {
                    items.push(index);
                } else {
                    self.other.push(index);
                }
            }
            self.entries.push(Entry { key, glyph, label: String::new(), mine, allowed: order.is_some() });
        }
    }

    fn search(&mut self, query: &str, cache: &HashMap<i64, Sticker>) {
        self.filtered.clear();
        self.focus = None;
        if query.is_empty() {
            return;
        }
        let query = query.to_lowercase();
        let catalog = catalog_index();
        for (i, entry) in self.entries.iter().enumerate() {
            let custom = social::custom_id(&entry.key).and_then(|id| cache.get(&id));
            let glyph =
                entry.glyph.or_else(|| custom.and_then(|s| glyph(&s.emoji))).and_then(|n| catalog.entries.get(n));
            let label = entry.label.to_lowercase();
            if query.split_whitespace().all(|word| {
                let word = word.trim_end_matches('\u{fe0f}');
                entry.key.contains(word)
                    || label.contains(word)
                    || glyph.is_some_and(|g| g.tags.contains(word) || g.emoji.contains(word))
            }) {
                self.filtered.push(i);
            }
        }
    }

    fn entry(&self, kind: Section, index: usize) -> Option<&Entry> {
        let group = match kind {
            Section::Recent => &self.recent,
            Section::Category(i) => self.groups.get(i)?,
            Section::ReactionOther => &self.other,
            Section::UnicodeSearch => &self.filtered,
            _ => return None,
        };
        self.entries.get(*group.get(index)?)
    }

    pub fn title(&self) -> &'static str {
        if self.tags {
            "Метки"
        } else {
            "Реакции"
        }
    }
    pub fn compact(&self) -> Option<usize> {
        (!self.custom && self.entries.len() <= 16).then_some(self.entries.len())
    }
    pub fn empty(&self, source: Source) -> &'static str {
        if self.failed {
            return "Не удалось получить список";
        }
        if self.requested.is_some() {
            return "Загрузка…";
        }
        if source == Source::Search {
            return "Ничего не найдено";
        }
        if matches!(source, Source::Pack(_)) {
            return "В наборе пока пусто";
        }
        if self.custom {
            return "Найди эмодзи через поиск";
        }
        if self.paid {
            return "Доступны только Stars";
        }
        if self.premium_only {
            return "Требуется Telegram Premium";
        }
        if self.tags {
            "Нет доступных меток"
        } else {
            "Реакции недоступны"
        }
    }
    pub fn has_packs(&self, s: &State) -> bool {
        self.custom && (!s.packs.is_empty() || matches!(s.source, Source::Pack(_)))
    }

    pub fn heading(&self, kind: Section) -> Option<&'static str> {
        match kind {
            Section::Recent if self.entries.len() <= 16 => Some("Доступные"),
            Section::Recent => Some("Частые и недавние"),
            Section::ReactionOther => Some("Другие эмодзи"),
            Section::UnicodeSearch => Some("Результаты поиска"),
            _ => None,
        }
    }

    pub fn sections(&self, mut add: impl FnMut(Section, usize, Grid), grid: Grid, s: &State) {
        if s.source == Source::Search {
            add(Section::UnicodeSearch, self.filtered.len(), grid);
            if self.custom {
                add(Section::Items, s.items.len() + usize::from(s.search_more), grid);
            }
        } else if matches!(s.source, Source::Pack(_)) {
            if self.custom {
                add(Section::Items, s.items.len(), grid);
            }
        } else {
            add(Section::Recent, self.recent.len(), grid);
            for (i, entries) in self.groups.iter().enumerate() {
                add(Section::Category(i), entries.len(), grid);
            }
            add(Section::ReactionOther, self.other.len(), grid);
            if self.custom {
                for (n, pack) in s.packs.iter().enumerate() {
                    add(Section::PackPreview(n), pack.samples.len() + 1, grid);
                }
            }
        }
    }

    pub fn strip(&self, s: &State, mut push: impl FnMut(Strip, &'static str)) {
        if s.source != Source::Recent {
            push(Strip::Recent, "\u{e72b}");
        }
        if !self.recent.is_empty() {
            push(Strip::Jump(Section::Recent), "\u{e823}");
        }
        for (i, entries) in self.groups.iter().enumerate() {
            if !entries.is_empty() {
                push(Strip::Jump(Section::Category(i)), CATEGORY_ICONS[i]);
            }
        }
        if !self.other.is_empty() {
            push(Strip::Jump(Section::ReactionOther), "\u{e899}");
        }
        if self.has_packs(s) && !s.packs.is_empty() {
            push(Strip::Jump(Section::PackPreview(0)), "\u{e8b7}");
        }
    }
}

impl State {
    fn reaction_entry(&self, kind: Section, index: usize) -> Option<&Entry> {
        self.reaction.as_ref()?.entry(kind, index)
    }
    pub(super) fn reaction_cell(&self, kind: Section, index: usize) -> Option<CellRef<'_>> {
        let e = self.reaction_entry(kind, index)?;
        if let Some(id) = social::custom_id(&e.key) {
            if let Some(st) = self.cache.get(&id) {
                return Some(CellRef::Sticker(st));
            }
        }
        if let Some(n) = e.glyph {
            return Some(CellRef::Emoji(catalog_index().entries[n].emoji));
        }
        Some(CellRef::Reaction(&e.key))
    }
    pub(super) fn reaction_key(&self, kind: Section, index: usize) -> Option<&str> {
        let entry = self.reaction_entry(kind, index)?;
        (entry.mine || social::custom_id(&entry.key).is_none()).then_some(entry.key.as_str())
    }
    pub(super) fn reaction_mine(&self, kind: Section, index: usize) -> bool {
        let Some(target) = self.reaction.as_ref() else { return false };
        if let Some(entry) = target.entry(kind, index) {
            return entry.mine;
        }
        let Some(CellRef::Sticker(st)) = self.cell_ref(kind, index) else { return false };
        target.entries.iter().any(|e| e.mine && social::custom_id(&e.key) == Some(st.custom))
    }
    pub(super) fn reaction_name(&self, kind: Section, i: usize) -> Option<String> {
        let r = self.reaction.as_ref()?;
        let entry = r.entry(kind, i);
        let label = match self.cell_ref(kind, i)? {
            CellRef::Sticker(st) => format!("Пользовательский эмодзи {}", st.emoji),
            CellRef::Reaction(key) if social::custom_id(key).is_some() => {
                if !entry.is_some_and(|e| e.mine) {
                    return Some("Загрузить эмодзи".into());
                }
                "Пользовательский эмодзи".to_string()
            }
            CellRef::Reaction(e) => e.to_string(),
            CellRef::Emoji(e) => e.to_string(),
            _ => return None,
        };
        let action = match (r.tags, self.reaction_mine(kind, i)) {
            (true, true) => "Снять метку",
            (true, false) => "Добавить метку",
            (false, true) => "Снять реакцию",
            (false, false) => "Поставить реакцию",
        };
        let tag = entry.map(|e| e.label.as_str()).filter(|s| !s.is_empty()).unwrap_or_default();
        Some(format!("{action} {label} {tag}").trim_end().to_owned())
    }
    pub(super) fn filter_reactions(&mut self) {
        if let Some(target) = self.reaction.as_mut() {
            target.search(&self.query, &self.cache);
        }
    }
}
