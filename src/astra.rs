//! MCP only deals with user-defined routes and the agent's own outgoing text.
use super::*;
use crate::profiles::Target;
use serde_json::{json, Value};

fn fail(reason: &str) -> Value {
    json!({"ok":false,"error":reason})
}

fn resolve(target: &str, items: &[Target], m: &Model) -> Option<(i64, bool)> {
    let key = target.trim().to_lowercase();
    let chat = match key.as_str() {
        "" => items.first()?.chat,
        "saved" if !m.bot && m.me > 0 => m.me,
        "current" => m.current_id()?,
        _ => items.iter().find(|t| t.alias.to_lowercase() == key)?.chat,
    };
    let confirm = key == "current" || !items.iter().any(|t| t.chat == chat);
    Some((chat, confirm))
}
impl App {
    pub unsafe fn astra_action(&self, action: usize) {
        if self.busy.get() {
            return;
        }
        let (me, ready, _bot, current) = {
            let m = self.model.borrow();
            (m.me, m.ready, m.bot, m.current_id())
        };
        if !ready || me == 0 {
            self.alert("Сначала войди в аккаунт или подключи бота. Затем открой нужный диалог и открой настройки «Астра и MCP» для уведомлений.");
            return;
        }
        let Some(p) = self.profile() else {
            return;
        };
        let mut list = self.targets.borrow().clone();
        if action == 4 {
            self.alert("Открой личный диалог с другим своим аккаунтом, канал или «Избранное» и добавь его в разделе «Астра и MCP». Укажи местное имя, например «Телефон». Галочка отмечает основной адресат.\n\nMCP может отправлять уведомления по сохранённому имени, пока Hadal открыт и выбран этот профиль. Разовая отправка в текущий чат требует подтверждения. Содержимое входящих сообщений в MCP не передаётся.");
            return;
        }
        self.busy.set(true);
        let change = (|| -> bool {
            if action == 1 || action == 2 {
                let Some(chat) = (if action == 1 { current } else { Some(me) }) else {
                    return false;
                };
                if action == 1 && !self.model.borrow().may_send(self.model.borrow().active) {
                    self.alert("В этот чат отправка недоступна.");
                    return false;
                }
                if list.iter().any(|t| t.chat == chat) {
                    self.alert(
                        "Этот чат уже есть в списке. Выбери его имя в разделе «Астра и MCP».",
                    );
                    return false;
                }
                let Some(alias)=modal::prompt(self.hwnd,"Адресат Астры","Короткое имя для MCP. Например, «Телефон». Оно будет видно агенту, название чата останется в Hadal.",false,48)else{return false;};
                let title = self.title_for(chat);
                let label = alias.trim();
                let what=format!("Профиль — {}\nДиалог — {title}\nID диалога — {chat}\nИмя для MCP — {label}\n\nРазрешить MCP отправлять сюда уведомления без дополнительного запроса? Проверь, что это твой адресат. В группе или канале текст смогут видеть другие участники.\n\nРазрешение можно убрать в разделе «Астра и MCP».",p.name);
                if !modal::confirm(self.hwnd, "Разрешение на уведомления", &what, "Разрешить")
                {
                    return false;
                }
                list.push(Target {
                    alias: label.into(),
                    chat,
                });
                true
            } else if action == 3 {
                if !modal::confirm(
                    self.hwnd,
                    "Отключить уведомления",
                    "Убрать все сохранённые адресаты этого профиля?",
                    "Отключить",
                ) {
                    return false;
                }
                list.clear();
                true
            } else if action >= 100 && action - 100 < list.len() {
                let idx = action - 100;
                let entry = &list[idx];
                let items = vec![
                    (201, "Сделать основным".into()),
                    (202, "Убрать разрешение…".into()),
                    (203, "Открыть диалог".into()),
                ];
                let g = self.geo.get();
                match popup::show(self.hwnd, &items, g.s(g.w - 360), g.s(125)) {
                    201 => {
                        let chosen = list.remove(idx);
                        list.insert(0, chosen);
                        true
                    }
                    202 => {
                        if modal::confirm(
                            self.hwnd,
                            "Убрать разрешение",
                            &format!(
                                "Прекратить отправку уведомлений по имени «{}»?",
                                entry.alias
                            ),
                            "Убрать",
                        ) {
                            list.remove(idx);
                            true
                        } else {
                            false
                        }
                    }
                    203 => {
                        let i = self.model.borrow().ids.get(&entry.chat).copied();
                        if let Some(i) = i {
                            self.close_settings();
                            self.select(i);
                        } else {
                            self.alert("Диалог пока не загружен. Обнови список чатов.");
                        }
                        false
                    }
                    _ => false,
                }
            } else {
                false
            }
        })();
        self.busy.set(false);
        if change && self.model.borrow().me == me && self.model.borrow().ready {
            match profiles::save_targets(&p, me, &list) {
                Ok(()) => {
                    self.targets.replace(list);
                    InvalidateRect(self.hwnd, null(), 0);
                }
                Err(e) => self.alert(&e),
            }
        }
    }
    fn title_for(&self, chat: i64) -> String {
        let m = self.model.borrow();
        if chat == m.me && !m.bot {
            return "Избранное".into();
        }
        m.ids
            .get(&chat)
            .map(|&i| {
                m.chats[i]
                    .name
                    .chars()
                    .filter(|c| {
                        !c.is_control()
                            && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
                    .collect()
            })
            .unwrap_or_else(|| "Чат Telegram".into())
    }
    pub unsafe fn ipc(&self) {
        let Some(msg) = self
            .endpoint
            .borrow()
            .as_ref()
            .and_then(|r| r.try_recv().ok())
        else {
            return;
        };
        if msg.expired() {
            return;
        }
        // This exact command is accepted only through the pre-existing named
        // pipe's same-logon, same-session and same-executable authentication.
        // It restores the main window, including its PIN screen; it never
        // unlocks or exposes messages, and is not a public MCP tool.
        if msg.value==serde_json::json!({"op":"activate_existing_window","version":1}){self.tray_restore();msg.respond(serde_json::json!({"activated":true}));return}
        let result = self.mcp_request(&msg);
        msg.respond(result);
    }
    unsafe fn mcp_request(&self, msg: &bridge::Pending) -> Value {
        if self.locked.get(){return fail("Hadal заблокирован. Разблокируй приложение.");}
        let v = &msg.value;
        let name = v["name"].as_str().unwrap_or("");
        let args = &v["arguments"];
        if !mcp::validate(name, args) {
            return fail("Некорректный запрос.");
        }
        let (me, ready, bot, current) = {
            let m = self.model.borrow();
            (m.me, m.ready, m.bot, m.current_id())
        };
        if name == "hadal_status" {
            return json!({"ok":true,"connected":ready && me>0 && self.model.borrow().connected,"authorized":ready && me>0,"bot":bot,"targets":self.targets.borrow().len(),"open_chat":current.is_some()});
        }
        if !ready || me == 0 {
            return fail("В Hadal нужно выбрать профиль Telegram и войти.");
        }
        if name == "hadal_list_targets" {
            let items = self.targets.borrow();
            return json!({"ok":true,"targets":items.iter().map(|t|&t.alias).collect::<Vec<_>>(),"default":items.first().map(|t|&t.alias),"can_use_saved":!bot,"can_request_current":current.is_some()});
        }
        if name == "hadal_notification_status" {
            return json!({"ok":true,"state":self.book.borrow().status(args["key"].as_str().unwrap_or("")).unwrap_or("unknown")});
        }
        if name != "hadal_notify" || self.busy.get() || IsWindowEnabled(self.hwnd) == 0 {
            return fail("Сейчас Hadal занят. Отправка не выполнена.");
        }
        let target = args["target"].as_str().unwrap_or("");
        let route = resolve(target, &self.targets.borrow(), &self.model.borrow());
        let Some((chat, ask)) = route else {
            return fail("Адресат не задан или недоступен. Настрой его в разделе «Астра и MCP».");
        };
        if let Some(idx) = self.model.borrow().ids.get(&chat) {
            if !self.model.borrow().may_send(*idx) {
                return fail("Отправка в этот диалог недоступна.");
            }
        } else if chat != me {
            return fail("Этот чат ещё не загружен. Открой его в Hadal перед отправкой.");
        }
        let body = args["text"].as_str().unwrap_or("");
        let key = args["key"].as_str();
        if let Some(state) = key.and_then(|k| self.book.borrow().status(k)) {
            return json!({"ok":!matches!(state,"failed"|"unknown"),"duplicate":true,"state":state});
        }
        let text = format!("Астра\n\n{body}");
        if ask {
            let prompt = format!(
                "Получатель — {}\nID — {chat}\n\n{text}",
                self.title_for(chat)
            );
            self.busy.set(true);
            let accepted =
                modal::confirm(self.hwnd, "Разовая отправка из MCP", &prompt, "Отправить");
            self.busy.set(false);
            if !accepted {
                return fail("Отправка отменена.");
            }
            let m = self.model.borrow();
            if !m.ready
                || m.me != me
                || (target.eq_ignore_ascii_case("current") && m.current_id() != Some(chat))
            {
                return fail("Чат или аккаунт изменился.");
            }
        }
        if msg.expired() {
            return fail("Время подтверждения истекло.");
        }
        match self.queue_message(chat,&text,key,false){
            Ok(())=>json!({"ok":true,"state":"queued"}),
            Err(_)=>fail("Не удалось поставить уведомление в очередь. Проверь доступность чата и ключ отправки.")
        }
    }
    pub fn queue_message(
        &self,
        chat: i64,
        body: &str,
        key: Option<&str>,
        manual: bool,
    ) -> Result<(), String> {
        if chat == 0
            || body.trim().is_empty()
            || body.encode_utf16().count() > self.text_limits().text
            || !self.model.borrow().ready
        {
            return Err("Отправка недоступна или превышен лимит текста.".into());
        }
        if !manual {
            let m=self.model.borrow();
            if m.ids.get(&chat).is_some_and(|i| m.chats[*i].real.as_ref().is_some_and(|d|d.kind=="channel") || crate::group_data::sender(&m.chats[*i].send_as).is_some_and(|(channel,id)| channel||id!=m.me)) {
                return Err("MCP не может отправлять от имени канала или другого профиля. Выбери личный профиль в чате.".into());
            }
        }
        let seq = self
            .book
            .borrow_mut()
            .allocate(chat, key, if manual { body } else { "" })?;
        let mut request = network::text_request(chat, body, seq);
        if manual {
            if !self.send_mode_valid(){self.book.borrow_mut().cancel(seq);return Err("Время отправки прошло.".into())}
            self.apply_send_mode(&mut request);
            let fmt = crate::rich::adjust(&self.ui.borrow().format, body);
            request["input_message_content"]["text"]["entities"] = fmt["entities"].clone();
            request["input_message_content"]["link_preview_options"] = crate::articles::preview_options(&fmt, false);
            self.book.borrow_mut().format(seq, fmt);
            self.bind_topic(&mut request);
            self.book.borrow_mut().set_topic(seq, self.current_topic());
            if let Some(id) = self.ui.borrow().reply {
                self.book.borrow_mut().reply(seq, id);
                self.bind_reply(&mut request, id);
            }
        }
        if !self.send(request) {
            self.book.borrow_mut().cancel(seq);
            return Err("Очередь Telegram недоступна.".into());
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn named_routes_not_arbitrary_ids() {
        let mut m = Model::login("me", false, 0);
        m.me = 9;
        let routes = vec![
            Target {
                alias: "Телефон".into(),
                chat: 42,
            },
            Target {
                alias: "канал".into(),
                chat: -333,
            },
        ];
        assert_eq!(resolve("ТЕЛЕФОН", &routes, &m), Some((42, false)));
        assert_eq!(resolve("канал", &routes, &m), Some((-333, false)));
        assert_eq!(resolve("", &routes, &m), Some((42, false)));
        assert_eq!(resolve("42", &routes, &m), None);
        assert_eq!(resolve("saved", &routes, &m), Some((9, true)));
        assert_eq!(resolve("current", &routes, &m), None);
        m.bot = true;
        assert_eq!(resolve("saved", &routes, &m), None);
    }
}
