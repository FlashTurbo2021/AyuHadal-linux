use crate::{gdi::*, model::*, App};
use windows_sys::Win32::Graphics::Gdi::*;

pub struct Theme {
    pub base: u32,
    pub field: u32,
    pub ink: u32,
    pub secondary: u32,
    pub soft: u32,
    pub wall: u32,
    pub picked: u32,
    pub accent: u32,
    pub line: u32,
    pub bubble: u32,
    pub own: u32,
}
pub fn theme() -> Theme {
    Theme {
        base: 0x191919,
        field: 0x262626,
        ink: 0xf3f3f3,
        secondary: 0xb1b1b1,
        soft: 0xa2a2a2,
        wall: 0x131313,
        picked: 0x303030,
        accent: 0xf5f5f5,
        line: 0x303030,
        bubble: 0x252525,
        own: 0x3a3a3a,
    }
}
const COLORS: [u32; 10] = [
    0x494949, 0x383838, 0x434343, 0x393939, 0x4b4b4b, 0x393939, 0x484848, 0x404040, 0x4a4a4a,
    0x414141,
];
unsafe fn avatar(p: &Pen, a: &App, m: &Model, i: usize, [x, y, d]: [i32; 3], bg: u32) {
    if m.stream {
        p.pill(x, y, d, d, d / 2, 0x353535, bg);
        return;
    }
    let initials = &m.chats[i].letters;
    if let Some(photo) = m.chats[i]
        .photo
        .as_ref()
        .filter(|_| a.preferences.get().effective_avatars())
    {
        if a.avatar_preview(p, photo, [x, y, d, d]) {
            return;
        }
    }
    p.pill(x, y, d, d, d / 2, COLORS[i % COLORS.len()], bg);
    p.text(x, y, d, d - 1, initials, BOLD, 0xffffff, DT_CENTER);
}
pub unsafe fn sidebar(p: &Pen, m: &Model, t: &Theme, app: &App) {
    let g = p.g;
    let s = g.side;
    p.fill(0, 0, s, g.h + 2, t.base);
    let folders = m.ready && !m.bot;
    if app.nav.open.get() {
        p.text(10, 6, 40, 43, "\u{e72b}", ICON, t.ink, DT_CENTER);
        if !app.update_button_visible(){p.text(56, 5, s - 164, 44, "Темы", TITLE, t.ink, DT_LEFT);}
        p.text(s - 103, 6, 46, 43, "\u{e72c}", ICON, t.secondary, DT_CENTER);
    } else if folders {
        if !app.update_button_visible(){p.text(18, 5, s - 106, 44, m.folders.title(), TITLE, t.ink, DT_LEFT);}
        p.text(
            s - 93,
            6,
            37,
            43,
            "\u{e70d}",
            TINY_ICON,
            t.secondary,
            DT_CENTER,
        );
    } else {
        if !app.update_button_visible(){p.text(19, 5, 85, 44, "Чаты", TITLE, t.ink, DT_LEFT);}
    }
    if app.panel.hot() == 9 {
        p.pill(s - 51, 10, 35, 35, 10, t.picked, t.base);
    }
    p.text(s - 56, 6, 44, 43, "\u{e713}", ICON, t.secondary, DT_CENTER);
    app.draw_update_button(p,t);
    p.pill(15, 57, s - 30, 39, 11, t.field, t.base);
    p.text(19, 57, 32, 39, "\u{e721}", TINY_ICON, t.soft, DT_CENTER);
    let empty = if app.nav.open.get() {
        app.nav.query.borrow().is_empty()
    } else {
        m.query.is_empty()
    };
    let search_hint=if app.nav.open.get(){app.shortcut_label(crate::hotkey_data::Action::SearchChats)}else{"> команды".into()};
    p.text(
        s - 76,
        57,
        51,
        39,
        if empty { &search_hint } else { "\u{e711}" },
        if empty { SMALL } else { TINY_ICON },
        t.soft,
        DT_CENTER,
    );
    if app.nav.open.get() {
        topic_sidebar(p, m, t, app);
        return;
    }
    if m.find.active {
        let f = &m.find;
        let status=f.status();let label=if status.is_empty(){f.label.clone()}else{format!("{} · {status}",f.label)};
        p.text(16,99,s-96,38,&label,BOLD,t.ink,0);
        if f.failed()&&!f.pending(){p.text(s-77,99,66,38,"Повтор",BOLD,t.accent,DT_CENTER);}
        else if f.more&&!f.pending(){p.text(s-72,99,56,38,"Ещё",BOLD,t.accent,DT_CENTER);}
        else if f.tab_mode&&!f.tab_searched&&!f.tab_query.trim().is_empty(){p.text(s-86,99,76,38,"Telegram",BOLD,t.accent,DT_CENTER);}
        if f.rows.is_empty() {
            p.text(
                15,
                TOP + 12,
                s - 30,
                34,
                f.status(),
                SUB,
                t.soft,
                DT_CENTER,
            );
        }
        for (n, r) in f.rows.iter().skip(f.first).enumerate() {
            let y = TOP + n as i32 * crate::model::chat_row_height();
            if y >= g.h {
                break;
            }
            if f.first+n==f.selected {p.pill(8,y+3,s-16,crate::model::chat_row_height()-6,8,t.picked,t.base);}
            let y=y-(70-crate::model::chat_row_height())/2;
            p.text(
                19,
                y + 8,
                s - 36,
                24,
                if m.stream {
                    "Результат"
                } else {
                    r.display_title(m)
                },
                NAME,
                t.ink,
                0,
            );
            p.text(
                19,
                y + 33,
                s - 36,
                23,
                if m.stream {
                    "••••••"
                } else {
                    &r.detail
                },
                SUB,
                t.secondary,
                0,
            );
        }
        return;
    }
    let count = m
        .order
        .iter()
        .filter(|&&i| m.chats[i].unread > 0 || m.chats[i].marked || !m.stream && m.chats[i].events.any())
        .count();
    let (a, b) = if m.only_unread {
        (t.secondary, t.accent)
    } else {
        (t.accent, t.secondary)
    };
    p.text(12, 99, 47, 38, "Все", BOLD, a, DT_CENTER);
    let unread = format!("Непрочитанные · {count}");
    p.text(62, 99, s - 136, 38, &unread, BOLD, b, DT_CENTER);
    if folders {
        let archive = m.folders.active == -1;
        p.pill(
            s - 71,
            105,
            60,
            27,
            9,
            if archive { t.accent } else { t.field },
            t.base,
        );
        p.text(
            s - 71,
            105,
            60,
            27,
            if archive { "Назад" } else { "Архив" },
            SUB,
            if archive { t.base } else { t.ink },
            DT_CENTER,
        );
    }
    let (x, width) = if m.only_unread {
        (66, s - 144)
    } else {
        (17, 37)
    };
    p.fill(0, 138, s, 1, t.line);
    p.pill(x, 136, width, 3, 1, t.accent, t.base);
    let mut found = false;
    for (n, i) in m.filtered().skip(m.first).enumerate() {
        let y = TOP + crate::model::chat_row_height() * n as i32;
        if y >= g.h {
            break;
        }
        found = true;
        let r = g.rect(0, y, s, crate::model::chat_row_height());
        if RectVisible(p.dc, &r) == 0 {
            continue;
        }
        let active = m.active == i;
        if active {
            p.pill(8, y + 2, s - 16, crate::model::chat_row_height() - 4, 12, t.picked, t.base);
        }
        let y=y-(70-crate::model::chat_row_height())/2;
        avatar(
            p,
            app,
            m,
            i,
            [19, y + 13, 44],
            if active { t.picked } else { t.base },
        );
        let chat = &m.chats[i];
        let (time, mine, text) = if let Some(d) = &chat.real {
            (chat.tag.as_str(), false, d.preview.as_str())
        } else {
            m.messages(i).next().unwrap_or(("", false, ""))
        };
        p.text(
            75,
            y + 10,
            s - 145,
            23,
            if m.stream { "Чат" } else { &chat.name },
            NAME,
            t.ink,
            0,
        );
        p.text(
            s - 65,
            y + 10,
            44,
            23,
            time,
            SMALL,
            if active { t.accent } else { t.soft },
            DT_RIGHT,
        );
        let count = m.chats[i].unread;
        if count > 0 || chat.marked {
            p.pill(s - 44, y + 36, 23, 20, 10, t.accent, t.base);
            p.text(
                s - 44,
                y + 36,
                23,
                19,
                &if count == 0 {
                    "•".into()
                } else if count > 99 {
                    "99+".into()
                } else {
                    count.to_string()
                },
                SMALL,
                0x171717,
                DT_CENTER,
            );
        }
        let events=if m.stream {String::new()}else{chat.events.caption()};
        if !events.is_empty(){
            let right=if count>0||chat.marked{47}else{20};
            p.text(s-right-33,y+36,30,20,&events,BOLD,t.accent,DT_CENTER);
        }
        let event_width=if events.is_empty(){0}else{34};
        let draft=app.contact_draft(m,i);
        let conflict=!m.stream&&m.chats[i].real.as_ref().is_some_and(|d|app.resume.borrow().draft_sync.has_conflict(d.id));
        let offset = if mine && !draft && !conflict { 20 } else { 0 };
        if mine && !draft && !conflict {
            p.text(75, y + 34, 17, 23, "\u{e72a}", TINY_ICON, t.accent, 0);
        }
        p.text(
            75 + offset,
            y + 34,
            s - 97 - offset - event_width - if count > 0 || chat.marked { 30 } else { 0 },
            23,
            if m.stream { "••••••" } else if conflict {"Два черновика"} else if draft {"Черновик"} else { text },
            SUB,
            if conflict {0xf5c479}else if draft {t.accent}else{t.secondary},
            0,
        );
    }
    if !found {
        p.text(
            12,
            TOP + 22,
            s - 24,
            28,
            if m.ready && !m.bot && m.query.starts_with('@') {
                "Enter — найти по @имени"
            } else if !m.demo && !m.ready {
                "Войди, чтобы увидеть чаты"
            } else if m.order.is_empty() && app.loading.get() {
                "Загрузка…"
            } else if m.order.is_empty() && m.folders.active == -1 {
                "Архив пуст"
            } else if m.order.is_empty() && m.folders.active > 0 {
                "В папке нет чатов"
            } else if m.order.is_empty() {
                "Пока нет диалогов"
            } else if m.only_unread && m.query.is_empty() {
                "Все чаты прочитаны"
            } else {
                "Ничего не найдено"
            },
            SUB,
            t.soft,
            DT_CENTER,
        );
    }
    if m.ready && !m.bot && (m.only_unread || !m.query.is_empty()) && m.more_y(g.h) < g.h {
        let y = g.h - 40;
        p.fill(0, y, s, 40, t.base);
        p.fill(0, y, s, 1, t.line);
        let label = if app.loading.get() {
            "Загрузка…"
        } else if app.done.get() {
            "Конец списка"
        } else {
            "Загрузить ещё"
        };
        p.text(5, y, s / 2 - 5, 40, label, SUB, t.secondary, DT_CENTER);
        if !m.query.is_empty() {
            p.text(
                s / 2,
                y,
                s / 2 - 4,
                40,
                "Поиск в Telegram",
                SUB,
                t.accent,
                DT_CENTER,
            );
        }
    }
    p.fill(s - 1, 0, 1, g.h + 2, t.line);
}

unsafe fn header(p: &Pen, m: &Model, t: &Theme, app: &App) {
    let g = p.g;
    let s = g.side;
    p.fill(s, 0, g.w - s + 2, HEAD, t.base);
    p.fill(s, HEAD - 1, g.w - s + 2, 1, t.line);
    let transfer=app.transfer_header(m);
    if let Some((_,badge,[x,y,w,h]))=&transfer{p.pill(*x,*y,*w,*h,10,t.field,t.base);p.text(*x,*y,*w,*h,badge,BOLD,t.accent,DT_CENTER);}
    if let Some(chat) = m.selected() {
        let nav_room=(if app.history_header_available(m){38}else{0})+(if app.reading_filter_button(m){38}else{0})+(if transfer.is_some(){40}else{0});
        avatar(p, app, m, m.active, [s + 21, 16, 42], t.base);
        p.text(
            s + 76,
            13,
            (g.w-s-235-nav_room).max(20),
            25,
            if m.stream { "Чат" } else { &chat.name },
            NAME,
            t.ink,
            0,
        );
        let kind = if let Some(d) = &chat.real {
            match d.kind.as_str() {
                "channel" => "Канал",
                "group" => "Группа",
                "saved" => "Личные заметки",
                _ => "Личная переписка",
            }
        } else if matches!(m.active, 1 | 3 | 5 | 7 | 9) {
            "Групповой чат"
        } else {
            "Личная переписка"
        };
        if m.ready && !m.demo && !m.bot {
            p.text(g.w - 151, 18, 30, 38, "⋯", NAME, t.ink, DT_CENTER);
        }
        let sender_label=crate::group_data::sender(&chat.send_as).map(|(channel,id)|{
            let name=if m.stream {if channel{"Чат".into()}else{"Профиль".into()}}else if channel{m.ids.get(&id).and_then(|i|m.chats.get(*i)).map(|c|c.name.clone()).unwrap_or_else(||"Чат".into())}else{m.users.get(&id).cloned().unwrap_or_else(||"Личный профиль".into())};
            format!("От имени: {name}")
        });
        app.history_header_draw(p,m,t);
        app.reading_filter_button_draw(p,m,t);
        if let Some(scope)=&chat.forum.scope{
            let status=format!("{} · {}{}",scope.title,app.account_ui.connection(),if m.stream{" · Стрим"}else if m.current_id().is_some_and(|id|app.invisible(id)){" · Невидимка"}else{""});p.text(s+76,36,(g.w-s-211-nav_room).max(20),22,&status,SUB,t.secondary,0);
            p.text(g.w-115,18,96,38,if scope.saved{"Источники"}else{"← Назад"},BOLD,t.ink,DT_CENTER);
            return;
        }
        if app.forum_active() {
            let name = chat.forum.title().unwrap_or(if chat.forum.active == 0 {
                "Все сообщения"
            } else {
                "Тема"
            });
            p.text(
                s + 76,
                36,
                (g.w-s-211-nav_room).max(20),
                22,
                &if m.stream{format!("#  {name}")}else{
                    let status=app.contact_status(m,chat,"");
                    let mut line=format!("#  {name}");
                    if !status.is_empty(){line.push_str(" · ");line.push_str(&status);}
                    if let Some(label)=sender_label.as_ref(){line.push_str(" · ");line.push_str(label);}line.push_str(" · ");line.push_str(app.account_ui.connection());if m.current_id().is_some_and(|id|app.invisible(id)){line.push_str(" · Невидимка");}line
                },
                SUB,
                t.secondary,
                0,
            );
            p.pill(g.w - 115, 18, 96, 38, 12, t.field, t.base);
            p.text(
                g.w - 110,
                18,
                32,
                38,
                "\u{e8bd}",
                TINY_ICON,
                t.ink,
                DT_CENTER,
            );
            p.text(g.w - 80, 18, 55, 38, "Темы", BOLD, t.ink, DT_CENTER);
            return;
        }
        let label = if let Some(label)=sender_label { label } else if m.demo || m.stream {
            kind.to_owned()
        } else {
            app.contact_status(m,chat,kind)
        };
        p.text(s + 76, 36, (g.w-s-235-nav_room).max(20), 22, &label, SUB, t.soft, 0);
    } else {
        p.text(s + 21, 0, g.w - s - 255, HEAD, "Hadal", NAME, t.ink, 0);
    }
    if m.demo || m.ready {
        let status=if m.demo{"Деморежим"}else{app.account_ui.connection()};
        let hidden=m.current_id().is_some_and(|id|app.invisible(id));let detail=if m.stream&&hidden{"Стрим · тихо"}else if m.stream{"Стрим"}else if hidden{"Невидимка"}else if m.selected().is_some_and(|c|c.read_error){"Сбой чтения"}else if app.book.borrow().pending()>0{if m.connected{"Отправка"}else{"Ожидает сеть"}}else{""};
        let left=g.w-118;let width=108;
        if m.ready&&!m.demo&&!m.stream&&!m.profile.is_empty(){
            p.text(left,8,width-13,25,&m.profile,SUB,t.ink,DT_RIGHT);
            p.text(g.w-23,8,13,25,"\u{e70d}",TINY_ICON,t.soft,DT_CENTER);
            let line=if detail.is_empty(){status.to_owned()}else{format!("{status} · {detail}")};
            p.text(left,36,width,22,&line,SMALL,t.secondary,DT_RIGHT);
        }else if detail.is_empty(){p.text(left,0,width,HEAD,status,SUB,t.soft,DT_RIGHT);}else{p.text(left,13,width,23,status,SUB,t.soft,DT_RIGHT);p.text(left,36,width,22,detail,SMALL,t.secondary,DT_RIGHT);}
    }
}

pub unsafe fn draw(
    p: &Pen,
    m: &Model,
    offset: i32,
    wall: Option<&crate::motion::Frame>,
    app: &App,
) -> i32 {
    let g = p.g;
    let t = theme();
    if RectVisible(p.dc, &g.rect(0, 0, g.side, g.h)) != 0 {
        sidebar(p, m, &t, app);
    }
    if RectVisible(p.dc, &g.rect(g.side, 0, g.w - g.side, HEAD)) != 0 {
        header(p, m, &t, app);
    }
    if m.selected().is_none() {
        let qr=app.account_ui.qr.borrow();
        crate::welcome::draw(p, &m.status, &m.profile, m.ready, m.bot, m.stream, app.account_ui.qr_active(),qr.as_ref());
        return 0;
    }
    let mut pos = offset;
    let tabs_top=HEAD+app.pinned_height(m);
    let tabs_h=app.chat_tabs_height(m);
    let filter_top=tabs_top+tabs_h;
    let filter_h=app.reading_filter_height(m);
    let history_top=filter_top+filter_h;
    if RectVisible(
        p.dc,&g.rect(g.side,HEAD,g.w-g.side,app.pinned_height(m)),
    )!=0{app.draw_pinned(p,m,&t);}
    if tabs_h>0&&RectVisible(p.dc,&g.rect(g.side,tabs_top,g.w-g.side,tabs_h))!=0{app.chat_tabs_draw(p,m,&t);}
    if filter_h>0&&RectVisible(p.dc,&g.rect(g.side,filter_top,g.w-g.side,filter_h))!=0{app.reading_filter_draw(p,m,&t);}
    if RectVisible(
        p.dc,
        &app.history_region(m),
    ) != 0
    {
        pos = crate::history::draw(
            &Pen {
                underlay: wall,
                ..*p
            },
            m,
            &t,
            offset,
            app,
        );
    }
    if RectVisible(
        p.dc,
        &g.rect(g.side, app.composer_bands(m).sender_top, g.w-g.side, g.h-app.composer_bands(m).sender_top),
    ) != 0
    {
        crate::compose_view::draw(p, m, &t, app);
    }
    pos
}

unsafe fn topic_sidebar(p: &Pen, m: &Model, t: &Theme, app: &App) {
    use crate::navigation::{rows, TOPIC_ROW};
    let Some(c) = m.selected() else { return };
    let s = p.g.side;
    let base = t.base;
    let active = c.forum.active == 0;
    if active {
        p.pill(8, 102, s - 16, 38, 11, t.picked, base);
    }
    p.text(15, 102, 40, 38, "\u{e8bd}", ICON, t.secondary, DT_CENTER);
    p.text(61, 102, s - 76, 38, "Все сообщения", BOLD, t.ink, 0);
    let list = rows(c, &app.nav.query.borrow());
    let first = app.nav.first.get().min(list.len().saturating_sub(1));
    app.nav.first.set(first);
    let mut y = TOP;
    for topic in list.iter().skip(first) {
        if y >= p.g.h {
            break;
        }
        let active = topic.id == c.forum.active;
        let bg = if active { t.picked } else { base };
        if active {
            p.pill(8, y + 2, s - 16, TOPIC_ROW - 4, 11, bg, base);
        }
        p.pill(
            18,
            y + 10,
            34,
            34,
            12,
            if active { t.accent } else { t.field },
            bg,
        );
        let glyph = if topic.closed {
            "\u{e72e}"
        } else if topic.pinned {
            "\u{e718}"
        } else {
            "#"
        };
        p.text(
            18,
            y + 10,
            34,
            34,
            glyph,
            if glyph == "#" { NAME } else { TINY_ICON },
            if active { t.base } else { t.ink },
            DT_CENTER,
        );
        let width = if topic.unread > 0 { s - 122 } else { s - 80 };
        p.text(
            63,
            y,
            width,
            TOPIC_ROW,
            if m.stream{"Тема"}else{&topic.name},
            if active { NAME } else { BODY },
            t.ink,
            0,
        );
        if topic.unread > 0 {
            let count = if topic.unread > 99 {
                "99+".into()
            } else {
                topic.unread.to_string()
            };
            p.pill(s - 47, y + 16, 29, 22, 11, t.accent, bg);
            p.text(s - 47, y + 16, 29, 22, &count, SMALL, base, DT_CENTER);
        }
        y += TOPIC_ROW;
    }
    let hint = if c.forum.loading {
        "Загрузка тем…"
    } else if c.forum.next.is_some() {
        "Загрузить ещё темы"
    } else if list.is_empty() {
        "Темы не найдены"
    } else {
        ""
    };
    p.text(15, y, s - 30, 46, hint, SUB, t.soft, DT_CENTER);
    p.fill(s - 1, 0, 1, p.g.h + 2, t.line);
}
