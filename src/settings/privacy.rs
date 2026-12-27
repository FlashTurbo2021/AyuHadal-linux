//! Mask strings before creating any rows. Search, tooltips and accessibility
//! then have no unmasked fallback. Revocation never requires disclosure.
use super::*;

impl App {
    pub(crate) fn mcp_route_caption(&self, g: &crate::mcp_scope::Route) -> String {
        let left = g.until.saturating_sub(crate::date_ui::now());
        let end = crate::date_ui::local_date_time(g.until);
        let status = match left {
            ..=0 => format!("Срок истёк {end}"),
            1..=86400 => format!("Истекает в течение суток · {end}"),
            _ => format!("До {end}"),
        };
        if self.model.borrow().stream {
            return status;
        }
        let topic = if g.topic == 0 {
            "Без темы".into()
        } else if g.topic_name.is_empty() {
            format!("Тема №{}", g.topic)
        } else {
            format!("{} · №{}", g.topic_name, g.topic)
        };
        let mode = if g.reply {
            "Ответы включены"
        } else {
            "Уведомления"
        };
        format!(
            "{} · {} · {topic} · {mode} · {status}",
            g.integration, g.chat_name
        )
    }

    pub(super) fn astra_settings_rows(&self, m: &Model, rows: &mut Vec<Item>) {
        if !m.ready {
            rows.push(row(
                501,
                "\u{e77b}",
                "Выбрать аккаунт",
                "Подключи профиль для настройки доступа MCP",
            ));
            return;
        }
        let scope = self.mcp_scope.borrow();
        let Some(store) = &scope.store else {
            let reason = if scope.error.is_some() {
                "Сбой сохранения журнала. Проверь свободное место и доступ к папке профиля"
            } else if m.demo {
                "В деморежиме нет журнала разрешений. Для работы с MCP выбери аккаунт Telegram"
            } else {
                "Не удалось прочитать или проверить локальный журнал. Проверь доступ к папке профиля в этой учётной записи Windows"
            };
            rows.push(row(0, "\u{e946}", "Журнал MCP недоступен", reason));
            if m.demo {
                rows.push(row(
                    501,
                    "\u{e77b}",
                    "Выбрать аккаунт",
                    "Личные аккаунты и боты этого устройства",
                ));
            } else {
                rows.push(row(609,"\u{e72c}","Проверить журнал ещё раз","Отправка заблокирована до успешной проверки. Существующие разрешения и записи сохраняются"));
                rows.push(row(0,"\u{e72e}","Восстановление доступа","Если журнал повреждён, сохрани его и обратись в поддержку. Удаление журнала может привести к повторной отправке"));
            }
            rows.push(row(
                604,
                "\u{e946}",
                "Справка по MCP",
                "Ключи интеграций, маршруты и ограничения",
            ));
            return;
        };
        if !m.stream {
            let chat = m.selected().filter(|_| m.may_send(m.active));
            if chat.is_some() || !m.bot {
                sections::heading(rows, "Доступ к чатам");
            }
            if let Some(chat) = chat {
                rows.push(row(
                    601,
                    "\u{e710}",
                    "Разрешить доступ к чату или теме",
                    &chat.name,
                ));
            }
            if !m.bot {
                rows.push(row(
                    602,
                    "\u{e734}",
                    "Разрешить доступ к Избранному",
                    "Отдельный ключ и точный маршрут",
                ));
            }
        } else {
            rows.push(row(
                0,
                "\u{e72e}",
                "Названия скрыты в режиме стрима",
                "Можно отозвать любое разрешение, не показывая получателя",
            ));
        }
        if !store.grants.is_empty() {
            sections::heading(rows, "Разрешения");
        }
        for (i, g) in store.grants.iter().enumerate() {
            if m.stream {
                let status = self.mcp_route_caption(g);
                rows.push(row(
                    700 + i,
                    "\u{e72e}",
                    &format!("Разрешение {}", i + 1),
                    &format!("{status} · отозвать доступ"),
                ));
            } else {
                rows.push(row(
                    700 + i,
                    "\u{e715}",
                    &g.alias,
                    &self.mcp_route_caption(g),
                ));
            }
        }
        if !store.grants.is_empty() {
            rows.push(row(
                603,
                "\u{e7ba}",
                "Отозвать все разрешения MCP",
                "Ключи отправок останутся в журнале",
            ));
        }
        sections::heading(
            rows,
            if m.stream {
                "Помощь"
            } else {
                "Журнал и инструменты"
            },
        );
        rows.push(row(
            604,
            "\u{e946}",
            "Справка по MCP",
            "Ключи интеграций, маршруты и ограничения",
        ));
        if !m.stream {
            rows.push(row(
                605,
                "\u{e81c}",
                "Журнал уведомлений",
                "Статус и маршруты без текста сообщений",
            ));
            rows.push(row(
                606,
                "\u{e713}",
                "Рабочие контексты и уведомления",
                "События, папки задач и помощь с текстом",
            ));
            rows.push(row(
                607,
                "\u{e8d2}",
                "Освободить истёкшие разрешения",
                "Ключи уведомлений остаются в журнале",
            ));
            rows.push(row(
                608,
                "\u{e8bd}",
                "Результат помощи с текстом",
                "Добавить в черновик после подтверждения",
            ));
        }
    }

    pub(super) unsafe fn settings_privacy_permits(&self, id: usize) -> bool {
        if !self.model.borrow().stream {
            return true;
        }
        match id {
            700..=731 => {
                self.masked_revoke(id - 700);
                false
            }
            601 | 602 | 605..=608 | 109..=120 => false,
            101 | 102 | 107 | 108 | 1000.. => {
                let profile = self.profile();
                let target = self
                    .panel
                    .list
                    .borrow()
                    .get(id.saturating_sub(1000))
                    .cloned();
                self.approve("Показать данные аккаунта?",
                    "В настройках включена маска. При продолжении могут стать видны имена и сведения профиля.",
                    "Продолжить")
                    &&self.profile()==profile&&self.panel.tab.get()==ACCOUNTS
                    &&(id<1000||target.as_ref()==self.panel.list.borrow().get(id-1000))
            }
            _ => true,
        }
    }

    unsafe fn masked_revoke(&self, index: usize) {
        let Some((profile, me)) = self.mcp_ready() else {
            self.alert("Дождись завершения записи журнала и повтори отзыв.");
            return;
        };
        let route = self
            .mcp_scope
            .borrow()
            .store
            .as_ref()
            .and_then(|s| s.grants.get(index))
            .cloned();
        let Some(route) = route else { return };
        if !self.approve_danger(
            &format!("Отозвать разрешение {}?", index + 1),
            "Новые запросы по этому ключу будут отклонены. История отправок останется в журнале.",
            "Отозвать",
        ) {
            return;
        }
        if self.mcp_ready().as_ref() != Some(&(profile.clone(), me)) || !self.model.borrow().stream
        {
            return;
        }
        let store = self.mcp_scope.borrow().store.clone();
        let Some(mut store) = store else { return };
        if store.grants.get(index) != Some(&route) {
            self.alert("Список разрешений изменился. Выбери разрешение заново.");
            return;
        }
        store.revoke(&route.handle);
        if self.mcp_save(&profile, store).is_err() {
            self.alert("Отзыв не сохранён. Проверь доступ к журналу и повтори отзыв.");
        }
        self.redraw();
    }
}
