//! Invitation choices stay local until the user confirms the complete list.
//! A retry is scoped to the failed IDs from a single TDLib response.
use super::*;
use std::collections::{HashMap, HashSet};

const CONFIRM: usize = 1;
const FIND: usize = 2;
const ALL: usize = 3;
const RESULTS: usize = 32;

fn ids_in_order(raw: &Value, me: i64) -> Vec<i64> {
    let mut seen = HashSet::new();
    raw.as_array()
        .into_iter()
        .flatten()
        .map(number)
        .filter(|&id| id > 0 && id != me && seen.insert(id))
        .collect()
}

struct Selection {
    results: Vec<i64>,
    chosen: Vec<i64>,
    required: bool,
    retry: bool,
}

impl Selection {
    fn new(ids: &Value, ex: &Value, me: i64, create: bool) -> Self {
        let results = ids_in_order(ids, me);
        let retry = ex["retry"] == true;
        let mut chosen = ids_in_order(&ex["selected"], me);
        if retry {
            chosen.retain(|id| results.contains(id));
        }
        Self {
            results,
            chosen,
            required: !create || number(&ex["mode"]) == 1,
            retry,
        }
    }

    fn ready(&self) -> bool {
        !self.required || !self.chosen.is_empty()
    }

    fn rows(
        &self,
        title: &str,
        query: &str,
        failed_search: bool,
        name: impl Fn(i64) -> String,
    ) -> Vec<popup::EditorRow> {
        let mut rows = Vec::with_capacity(self.results.len() + self.chosen.len() + 10);
        let mut push = |id, label: String, enabled, checked| {
            rows.push(popup::EditorRow {
                id,
                label,
                enabled,
                checked,
            })
        };
        if !title.is_empty() {
            push(4, title.to_owned(), false, false);
        }
        let done = if self.ready() {
            if self.chosen.is_empty() {
                "Продолжить без участников".to_owned()
            } else {
                format!("Продолжить · выбрано {}", self.chosen.len())
            }
        } else {
            "Выберите хотя бы одного участника".to_owned()
        };
        push(CONFIRM, done, self.ready(), false);
        if !self.retry {
            push(FIND, "Найти контакты…".into(), true, false);
            if !query.is_empty() || failed_search {
                push(ALL, "Все контакты".into(), true, false);
            }
        }
        let selected_base = RESULTS + self.results.len();
        if !self.chosen.is_empty() {
            push(0, String::new(), false, false);
            push(5, "Выбраны · нажмите, чтобы убрать".into(), false, false);
            for (i, &id) in self.chosen.iter().enumerate() {
                push(selected_base + i, name(id), true, true);
            }
        }
        push(0, String::new(), false, false);
        let caption = if self.retry {
            "Не добавлены".into()
        } else if failed_search {
            "Поиск недоступен · предыдущий список".into()
        } else if query.is_empty() {
            "Контакты".into()
        } else {
            format!("Поиск · {query}")
        };
        push(6, caption, false, false);
        if self.results.is_empty() {
            push(7, "Контакты не найдены".into(), false, false);
        }
        let selected: HashSet<_> = self.chosen.iter().copied().collect();
        for (i, &id) in self.results.iter().enumerate() {
            push(RESULTS + i, name(id), true, selected.contains(&id));
        }
        rows
    }

    /// The results do not move when the selected block changes. Return a
    /// logical row ID, so keyboard focus survives a change in menu height.
    fn toggle(&mut self, choice: usize) -> Option<usize> {
        let index = choice.checked_sub(RESULTS)?;
        if let Some(&id) = self.results.get(index) {
            if let Some(pos) = self.chosen.iter().position(|v| *v == id) {
                self.chosen.remove(pos);
            } else {
                self.chosen.push(id);
            }
            return Some(choice);
        }
        let pos = index - self.results.len();
        if pos >= self.chosen.len() {
            return None;
        }
        let id = self.chosen.remove(pos);
        self.results
            .iter()
            .position(|v| *v == id)
            .map(|i| RESULTS + i)
            .or_else(|| {
                (!self.chosen.is_empty())
                    .then(|| RESULTS + self.results.len() + pos.min(self.chosen.len() - 1))
            })
            .or(Some(FIND))
    }
}

struct Failure {
    id: i64,
    premium: bool,
    messages_restricted: bool,
}

impl Failure {
    fn reason(&self) -> &'static str {
        match (self.premium, self.messages_restricted) {
            (true, true) => "Для приглашения и личных сообщений нужен Premium",
            (true, false) => "Для приглашения нужен Premium",
            (false, true) => "Причина не указана. Для личных сообщений нужен Premium",
            (false, false) => "Telegram не указал причину",
        }
    }
}

/// A missing or malformed response must never be treated as success. Use
/// only IDs from the confirmed set, even if a response includes other users.
fn failed_invites(requested: &[i64], response: &Value) -> Option<Vec<Failure>> {
    if requested.is_empty() {
        return None;
    }
    let list = response["failed_to_add_members"].as_array()?;
    let mut by_user = HashMap::with_capacity(list.len());
    for r in list {
        let id = number(&r["user_id"]);
        if id <= 0 || !requested.contains(&id) {
            return None;
        }
        by_user.insert(id, r);
    }
    Some(
        requested
            .iter()
            .filter_map(|&id| {
                let r = by_user.remove(&id)?;
                Some(Failure {
                    id,
                    premium: r["premium_would_allow_invite"] == true,
                    messages_restricted: r["premium_required_to_send_messages"] == true,
                })
            })
            .collect(),
    )
}

impl App {
    pub(super) unsafe fn invite_menu(
        &self,
        rows: &[popup::EditorRow],
        focus: Option<usize>,
    ) -> usize {
        if self.busy.replace(true) {
            return 0;
        }
        let profile = self.profile();
        let chat = self.model.borrow().current_id();
        let g = self.geo.get();
        let choice = popup::editor_focused(
            self,
            rows,
            focus,
            g.s((g.side + 24).min(g.w - 130)),
            g.s(HEAD),
        );
        self.busy.set(self.locked.get());
        if self.locked.get()
            || self.profile() != profile
            || self.model.borrow().current_id() != chat
        {
            0
        } else {
            choice
        }
    }

    pub(super) unsafe fn choose_invites(&self, ids: &Value, ex: &Value, failed_search: bool) {
        let Some(me) = self.group_account() else {
            return;
        };
        let profile = self.profile();
        let current = self.model.borrow().current_id();
        let chat = number(&ex["chat"]);
        let create = ex["kind"] == "create_contacts";
        let valid = || {
            self.group_account() == Some(me)
                && self.profile() == profile
                && self.model.borrow().current_id() == current
                && (create || current == Some(chat))
        };
        let mut selection = Selection::new(ids, ex, me, create);
        let mut focus = if selection.results.is_empty() {
            Some(FIND)
        } else {
            Some(RESULTS)
        };
        let title = if create {
            ex["title"].as_str().unwrap_or("Группа").to_owned()
        } else {
            self.group_title(chat)
        };
        let query = ex["query"].as_str().unwrap_or_default();
        let name = |id| self.group_identity_title(false, id);
        while valid() {
            let rows = selection.rows(&title, query, failed_search, name);
            let choice = self.invite_menu(&rows, focus);
            if choice == 0 || !valid() {
                return;
            }
            match choice {
                FIND | ALL if !selection.retry => {
                    let query = if choice == ALL {
                        String::new()
                    } else {
                        let Some(q) = self.gprompt("Поиск контактов", "Имя или @username", 128)
                        else {
                            continue;
                        };
                        q
                    };
                    if !valid() {
                        return;
                    }
                    let mut extra = ex.clone();
                    extra["selected"] = json!(selection.chosen);
                    extra["previous_ids"] = json!(selection.results);
                    extra["query"] = json!(query);
                    if self.group_request(
                        json!({"@type":"searchContacts","query":query,"limit":100}),
                        if create {
                            "create_contacts"
                        } else {
                            "invite_contacts"
                        },
                        extra,
                    ) {
                        return;
                    }
                    self.alert("Поиск недоступен. Выбор сохранён.");
                }
                CONFIRM if selection.ready() => {
                    let chosen = &selection.chosen;
                    let names = if chosen.is_empty() {
                        "Без участников".into()
                    } else {
                        chosen
                            .iter()
                            .map(|&id| name(id))
                            .collect::<Vec<_>>()
                            .join("\n")
                    };
                    let mode = number(&ex["mode"]);
                    let (question, label, detail) = if create {
                        let visibility = match mode {
                            1 => "Закрытая группа".into(),
                            2 => "Закрытая супергруппа".into(),
                            3 => format!(
                                "Публичная супергруппа · @{}",
                                ex["username"].as_str().unwrap_or_default()
                            ),
                            _ => return,
                        };
                        (
                            "Создать группу?",
                            "Создать",
                            format!("{title}\n{visibility}\n\n{names}"),
                        )
                    } else {
                        (
                            "Пригласить участников?",
                            "Пригласить",
                            format!("{title}\n\n{names}"),
                        )
                    };
                    let confirmed = self.approve(question, &detail, label);
                    if !valid() {
                        return;
                    }
                    if !confirmed {
                        focus = Some(CONFIRM);
                        continue;
                    }
                    if !create {
                        self.send_invites(chat, &json!(chosen));
                    } else if mode == 1 {
                        if !self.group_request(json!({"@type":"createNewBasicGroupChat","user_ids":chosen,"title":title,"message_auto_delete_time":0}),
                            "created",json!({"members":chosen})){self.alert("Нет подключения. Группа не создана.");continue}
                    } else {
                        self.create_supergroup(json!({"title":title,"description":ex["description"],"username":ex["username"],"channel":false,"members":chosen}));
                    }
                    return;
                }
                _ => focus = selection.toggle(choice).or(focus),
            }
        }
    }

    pub(super) unsafe fn send_invites(&self, chat: i64, members: &Value) {
        if !self.group_request(
            json!({"@type":"addChatMembers","chat_id":chat,"user_ids":members}),
            "invited",
            json!({"chat":chat,"members":members}),
        ) {
            self.alert("Нет подключения. Приглашения не отправлены.");
        }
    }

    pub(super) unsafe fn invite_result(
        &self,
        chat: i64,
        requested: &Value,
        result: &Value,
        created: bool,
    ) {
        let Some(me) = self.group_account() else {
            return;
        };
        let requested = ids_in_order(requested, me);
        let Some(failed) = failed_invites(&requested, result) else {
            self.alert(
                "Telegram не подтвердил результат приглашения. Проверьте список участников.",
            );
            return;
        };
        if failed.is_empty() {
            if !created {
                self.alert("Участники добавлены.");
            }
            return;
        }
        let mut detail = if created {
            "Группа создана.\n".to_owned()
        } else {
            format!("{}\n", self.group_title(chat))
        };
        detail.push_str(&format!(
            "Добавлено {} из {}. Не добавлены\n",
            requested.len() - failed.len(),
            requested.len()
        ));
        let mut retry = Vec::with_capacity(failed.len());
        for f in &failed {
            detail.push_str(&format!(
                "\n{} — {}",
                self.group_identity_title(false, f.id),
                f.reason()
            ));
            if !f.premium {
                retry.push(f.id);
            }
        }
        let profile = self.profile();
        let current = || {
            self.group_account() == Some(me)
                && self.profile() == profile
                && self.model.borrow().current_id() == Some(chat)
        };
        if retry.is_empty() || !current() {
            self.alert(&detail);
            return;
        }
        detail.push_str(
            "\n\nМожно заново выбрать тех, кого не удалось добавить без требования Premium.",
        );
        if self.approve("Результат приглашения", &detail, "Выбрать снова") && current()
        {
            if !self.group_request(json!({"@type":"getChatMember","chat_id":chat,"member_id":{"@type":"messageSenderUser","user_id":me}}),
                "invite_retry_rights",json!({"chat":chat,"retry":true,"failed":retry})){
                self.alert("Не удалось проверить права. Приглашения не отправлены.");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn required_invites_and_group_title_survive_search_and_empty_selection() {
        let mut ex = json!({"mode":1,"title":"Комната","description":"Описание"});
        let mut first = Selection::new(&json!([19, 3, 7, 3, 0, 9]), &ex, 9, true);
        assert_eq!(first.results, [19, 3, 7]);
        for required in [true, false] {
            let s = Selection::new(&json!([]), &ex, 9, required);
            assert!(!s.ready());
            let rows = s.rows("Комната", "", false, |id| id.to_string());
            assert!(rows.iter().any(|r| r.id == CONFIRM && !r.enabled));
            assert_eq!(rows[0].label, "Комната");
        }
        assert_eq!(first.toggle(RESULTS), Some(RESULTS));
        first.toggle(RESULTS + 1);
        ex["selected"] = json!(first.chosen);
        let mut next = Selection::new(&json!([8, 3, 5]), &ex, 9, true);
        assert_eq!(next.toggle(RESULTS + 2), Some(RESULTS + 2));
        assert_eq!(next.chosen, [19, 3, 5]);
        let rows = next.rows("Комната", "Имя", false, |id| id.to_string());
        assert!(rows.iter().any(|r| r.id == RESULTS + 1 && r.checked));
        assert!(rows.iter().any(|r| r.label == "19" && r.checked));
        assert!(rows.iter().any(|r| r.id == CONFIRM && r.enabled));
        assert!(Selection::new(&json!([]), &json!({"mode":2}), 9, true).ready());
    }
    #[test]
    fn only_explicitly_failed_users_can_be_reselected() {
        let requested = [19, 3, 5];
        let result = json!({"failed_to_add_members":[{"user_id":3,"premium_required_to_send_messages":true}]});
        let failures = failed_invites(&requested, &result).unwrap();
        assert_eq!(failures.len(), 1);
        assert!(failures[0].reason().contains("личных сообщений"));
        let ids = failures.iter().map(|f| f.id).collect::<Vec<_>>();
        let mut s = Selection::new(
            &json!(ids),
            &json!({"selected":requested,"retry":true}),
            9,
            false,
        );
        assert_eq!(s.chosen, [3]);
        assert_eq!(s.results, [3]);
        assert!(s.toggle(RESULTS).is_some());
        assert!(!s.ready());
        assert!(failed_invites(&requested, &json!({})).is_none());
        assert!(failed_invites(
            &requested,
            &json!({"failed_to_add_members":[{"user_id":7}]})
        )
        .is_none());
        let premium =
            json!({"failed_to_add_members":[{"user_id":5,"premium_would_allow_invite":true}]});
        assert!(failed_invites(&requested, &premium).unwrap()[0].premium);
    }
}
