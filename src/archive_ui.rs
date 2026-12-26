//! Only open the journal on an explicit request. Filtering never fetches history.
use super::*;
use unicode_segmentation::UnicodeSegmentation;

const PAGE: usize = 18;
const ROW: usize = 100;
type Date = (u16, u16, u16);

#[derive(Clone, Copy, Default)]
enum Kind {
    #[default]
    Both,
    Deleted,
    Edited,
}
impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Both => "Все события",
            Self::Deleted => "Удаления",
            Self::Edited => "Правки",
        }
    }
}

#[derive(Default)]
struct Filter {
    chat: Option<i64>,
    kind: Kind,
    day: Option<Date>,
}

impl Filter {
    fn matches(&self, rec: &Record) -> bool {
        self.chat.is_none_or(|id| rec.key.0 == id)
            && match self.kind {
                Kind::Both => rec.delete || rec.edit,
                Kind::Deleted => rec.delete,
                Kind::Edited => rec.edit,
            }
            && self.day.is_none_or(|d| live::day(rec.event_at) == Some(d))
    }
}

fn label(name: &str, limit: usize) -> String {
    let name = crate::notice_data::safe_text(name, 128);
    let mut parts = name.graphemes(true);
    let mut s = parts.by_ref().take(limit).collect::<String>();
    if parts.next().is_some() {
        s.push('…');
    }
    s
}

fn chat_title(m: &Model, id: i64) -> String {
    m.ids
        .get(&id)
        .and_then(|i| m.chats.get(*i))
        .map(|c| label(&c.name, 38))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Чат {id}"))
}

fn event_title(m: &Model, rec: &Record) -> String {
    let chat = rec.key.0;
    let topic = live::number(&rec.topic["forum_topic_id"]);
    let topic = if topic > 0 {
        let name = m
            .ids
            .get(&chat)
            .and_then(|i| m.chats.get(*i))
            .and_then(|c| c.forum.topics.iter().find(|t| i64::from(t.id) == topic))
            .map(|t| label(&t.name, 16))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("Тема {topic}"));
        format!("{name} · ")
    } else {
        String::new()
    };
    let kind = if rec.delete {
        "Удалено"
    } else {
        "Правка"
    };
    let time = if rec.event_at > 0 {
        date_ui::local_date_time(rec.event_at)
    } else {
        "Без даты".into()
    };
    format!(
        "{time} · {kind} · {topic}{}",
        label(&chat_title(m, chat), 22)
    )
}

impl App {
    fn journal_available(&self, profile: &profiles::Profile) -> bool {
        let m = self.model.borrow();
        let r = self.resume.borrow();
        !self.locked.get()
            && m.ready
            && !m.bot
            && !m.stream
            && !r.aux_blocked
            && r.loaded
            && self.profile().as_ref() == Some(profile)
    }

    unsafe fn journal_menu(&self, items: &[(usize, String)], danger: &[usize]) -> usize {
        let g = self.geo.get();
        let was = self.busy.replace(true);
        let id = popup::show_danger(self.hwnd, items, danger, g.s(g.side + 26), g.s(HEAD + 8));
        self.busy.set(was || self.locked.get());
        id
    }

    // Render one page. Only the displayed records stay alive across a popup.
    unsafe fn dev_journal(&self, profile: &profiles::Profile) {
        self.dev_archive_verify();
        let mut page = 0usize;
        let mut filter = Filter::default();
        loop {
            if !self.journal_available(profile) {
                return;
            }
            let (mut items, records) = {
                let m = self.model.borrow();
                let r = self.resume.borrow();
                let s = &r.dev_archive;
                if filter.chat.is_some_and(|id| !s.policy.allowed(id)) {
                    filter.chat = None;
                    page = 0;
                }
                let now = date_ui::now();
                let safe = |rec: &&Arc<Record>| {
                    s.policy.allowed(rec.key.0)
                        && s.scope.includes(rec.key.0)
                        && s.scope.retained(rec.retained_at, now)
                        && filter.matches(rec)
                };
                let mut records = s
                    .rows
                    .iter()
                    .rev()
                    .filter(safe)
                    .skip(page * PAGE)
                    .take(PAGE + 1)
                    .cloned()
                    .collect::<Vec<_>>();
                let more = records.len() > PAGE;
                records.truncate(PAGE);
                if records.is_empty() && page > 0 {
                    page -= 1;
                    continue;
                }
                let chat = filter
                    .chat
                    .map_or_else(|| "Все чаты".into(), |id| chat_title(&m, id));
                let day = filter
                    .day
                    .map(|(y, m, d)| format!("{d:02}.{m:02}.{y}"))
                    .unwrap_or_else(|| "Любая дата".into());
                let mut rows = vec![
                    (3, format!("Чат · {chat}")),
                    (4, format!("Тип · {}", filter.kind.title())),
                    (5, format!("Дата · {day}")),
                ];
                if filter.day.is_some()
                    || filter.chat.is_some()
                    || !matches!(filter.kind, Kind::Both)
                {
                    rows.push((6, "Сбросить фильтры".into()));
                }
                if page > 0 {
                    rows.push((1, "← Новее".into()));
                }
                rows.extend(
                    records
                        .iter()
                        .enumerate()
                        .map(|(i, rec)| (ROW + i, event_title(&m, rec))),
                );
                if more {
                    rows.push((2, "Старее →".into()));
                }
                (rows, records)
            };
            if records.is_empty() {
                items.push((7, "Нет доступных событий · Обновить".into()));
            }
            let pick = self.journal_menu(&items, &[]);
            if !self.journal_available(profile) {
                return;
            }
            match pick {
                0 => return,
                1 => page = page.saturating_sub(1),
                2 => page += 1,
                3 => {
                    if let Some(ids) = self.journal_chats(profile, Choose::Filter) {
                        filter.chat = ids.first().copied();
                        page = 0;
                    }
                }
                4 => {
                    let kinds = [Kind::Both, Kind::Deleted, Kind::Edited];
                    let items = kinds
                        .iter()
                        .enumerate()
                        .map(|(i, k)| (ROW + i, k.title().into()))
                        .collect::<Vec<_>>();
                    if let Some(kind) = self
                        .journal_menu(&items, &[])
                        .checked_sub(ROW)
                        .and_then(|i| kinds.get(i))
                    {
                        filter.kind = *kind;
                        page = 0;
                    }
                }
                5 => {
                    let Some(initial) = filter.day.or_else(|| live::day(date_ui::now())) else {
                        continue;
                    };
                    let was = self.busy.replace(true);
                    let day = date_ui::choose_history(self.hwnd, initial)
                        .and_then(|ts| live::day(ts.into()));
                    self.busy.set(was || self.locked.get());
                    if day.is_some() {
                        filter.day = day;
                        page = 0;
                    }
                }
                6 => {
                    filter = Filter::default();
                    page = 0;
                }
                7 => self.dev_archive_verify(),
                _ => {
                    let Some(rec) = pick.checked_sub(ROW).and_then(|i| records.get(i)) else {
                        continue;
                    };
                    let guard = || {
                        self.journal_available(profile)
                            && self.resume.borrow().dev_archive.contains_record(rec)
                    };
                    if !guard() {
                        continue;
                    }
                    let v = rec.value();
                    let title = event_title(&self.model.borrow(), rec);
                    let text = Self::archive_preview_text(&v);
                    let sender = live::number(&v["sender"]);
                    let previous = crate::rich_semantics::masked(&text, &v["format"]);
                    let mut text =
                        crate::preview_privacy::redact(rec.key.0, sender, &previous, &previous)
                            .to_owned();
                    if let Some(after) = v["new"].as_str().filter(|s| !s.is_empty()) {
                        let masked = crate::rich_semantics::masked(after, &v["new_format"]);
                        let next =
                            crate::preview_privacy::redact(rec.key.0, sender, &masked, &masked);
                        text.push_str("\n\n→ ");
                        text.push_str(&next);
                    }
                    let fmt = json!({"text":text,"entities":[]});
                    let was = self.busy.replace(true);
                    modal::rich_preview(
                        self.hwnd,
                        &title,
                        &text,
                        &fmt,
                        Self::archive_preview_image(&v),
                        Self::archive_preview_fallback(&v),
                        &guard,
                    );
                    self.busy.set(was || self.locked.get());
                }
            }
        }
    }

    unsafe fn journal_chats(
        &self,
        profile: &profiles::Profile,
        mode: Choose,
    ) -> Option<BTreeSet<i64>> {
        let mut selected = self
            .resume
            .borrow()
            .dev_archive
            .scope
            .selected
            .clone()
            .unwrap_or_default();
        let mut page = 0usize;
        let mut query = String::new();
        loop {
            if !self.journal_available(profile) {
                return None;
            }
            let mut list = {
                let m = self.model.borrow();
                let r = self.resume.borrow();
                let s = &r.dev_archive;
                let active = m.current_id();
                let ids = match mode {
                    Choose::Filter => s.row_chats.keys().copied().collect::<BTreeSet<_>>(),
                    Choose::Clean => s
                        .row_chats
                        .keys()
                        .copied()
                        .chain(s.observed.keys().map(|k| k.0))
                        .collect(),
                    Choose::Select => m
                        .ids
                        .keys()
                        .copied()
                        .chain(selected.iter().copied())
                        .collect(),
                };
                ids.into_iter()
                    .filter(|id| s.policy.allowed(*id))
                    .filter_map(|id| {
                        let name = chat_title(&m, id);
                        if !query.is_empty() && !name.to_lowercase().contains(&query) {
                            return None;
                        }
                        Some((Some(id) != active, name, id))
                    })
                    .collect::<Vec<_>>()
            };
            list.sort_unstable();
            page = page.min(list.len().saturating_sub(1) / PAGE);
            let mut items = Vec::new();
            if mode == Choose::Filter {
                items.push((3, "Все чаты".into()));
            }
            if mode == Choose::Select {
                items.push((4, format!("Применить · выбрано {}", selected.len())));
                if !selected.is_empty() {
                    items.push((5, "Снять все отметки".into()));
                }
            }
            items.push((
                6,
                if query.is_empty() {
                    "Найти чат…".into()
                } else {
                    format!("Сбросить поиск · {}", label(&query, 30))
                },
            ));
            if page > 0 {
                items.push((1, "← Назад".into()));
            }
            for (i, (other, name, id)) in list.iter().enumerate().skip(page * PAGE).take(PAGE) {
                let mark = if mode != Choose::Select {
                    ""
                } else if selected.contains(id) {
                    "✓ "
                } else {
                    "○ "
                };
                let active = if *other { "" } else { " · текущий" };
                items.push((ROW + i, format!("{mark}{name}{active}")));
            }
            if list.is_empty() {
                items.push((7, "Нет доступных чатов · Обновить".into()));
            }
            if (page + 1) * PAGE < list.len() {
                items.push((2, "Далее →".into()));
            }
            let pick = self.journal_menu(&items, &[]);
            if !self.journal_available(profile) {
                return None;
            }
            match pick {
                0 => return None,
                1 => page = page.saturating_sub(1),
                2 => page += 1,
                3 => return Some(BTreeSet::new()),
                4 => return Some(selected),
                5 => selected.clear(),
                6 => {
                    if query.is_empty() {
                        let was = self.busy.replace(true);
                        let q = modal::prompt(
                            self.hwnd,
                            "Поиск по названию",
                            "Только доступные чаты текущего профиля.",
                            false,
                            128,
                        );
                        self.busy.set(was || self.locked.get());
                        if let Some(q) = q {
                            query = q.trim().to_lowercase();
                        }
                    } else {
                        query.clear();
                    }
                    page = 0;
                }
                7 => self.dev_archive_verify(),
                _ => {
                    let &(_, _, id) = list.get(pick.checked_sub(ROW)?)?;
                    if !self.resume.borrow().dev_archive.policy.allowed(id) {
                        continue;
                    }
                    if mode != Choose::Select {
                        return Some(BTreeSet::from([id]));
                    }
                    if !selected.remove(&id) {
                        if selected.len() >= retention::MAX_CHATS {
                            self.alert("Достигнут лимит в 1024 чата.");
                            continue;
                        }
                        selected.insert(id);
                    }
                }
            }
        }
    }

    pub unsafe fn dev_settings(&self) {
        let Some(profile) = self.profile() else {
            return;
        };
        if !self.journal_available(&profile) {
            self.alert("Локальная диагностика доступна после загрузки личного профиля с выключенным стрим-режимом.");
            return;
        }
        self.dev_archive_verify();
        while self.journal_available(&profile) {
            let (deleted, edited, mut scope, count) = {
                let r = self.resume.borrow();
                let s = &r.dev_archive;
                (
                    s.deleted,
                    s.edited,
                    s.scope.clone(),
                    s.rows
                        .iter()
                        .filter(|rec| s.policy.allowed(rec.key.0))
                        .count(),
                )
            };
            let mark = |on| if on { "✓" } else { "○" };
            let items = vec![
                (1, format!("{}  Удалённые сообщения", mark(deleted))),
                (2, format!("{}  Предыдущие версии", mark(edited))),
                (7, format!("Охват · {}", scope.caption())),
                (8, format!("Хранение · {}", scope.duration())),
                (3, format!("Открыть журнал · {count}")),
                (4, "Остановить сбор".into()),
                (6, "Предпросмотр бота…".into()),
                (9, "Очистить один чат…".into()),
                (5, "Очистить весь журнал…".into()),
            ];
            let choice = self.journal_menu(&items, &[5, 9]);
            if !self.journal_available(&profile) {
                return;
            }
            let mut clear = None;
            let mut seed = false;
            match choice {
                1|2=>{
                    if (choice==1&&!deleted)||(choice==2&&!edited) {
                        let hint=format!("{}\nХранение · {}\nТолько полученные сообщения с согласия участников. Секретные, защищённые и исчезающие сообщения исключены. Локально сохраняются до 8192 событий и 16384 исходных сообщений, по 48 МиБ на каждую группу, включая фото до 8 МиБ. Журнал зашифрован и остаётся на этом компьютере.",scope.caption(),scope.duration());
                        if !self.approve("Включить локальную диагностику?",&hint,"Включить"){continue}
                        seed=true;
                    }
                }
                3=>{self.dev_journal(&profile);continue}
                4=>{}
                5=>if !self.approve("Очистить весь журнал?","Будут удалены локальные версии, вложения и исходные снимки во всех чатах этого профиля. Отменить удаление нельзя.","Очистить"){continue},
                6=>{self.bot_fixture_preview();return}
                7=>{
                    let options=vec![(1,"Только выбранные чаты…".into()),(2,"Все доступные чаты".into())];
                    let selected=match self.journal_menu(&options,&[]) {
                        1=>match self.journal_chats(&profile,Choose::Select){Some(ids)=>Some(ids),None=>continue},
                        2=>None,
                        _=>continue,
                    };
                    if selected==scope.selected {continue}
                    scope.selected=selected;
                    let hint=format!("{}\nЛокальные записи и вложения за пределами нового списка будут безвозвратно удалены. Для новых чатов будут действовать текущие параметры диагностики.",scope.caption());
                    if !self.journal_available(&profile)||!self.approve("Изменить список чатов?",&hint,"Применить"){continue}
                    seed=true;
                }
                8=>{
                    let choices=[1,7,30,90,365,0];
                    let items=choices.iter().enumerate().map(|(i,&days)|(ROW+i,Scope{days,..Default::default()}.duration())).collect::<Vec<_>>();
                    let Some(&days)=self.journal_menu(&items,&[]).checked_sub(ROW).and_then(|i|choices.get(i)) else{continue};
                    if !self.journal_available(&profile)||scope.days==days{continue}
                    scope.days=days;
                    let hint=format!("{}. Отсчёт ведётся с момента локального сохранения. Записи старше этого срока будут удалены без восстановления.",scope.duration());
                    if !self.approve("Изменить срок хранения?",&hint,"Применить"){continue}
                }
                9=>{
                    let Some(id)=self.journal_chats(&profile,Choose::Clean).and_then(|ids|ids.first().copied()) else {continue};
                    let name=chat_title(&self.model.borrow(),id);
                    if !self.approve("Очистить журнал чата?",&format!("«{name}»\nЛокальные версии и вложения этого чата будут удалены без восстановления. Настройки сбора сохранятся."),"Очистить"){continue}
                    clear=Some(id);
                }
                _=>return,
            }
            if !self.journal_available(&profile) {
                return;
            }
            {
                let mut r = self.resume.borrow_mut();
                let s = &mut r.dev_archive;
                match choice {
                    1 => s.deleted = !deleted,
                    2 => s.edited = !edited,
                    4 => {
                        s.deleted = false;
                        s.edited = false;
                    }
                    5 => {
                        s.rows.clear();
                        s.rebuild_rows();
                        s.changed_rows();
                        s.clear_observed();
                    }
                    7 | 8 | 9 => {
                        if clear.is_some_and(|id| !s.policy.allowed(id)) {
                            continue;
                        }
                        s.scope = scope;
                        s.reconcile(clear, date_ui::now());
                    }
                    _ => return,
                }
                if !s.deleted && !s.edited {
                    s.clear_observed();
                } else if seed {
                    let m = self.model.borrow();
                    for c in &m.chats {
                        for line in &c.recent {
                            let key = (line.data.chat_id, line.data.id);
                            if s.policy.allowed(key.0) && !s.observed.contains_key(&key) {
                                if let Some(row) = self.archive_snapshot(&line.data, None, s) {
                                    s.observe(key, row);
                                    self.archive_image_jobs(s, &line.data);
                                }
                            }
                        }
                    }
                }
                s.dirty = true;
                s.urgent = true;
                if matches!(choice, 5 | 7 | 8 | 9) {
                    self.files.borrow_mut().pictures.clear_archive();
                    r.aux_critical = true;
                }
            }
            if let Err(e) = self.persist_aux_durable() {
                self.alert(&e);
                return;
            }
            self.redraw();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choose {
    Filter,
    Select,
    Clean,
}

#[test]
fn filter_combines_local_day_kind_and_chat() {
    let now = date_ui::now();
    let record = Record::new(
        json!({"chat":31,"id":22,"topic":{"forum_topic_id":17},"kind":"edit",
        "date":now-200_000,"edit_date":now,"previous":"До","new":"После"}),
        (31, 22),
    );
    let mut f = Filter {
        chat: Some(31),
        kind: Kind::Edited,
        day: live::day(now),
    };
    assert!(f.matches(&record));
    f.kind = Kind::Deleted;
    assert!(!f.matches(&record));
    f.kind = Kind::Both;
    f.chat = Some(33);
    assert!(!f.matches(&record));
    f.chat = None;
    f.day = live::day(now - 200_000);
    assert!(!f.matches(&record));
    assert!(event_title(&Model::login("Тест", false, 0), &record).contains("Тема 17"));
}
