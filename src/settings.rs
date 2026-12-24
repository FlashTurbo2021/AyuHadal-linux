//! Settings share the main window, but never the chat's edit controls or hit map.
use super::*;
use crate::profiles::{Profile, Settings};
const BASE: u32 = 0x141414;
const PANEL: u32 = 0x1b1b1b;
const ITEM: u32 = 0x222222;
const HOVER: u32 = 0x2b2b2b;
const WHITE: u32 = 0xf2f2f2;
const GRAY: u32 = 0xa7a7a7;
const SECTIONS: [(&str, &str); 5] = [
    ("\u{e77b}", "Аккаунты"),
    ("\u{e790}", "Оформление"),
    ("\u{e896}", "Данные и чтение"),
    ("\u{ea80}", "Астра и MCP"),
    ("\u{e946}", "О приложении"),
];
pub const ACCOUNTS: usize = 1;
pub const LOOK: usize = 2;
pub const ASTRA: usize = 4;
const START: i32 = 111;
const STEP: i32 = 67;
#[derive(Default)]
pub struct Panel {
    tab: Cell<usize>,
    hot: Cell<usize>,
    offset: Cell<usize>,
    list: RefCell<Vec<Profile>>,
    detail_tip:RefCell<DetailTip>,
}
#[derive(Default)]struct DetailTip{hwnd:HWND,owner:HWND,active:bool,text:Vec<u16>}
impl Drop for DetailTip{fn drop(&mut self){unsafe{if !self.hwnd.is_null(){DestroyWindow(self.hwnd);}}}}
impl DetailTip{
 unsafe fn info(&mut self)->windows_sys::Win32::UI::Controls::TTTOOLINFOW{use windows_sys::Win32::UI::Controls::*;let mut t:TTTOOLINFOW=zeroed();t.cbSize=size_of::<TTTOOLINFOW>() as u32;t.uFlags=TTF_TRACK|TTF_ABSOLUTE;t.hwnd=self.owner;t.uId=1;t.lpszText=self.text.as_mut_ptr();t}
 unsafe fn hide(&mut self){use windows_sys::Win32::UI::Controls::*;if self.active&&!self.hwnd.is_null(){let mut t=self.info();SendMessageW(self.hwnd,TTM_TRACKACTIVATE,0,(&mut t as *mut TTTOOLINFOW)as isize);SendMessageW(self.hwnd,TTM_DELTOOLW,0,(&mut t as *mut TTTOOLINFOW)as isize);}self.active=false;self.text.clear();}
 unsafe fn show(&mut self,owner:HWND,text:&str,point:POINT,dpi:i32){use windows_sys::Win32::UI::Controls::*;if self.active&&self.owner==owner&&self.text==accounts::wide(text){return}self.hide();if self.hwnd.is_null(){self.hwnd=CreateWindowExW(WS_EX_TOPMOST,w!("tooltips_class32"),null(),WS_POPUP|TTS_ALWAYSTIP|TTS_NOPREFIX,0,0,0,0,owner,null_mut(),GetModuleHandleW(null()),null());self.owner=owner;}
 if self.hwnd.is_null(){return}self.text=accounts::wide(text);let mut t=self.info();if SendMessageW(self.hwnd,TTM_ADDTOOLW,0,(&mut t as *mut TTTOOLINFOW)as isize)==0{return}
 self.active=true;SendMessageW(self.hwnd,TTM_SETMAXTIPWIDTH,0,scale(420,dpi)as isize);SendMessageW(self.hwnd,TTM_TRACKPOSITION,0,((point.x as u16 as usize)|((point.y as u16 as usize)<<16))as isize);SendMessageW(self.hwnd,TTM_TRACKACTIVATE,1,(&mut t as *mut TTTOOLINFOW)as isize);
 }
}
struct Item {
    id: usize,
    icon: &'static str,
    label: String,
    detail: String,
    checked: Option<bool>,
}
fn row(id: usize, icon: &'static str, label: &str, detail: &str) -> Item {
    Item {
        id,
        icon,
        label: label.to_owned(),
        detail: detail.to_owned(),
        checked: None,
    }
}
fn area(g: Geo) -> (i32, i32, i32) {
    let side = g.side.clamp(230, 272);
    let w = (g.w - side - 64).clamp(340, 660);
    (side, side + (g.w - side - w) / 2, w)
}
fn visible(g: Geo) -> usize {
    ((g.h - START - 15) / STEP).max(1) as usize
}
impl Panel {
    pub fn open(&self) -> bool {
        self.tab.get() != 0
    }
    pub fn hot(&self) -> usize {
        self.hot.get()
    }
    pub fn reset(&self) {
        unsafe{self.detail_tip.borrow_mut().hide();}
        self.tab.set(0);
        self.hot.set(0);
        self.list.borrow_mut().clear();
    }
}
impl App {
    fn settings_rows(&self) -> Vec<Item> {
        let mut rows = Vec::new();
        let m = self.model.borrow();
        match self.panel.tab.get() {
            ACCOUNTS => {
                let active = self.profile();
                rows.push(row(0,"\u{e77b}","Выбор профиля (сохранить сеанс)","Личные аккаунты и боты этого устройства"));
                for (i, account) in self.panel.list.borrow().iter().enumerate() {
                    let current = active.as_ref() == Some(account);
                    let tag = if account.bot {
                        "Бот"
                    } else {
                        "Личный аккаунт"
                    };
                    let detail = if current {
                        format!("{tag} · {}",if m.ready&&m.connected{"Активен"}else if m.ready{"Активный профиль, без сети"}else{"Подключение"})
                    } else {
                        format!("{tag} · Не подключён")
                    };
                    rows.push(row(
                        1000 + i,
                        if current { "\u{e73e}" } else { "\u{e77b}" },
                        &account.name,
                        &detail,
                    ));
                }
                if m.ready&&!m.bot&&!m.stream {rows.push(row(109,"\u{e77b}","Профиль Telegram","Имя, фото, описание и приватность"));}
                if active.is_some()&&!m.stream {rows.push(row(110,"\u{e968}","Прокси Telegram",self.account_ui.connection()));}
                if m.ready&&!m.bot&&!m.stream {rows.push(row(111,"\u{e770}","Активные устройства","Просмотр и завершение отдельных сеансов"));}
                if m.ready&&!m.bot&&!m.stream {rows.push(row(116,"\u{e720}","Устройства звонков","Микрофон, динамики, камера и локальная проверка"));}
                if m.ready&&!m.bot&&!m.stream {rows.push(row(114,"\u{e72e}","Двухэтапная защита","Пароль, резервная почта и восстановление"));rows.push(row(115,"\u{e72e}","Секретные чаты","Локальные зашифрованные диалоги TDLib"));}
                if m.ready&&!m.bot&&!m.stream {rows.push(row(113,"\u{e713}","Настройки Telegram","Уведомления, приватность, таймеры автоудаления"));}
                rows.push(row(
                    101,
                    "\u{e710}",
                    "Добавить аккаунт",
                    "Войти по номеру телефона",
                ));
                rows.push(row(
                    102,
                    "\u{e99a}",
                    "Подключить бота",
                    "Использовать токен BotFather",
                ));
                if active.is_some() || m.demo {
                    rows.push(row(
                        107,
                        "\u{e8a7}",
                        "Выбор другого профиля",
                        "Перейти на экран входа; сохранить сеанс",
                    ));
                }
                if m.ready && m.bot {
                    rows.push(row(119,"","Данные бота","Имя, идентификатор, описание и опубликованные команды"));
                }
                if m.ready {
                    rows.push(row(
                        108,
                        "\u{e8bb}",
                        "Выйти из аккаунта",
                        "Завершить текущий сеанс на этом устройстве",
                    ));
                }
            }
            3 => {
                let s = self.preferences.get();
                let mut avatars = row(
                    401,
                    "\u{e77b}",
                    "Аватарки",
                    "Показывать фотографии чатов в списке и заголовке",
                );
                avatars.checked = Some(s.avatars);
                let mut previews = row(
                    402,
                    "\u{eb9f}",
                    "Миниатюры вложений",
                    "Загружать превью видимых фото и файлов",
                );
                previews.checked = Some(s.thumbnails);
                let mut enter = row(
                    405,
                    "\u{e72a}",
                    "Отправлять по Ctrl+Enter",
                    "Режим по умолчанию; собственные сочетания задаются в «Горячих клавишах».",
                );
                enter.checked = Some(s.ctrl_enter);
                rows.extend([avatars, previews, enter]);
                let mut emoji_sound=row(448,"","Звуки анимированных эмодзи","Только после нажатия на эмодзи, если включена анимация");emoji_sound.checked=Some(s.emoji_sound);rows.push(emoji_sound);
                let mut density=row(460,"\u{e8fd}","Компактная плотность","Меньше пространства между чатами и сообщениями; размер текста не меняется.");density.checked=Some(s.compact_density);rows.push(density);
                rows.push(row(455,"","Горячие клавиши","Поиск, переназначение и конфликты сочетаний"));
                rows.push(row(456,"","Экспорт интерфейса","JSON: вид, ресурсы, клавиатура — без личных данных"));
                rows.push(row(457,"","Импорт интерфейса","Предпросмотр и выбор применяемых настроек"));
                if m.selected().is_some(){rows.push(row(458,"","Восстановить неотправленное","В текущем чате; также доступно через назначенное сочетание"));}
                let mut minimize=row(416,"\u{e921}","Сворачивать в трей","Скрывать окно при нажатии «Свернуть»; Telegram остаётся подключённым");minimize.checked=Some(s.minimize_to_tray);rows.push(minimize);
                let mut close=row(417,"\u{e8bb}","Закрывать в трей","Крестик скрывает окно; Выход из меню значка завершает приложение");close.checked=Some(s.close_to_tray);rows.push(close);
                rows.extend([row(450,"","Локальный inbox","Ранее доступные сообщения и черновики, только чтение"),row(451,"","Папки сохранения","Предложение папки по типу файла или текущему чату"),row(452,"","Локальная статистика","Собственные отправки, загрузки и известный кэш"),row(453,"","Прикрепить ещё раз","Недавние явно выбранные вложения")]);
                rows.push(row(454,"","Менеджер передач","Загрузки, сохранение, поиск и история текущего профиля"));
                rows.push(row(414,"\u{e896}","Локальная автозагрузка",&self.autoload_label()));
                if self.live_location_active(){rows.push(row(415,"\u{e707}","Остановить живую геопозицию",&self.live_location_label()));}
                if m.ready {
                    let r = self.resume.borrow();
                    let mut hide = row(
                        407,
                        "\u{e72e}",
                        "Скрыть список и уведомления",
                        "Открытая переписка и композер видны; отдельная стрим-сцена ниже",
                    );
                    hide.checked = Some(r.notices.stream);
                    rows.push(hide);
                    if !m.bot{rows.extend([row(423,"","Отдельная стрим-сцена","Только явно разрешённый чат, отдельное окно без имён и медиа"),row(424,"","Вкладки чатов","Добавить чат / тему; переключение Ctrl+Tab и Ctrl+Shift+Tab"),row(425,"","Фильтр текущей ленты","Упоминания, ответы мне, закреплённые, файлы или ссылки")]);}
                    if !m.bot {
                        let mut banners = row(
                            406,
                            "\u{ea8f}",
                            "Разрешить баннеры",
                            "Новые сообщения: несколько групп, открытие чата, отключение по ПКМ",
                        );
                        banners.checked = Some(r.notices.enabled);
                        rows.push(banners);
                        let mut signal=row(459,"\u{e767}","Звук новых уведомлений","Системный сигнал Windows; только разрешённые баннеры, не в тихие часы и не чаще одного раза в 3 секунды.");signal.checked=Some(r.notices.signal);rows.push(signal);
                        let mut content=row(418,"\u{e8bd}","Содержание уведомлений","Имена, чаты и текст только если Telegram разрешает превью; без защищённых данных");content.checked=Some(r.notices.content);rows.push(content);
                        let quiet=r.notices.quiet.map(|q|format!("{} · время Windows",q.display())).unwrap_or_else(||"Выключены · ежедневное расписание".into());rows.push(row(419,"\u{e823}","Тихие часы",&quiet));
                        let mut selected=row(420,"\u{e8b5}","Только выбранные чаты","Фильтр баннеров и групп событий; пустой список отключает их");selected.checked=Some(r.notices.only_selected);rows.push(selected);
                        rows.push(row(422,"\u{e8a7}","Список выбранных чатов",&format!("{} выбрано · можно отметить чат также из его меню",r.notices.count())));
                        let mut grouped=row(421,"\u{e8bd}","Группы уведомлений в трее","Приглушённый индикатор событий отдельно от общего счётчика непрочитанных");grouped.checked=Some(r.notices.grouped_tray);rows.push(grouped);
                    }
                }
                if m.ready && !m.bot {
                    let mut sync=row(410,"\u{e895}","Синхронизация черновиков","Передавать обычные черновики в Telegram, файлы оставить локально");
                    sync.checked=Some(self.resume.borrow().draft_sync.enabled);rows.push(sync);
                    if self.resume.borrow().draft_sync.conflicts()>0{
                        rows.push(row(411,"\u{e896}","Конфликт: взять серверный","Обе версии остаются сохранены"));
                        rows.push(row(412,"\u{e896}","Конфликт: отправить местный","Обе версии остаются сохранены"));
                    }
                    rows.push(row(413,"\u{e72b}","Вернуть другую версию черновика","Сохранённая копия после выбора конфликта"));
                    let mut ghost = row(
                        404,
                        "\u{e72e}",
                        "Невидимка",
                        "Не отправлять отметки о прочтении. Исключения по ПКМ на чате",
                    );
                    ghost.checked = Some(self.resume.borrow().ghost);
                    rows.push(ghost);
                }
                let mut lock=row(408,"\u{e72e}","Локальный PIN",
                    if self.privacy.auto(){"Блокировать при запуске и Win+L"}else{"Блокировать при запуске и вручную"});
                lock.checked=Some(self.privacy.enabled());rows.push(lock);
                if self.privacy.enabled(){rows.push(row(409,"\u{e72e}","Заблокировать Hadal",&format!("{} · скрыть переписку и уведомления",self.shortcut_label(crate::hotkey_data::Action::Lock))));}
                rows.push(row(
                    403,
                    "\u{e74d}",
                    "Освободить память",
                    "Убрать декодированные картинки из оперативной памяти",
                ));
            }
            ASTRA => {
                if !m.ready {
                    rows.push(row(
                        501,
                        "\u{e77b}",
                        "Выбрать аккаунт",
                        "Подключи профиль, чтобы настроить уведомления",
                    ));
                } else {
                    if self.mcp_scope.borrow().store.is_none(){rows.push(row(604,"\u{e946}","Журнал MCP недоступен","Отправки заблокированы; старые разрешения отключены"));}
                    else{
                        if let Some(chat)=m.selected().filter(|_|m.may_send(m.active)){rows.push(row(601,"\u{e710}","Разрешить приложение для чата / темы",&chat.name));}
                        if !m.bot{rows.push(row(602,"\u{e734}","Разрешить приложение для Избранного","Отдельный ключ и точный маршрут"));}
                        let scope=self.mcp_scope.borrow();if let Some(store)=&scope.store{for(i,g)in store.grants.iter().enumerate(){let detail=format!("{} · {} · тема {} · {}",g.integration,g.chat_name,g.topic,if crate::date_ui::now()>=g.until{"истекло"}else if g.reply{"ответы включены"}else{"уведомления"});rows.push(row(700+i,"\u{e715}",&g.alias,&detail));}if !store.grants.is_empty(){rows.push(row(603,"\u{e7ba}","Отозвать все разрешения MCP","Ключи отправок останутся в журнале"));}}
                        rows.push(row(604,"\u{e946}","Настройка ключа и маршрута MCP","Без адресатов по умолчанию, 30 дней, лимиты"));
                        rows.push(row(605,"\u{e81c}","Журнал уведомлений MCP","Статус и маршруты без содержимого сообщений"));
                        rows.push(row(606,"\u{e713}","Рабочие контексты и уведомления","События, папки задач и помощь с текстом"));
                        rows.push(row(607,"\u{e8d2}","Освободить истёкшие разрешения","Ключи уведомлений остаются в журнале"));
                        rows.push(row(608,"\u{e8bd}","Результат помощи с текстом","Вставляется в черновик только по подтверждению"));
                    }
                }
            }
            5 => {
                rows.push(row(
                    0,
                    "\u{e946}",
                    concat!("Hadal ", env!("CARGO_PKG_VERSION")),
                    concat!("Сборка ", env!("HADAL_BUILD"), "  ·  Windows x64"),
                ));
                rows.push(row(507,"\u{e8c8}","Скопировать версию",env!("HADAL_BUILD")));
                rows.push(row(509,"\u{e8c8}","Лицензии и исходники","Скопировать полный комплект уведомлений этой сборки"));
                let profile_status=crate::ui_bench::live_status();
                rows.push(row(508,"\u{e946}","\u{41f}\u{440}\u{43e}\u{444}\u{438}\u{43b}\u{44c} \u{43f}\u{440}\u{43e}\u{438}\u{437}\u{432}\u{43e}\u{434}\u{438}\u{442}\u{435}\u{43b}\u{44c}\u{43d}\u{43e}\u{441}\u{442}\u{438} (30 \u{441})",if profile_status==1{"\u{421}\u{431}\u{43e}\u{440} \u{430}\u{433}\u{440}\u{435}\u{433}\u{430}\u{442}\u{43e}\u{432} \u{432}\u{44b}\u{43f}\u{43e}\u{43b}\u{43d}\u{44f}\u{435}\u{442}\u{441}\u{44f}"}else{"\u{411}\u{435}\u{437} \u{442}\u{435}\u{43a}\u{441}\u{442}\u{430} \u{438} \u{438}\u{434}\u{435}\u{43d}\u{442}\u{438}\u{444}\u{438}\u{43a}\u{430}\u{442}\u{43e}\u{440}\u{43e}\u{432}; \u{44d}\u{43a}\u{441}\u{43f}\u{43e}\u{440}\u{442} \u{432}\u{440}\u{443}\u{447}\u{43d}\u{443}\u{44e}"}));
                if profile_status==2{rows.push(row(510,"\u{e8b5}","\u{42d}\u{43a}\u{441}\u{43f}\u{43e}\u{440}\u{442} \u{43f}\u{440}\u{43e}\u{444}\u{438}\u{43b}\u{44f} JSON","\u{422}\u{43e}\u{43b}\u{44c}\u{43a}\u{43e} \u{43b}\u{43e}\u{43a}\u{430}\u{43b}\u{44c}\u{43d}\u{44b}\u{435} \u{447}\u{438}\u{441}\u{43b}\u{43e}\u{432}\u{44b}\u{435} \u{430}\u{433}\u{440}\u{435}\u{433}\u{430}\u{442}\u{44b}"));}
                if crate::startup_timing::available(){rows.push(row(511,"\u{e946}","\u{42d}\u{43a}\u{441}\u{43f}\u{43e}\u{440}\u{442} \u{437}\u{430}\u{43c}\u{435}\u{440}\u{43e}\u{432} \u{437}\u{430}\u{43f}\u{443}\u{441}\u{43a}\u{430}","\u{422}\u{43e}\u{43b}\u{44c}\u{43a}\u{43e} \u{43b}\u{43e}\u{43a}\u{430}\u{43b}\u{44c}\u{43d}\u{44b}\u{435} \u{447}\u{438}\u{441}\u{43b}\u{43e}\u{432}\u{44b}\u{435} \u{44d}\u{442}\u{430}\u{43f}\u{44b} \u{442}\u{435}\u{43a}\u{443}\u{449}\u{435}\u{433}\u{43e} \u{437}\u{430}\u{43f}\u{443}\u{441}\u{43a}\u{430}"));}
                let (label,detail)=self.update_setting();
                rows.push(row(506,"\u{e896}",&label,&detail));
                rows.push(row(
                    0,
                    "\u{e8f2}",
                    "Telegram API",
                    "Неофициальный клиент  ·  TDLib 1.8.72",
                ));
                rows.push(row(
                    504,
                    "\u{e7f4}",
                    "Деморежим",
                    "Открыть примеры чатов без подключения к Telegram",
                ));
                rows.push(row(
                    505,
                    "\u{e765}",
                    "Сочетания клавиш",
                    "Управление чатами, файлами и настройками",
                ));
            }
            _ => {}
        }
        rows
    }
    pub unsafe fn panel_next(&self, n: i32) {
        self.show_settings((self.panel.tab.get() as i32 - 1 + n).rem_euclid(5) as usize + 1);
    }
    pub unsafe fn show_settings(&self, tab: usize) {
        self.settings_tip_hide();
        if self.busy.get() || !(1..=5).contains(&tab) {
            return;
        }
        if tab == ACCOUNTS {
            match profiles::list() {
                Ok(list) => {
                    self.panel.list.replace(list);
                }
                Err(e) => {
                    self.alert(&e);
                    return;
                }
            }
        }
        if self.contact_is_open(){self.contact_close();}
        self.picker_close();
        self.panel.tab.set(tab);
        self.panel.hot.set(0);
        self.panel.offset.set(0);
        self.discard_context();
        ShowWindow(self.search, SW_HIDE);
        self.refresh_ui();
        SetFocus(self.hwnd);
    }
    pub unsafe fn close_settings(&self) {
        self.panel.reset();
        ShowWindow(self.search, SW_SHOWNA);
        self.refresh_ui();
        if self.show_editor() {
            SetFocus(self.editor);
        }
        self.viewed();
    }
    pub fn settings_hit(&self, x: i32, y: i32) -> usize {
        let g = self.geo.get();
        let (s, left, w) = area(g);
        if x < s {
            if (12..s - 12).contains(&x) && (15..63).contains(&y) {
                return 9;
            }
            if (12..s - 12).contains(&x) && (86..316).contains(&y) {
                return (1 + (y - 86) / 46) as usize;
            }
            return 0;
        }
        if !(left..left + w).contains(&x) || y < START {
            return 0;
        }
        if self.panel.tab.get() == LOOK {
            let offset=(self.panel.offset.get() as i32).min((appearance::CONTENT-(g.h-START-10)).max(0));
            return appearance::hit(left, START-offset, w, x, y);
        }
        let i = ((y - START) / STEP) as usize;
        if i >= visible(g) || (y - START) % STEP >= 60 {
            return 0;
        }
        self.settings_rows()
            .get(i + self.panel.offset.get())
            .map_or(0, |r| r.id)
    }
    pub unsafe fn settings_scroll(&self, delta: i32) {
        self.settings_tip_hide();
        if self.panel.tab.get()==LOOK{
            let max=(appearance::CONTENT-(self.geo.get().h-START-10)).max(0);
            self.panel.offset.set((self.panel.offset.get() as i32-delta.signum()*48).clamp(0,max) as usize);
            self.panel.hot.set(0);self.redraw();return
        }
        let max = self
            .settings_rows()
            .len()
            .saturating_sub(visible(self.geo.get()));
        self.panel
            .offset
            .set((self.panel.offset.get() as i32 - delta.signum()).max(0) as usize);
        self.panel.offset.set(self.panel.offset.get().min(max));
        self.panel.hot.set(0);
        self.redraw();
    }
    pub(crate) unsafe fn settings_tip_hide(&self){self.panel.detail_tip.borrow_mut().hide();}
    pub(crate) unsafe fn settings_focus_detail(&self,id:usize){
        self.settings_tip_hide();if !self.panel.open()||self.panel.tab.get()==LOOK{return}
        let g=self.geo.get();let (_,left,w)=area(g);let rows=self.settings_rows();let Some((i,item))=rows.iter().enumerate().skip(self.panel.offset.get()).take(visible(g)).find(|(_,r)|r.id==id)else{return};
        let text_w=w-if item.checked.is_some(){125}else{96};let dc=GetDC(self.hwnd);if dc.is_null(){return}
        let fonts=self.fonts.borrow();let exceeds=|text:&str,font:usize|{let units:Vec<u16>=text.encode_utf16().collect();if units.len()>96{return true}SelectObject(dc,fonts.0[font]);let mut size:SIZE=zeroed();GetTextExtentPoint32W(dc,units.as_ptr(),units.len()as i32,&mut size)!=0&&size.cx>g.s(text_w)};
        let saved=SaveDC(dc);let clipped=exceeds(&item.label,NAME)||exceeds(&item.detail,SUB);RestoreDC(dc,saved);drop(fonts);ReleaseDC(self.hwnd,dc);
        if clipped{let y=START+STEP*(i-self.panel.offset.get())as i32;let mut point=POINT{x:g.s(left+53),y:g.s(y+59)};ClientToScreen(self.hwnd,&mut point);self.panel.detail_tip.borrow_mut().show(self.hwnd,&format!("{}
{}",item.label,item.detail),point,g.dpi);}
    }
    unsafe fn sidebar_title_tip(&self,x:i32,y:i32){
        if self.panel.open()||self.locked.get()||self.busy.get()||self.nav.open.get()||self.picker_open(){self.settings_tip_hide();return}
        let g=self.geo.get();if !(75..g.side-65).contains(&x)||y<TOP||((y-TOP)%crate::model::chat_row_height())>35{self.settings_tip_hide();return}
        let m=self.model.borrow();if m.stream||m.find.active{drop(m);self.settings_tip_hide();return}
        let Some(i)=m.filtered().skip(m.first).nth(((y-TOP)/crate::model::chat_row_height())as usize)else{drop(m);self.settings_tip_hide();return};let title=m.chats[i].name.clone();drop(m);
        let dc=GetDC(self.hwnd);if dc.is_null(){return}let saved=SaveDC(dc);SelectObject(dc,self.fonts.borrow().0[NAME]);let wide:Vec<u16>=title.encode_utf16().collect();let mut extent:SIZE=zeroed();let truncated=wide.len()>96||GetTextExtentPoint32W(dc,wide.as_ptr(),wide.len()as i32,&mut extent)!=0&&extent.cx>g.s(g.side-145);RestoreDC(dc,saved);ReleaseDC(self.hwnd,dc);
        if truncated{let row=TOP+(y-TOP)/crate::model::chat_row_height()*crate::model::chat_row_height();let mut point=POINT{x:g.s(75),y:g.s(row+34)};ClientToScreen(self.hwnd,&mut point);self.panel.detail_tip.borrow_mut().show(self.hwnd,&title,point,g.dpi);let mut event:TRACKMOUSEEVENT=zeroed();event.cbSize=size_of::<TRACKMOUSEEVENT>()as u32;event.dwFlags=TME_LEAVE;event.hwndTrack=self.hwnd;TrackMouseEvent(&mut event);}
    }
    pub unsafe fn pointer(&self, x: i32, y: i32) {
        let g = self.geo.get();
        let hit = if self.panel.open() {
            self.settings_hit(x, y)
        } else if gear(g, x, y) {
            9
        } else {
            0
        };
        if !self.panel.open(){self.sidebar_title_tip(x,y);}
        if self.panel.hot.replace(hit) != hit {
            if self.panel.open(){self.settings_focus_detail(hit);let mut event:TRACKMOUSEEVENT=zeroed();event.cbSize=size_of::<TRACKMOUSEEVENT>()as u32;event.dwFlags=TME_LEAVE;event.hwndTrack=self.hwnd;TrackMouseEvent(&mut event);}else{self.settings_tip_hide();}
            if self.panel.open() {
                self.redraw();
            } else {
                self.left_redraw();
            }
        }
    }
    pub unsafe fn settings_click(&self, id: usize) {
        self.settings_tip_hide();
        match id {
            1..=5 => self.show_settings(id),
            9 => self.close_settings(),
            119=>{self.close_settings();self.own_bot_info();},
            506=> self.update_action(),
            509=>match file_ui::clipboard(self.hwnd,include_str!(concat!(env!("OUT_DIR"),"/hadal-notices.txt"))){Ok(())=>self.alert("Уведомления и ссылки этой сборки скопированы."),Err(e)=>self.alert(&e)},
            508=>if !self.locked.get()&&crate::ui_bench::live_status()!=1{self.close_settings();crate::ui_bench::live_start();},
            510=>crate::ui_bench::live_export(self),
            511=>crate::startup_timing::export(self),
            507=>if let Err(e)=file_ui::clipboard(self.hwnd,env!("HADAL_BUILD")){self.alert(&e);},
            455=>self.shortcut_settings(),
            456=>self.prefs_export(),
            457=>self.prefs_import(),
            458=>{self.close_settings();self.restore_failed();},
            450=>{self.close_settings();self.offline_inbox();},
            451=>{self.close_settings();self.save_rules();},
            452=>{self.close_settings();self.local_file_stats();},
            453=>{self.close_settings();self.recent_attachments();},
            454=>{self.close_settings();self.transfer_manager();},
            101 | 102 | 107 | 108 | 504 => {
                self.close_settings();
                self.account_action((id % 100) as u8);
            }
            109 => {self.close_settings(); self.open_own_profile();}
            110 => {self.close_settings(); self.proxy_settings();}
            111 => {self.close_settings(); self.device_settings();}
            116 => {self.close_settings(); self.call_devices();}
            113 => {self.close_settings(); self.open_server_settings();}
            114 => {self.close_settings(); self.security_settings();}
            115 => {self.close_settings(); self.secret_chats();}
            1000.. => {
                let profile = self.panel.list.borrow().get(id - 1000).cloned();
                self.close_settings();
                if let Some(p) = profile {
                    if self.profile() != Some(p.clone()) || !self.model.borrow().ready {
                        self.connect(p);
                    } else { self.open_own_profile(); }
                }
            }
            300..=303 | 430..=436 | 448 | 460 | 401 | 402 | 405 | 416 | 417 => {
                let mut s = self.preferences.get();
                match id {
                    303 => s.motion = !s.motion,
                    448=>s.emoji_sound=!s.emoji_sound,
                    460=>s.compact_density=!s.compact_density,
                    430=>s.theme=(s.theme+1)%3,
                    431=>s.wide_channel=!s.wide_channel,436=>s.center_chats=!s.center_chats,
                    432=>s.text_scale=crate::visual_data::next_scale(s.text_scale),433=>s.sidebar_width=0,434=>s.resource_profile=(s.resource_profile+1)%4,435=>s.build_quiet=!s.build_quiet,
                    405 => s.ctrl_enter = !s.ctrl_enter,
                    416=>s.minimize_to_tray=!s.minimize_to_tray,417=>s.close_to_tray=!s.close_to_tray,
                    401 => s.avatars = !s.avatars,
                    402 => s.thumbnails = !s.thumbnails,
                    _ => s.wallpaper = (id - 300) as u8,
                }
                if let Err(e) = profiles::save_settings(s) {
                    self.alert(&e);
                    return;
                }
                self.apply_settings(s);
                if id==435&&s.build_quiet{self.close_settings();if !self.tray_build_hide(){self.alert("Ресурсный режим включён, но значок в трее недоступен; окно оставлено видимым.");}}
            }
            404 => {
                let enabled = !self.resume.borrow().ghost;
                self.configure_read(None, Some(enabled));
            }
            406 | 407 | 418 | 419 | 420 | 421 | 422 | 459 => self.notice_pref(id, None),
            423=>self.reading_safe_scene_toggle(),
            424=>self.chat_tabs_menu(),
            425=>self.reading_filter_menu(),
            408 => self.lock_configure(),
            409 => {self.close_settings();self.lock_app();},
            410 => self.toggle_draft_sync(),
            411 | 412 => {self.close_settings();self.resolve_draft_sync(id==411);},
            413 => {self.close_settings();self.restore_alternate_draft();},
            414=>self.autoload_settings(),
            415=>self.live_location_stop(),
            403 => {
                self.files.borrow_mut().pictures.clear();
                self.alert(
                    "Кэш изображений в памяти очищен. Файлы на диске и сообщения сохранены.",
                );
            }
            501 => self.show_settings(ACCOUNTS),
            505 => self.shortcut_settings(),
            605=>self.work_journal(),606=>self.work_settings(),607=>self.work_prune_routes(),608=>{self.close_settings();self.work_help_result();},
            601..=604 | 700..=731 => self.astra_action(id - 600),
            _ => {}
        }
    }
    pub unsafe fn apply_settings(&self, s: Settings) {
        let previous=self.preferences.replace(s);
        if previous.compact_density!=s.compact_density{
            if self.scroll.get()>0{
                let anchor=self.nav_scroll_anchor().or_else(||self.model.borrow().selected().and_then(|c|c.visible.get()));
                if let Some(c)=self.model.borrow().selected(){if anchor.is_some(){c.anchor.set(anchor);}}
            }
        }
        crate::visual_system::set_compact_density(s.compact_density);
        crate::visual_system::set_text_scale(s.text_scale);
        if previous.text_scale!=s.text_scale{self.update_fonts();crate::rich_layout::release_text_rasters();}
        self.audio_reconcile();
        crate::visual_system::refresh(s.theme);
        self.titlebar();
        self.apply_editor_format();
        if previous.sidebar_width!=s.sidebar_width||previous.text_scale!=s.text_scale{self.relayout();}else{self.visual_sync_axis();}
        InvalidateRect(self.editor,null(),1);
        InvalidateRect(self.search,null(),1);
        self.tray_sync();if s.build_quiet{self.files.borrow_mut().hide_targets();}self.autoload_enforce();
        self.model.borrow_mut().wallpaper = s.wallpaper;
        self.frame.borrow_mut().release();
        self.sync_motion();
        self.redraw();
    }
}
pub fn gear(g: Geo, x: i32, y: i32) -> bool {
    (g.side - 56..g.side - 12).contains(&x) && (7..49).contains(&y)
}
pub unsafe fn draw(p: &Pen, a: &App) {
    let g = p.g;
    let (side, x, w) = area(g);
    let tab = a.panel.tab.get();
    let hot = a.panel.hot();
    p.fill(0, 0, g.w + 2, g.h + 2, BASE);
    p.fill(0, 0, side, g.h + 2, PANEL);
    p.fill(side - 1, 0, 1, g.h + 2, 0x303030);
    if hot == 9 {
        p.pill(12, 15, side - 24, 48, 12, HOVER, PANEL);
    }
    p.text(16, 15, 42, 48, "\u{e72b}", ICON, WHITE, DT_CENTER);
    p.text(64, 15, side - 85, 48, "Настройки", TITLE, WHITE, 0);
    for (i, (icon, label)) in SECTIONS.iter().enumerate() {
        let y = 86 + i as i32 * 46;
        let active = tab == i + 1;
        if active || hot == i + 1 {
            p.pill(
                12,
                y,
                side - 24,
                42,
                11,
                if active { 0x333333 } else { 0x262626 },
                PANEL,
            );
        }
        let ink = if active { WHITE } else { 0xc2c2c2 };
        p.text(16, y, 42, 42, icon, ICON, ink, DT_CENTER);
        p.text(
            63,
            y,
            side - 80,
            42,
            label,
            if active { BOLD } else { SUB },
            ink,
            0,
        );
    }
    p.text(
        26,
        g.h - 52,
        side - 54,
        32,
        concat!("Hadal  ", env!("HADAL_BUILD")),
        SUB,
        GRAY,
        0,
    );
    let title = SECTIONS[tab - 1].1;
    p.text(x, 32, w - 42, 36, title, TITLE, WHITE, 0);
    let desc = match tab {
        ACCOUNTS => "Профили Telegram на этом компьютере",
        LOOK => "Фон, тема, анимация и ось канала",
        3 => "Автозагрузка изображений и память",
        ASTRA => "Личные уведомления из Codex",
        _ => "Сведения о клиенте и управление",
    };
    p.text(x, 69, w, 24, desc, SUB, GRAY, 0);
    if tab == LOOK {
        let offset=(a.panel.offset.get() as i32).min((appearance::CONTENT-(g.h-START-10)).max(0));
        a.panel.offset.set(offset as usize);
        let saved=SaveDC(p.dc);
        if saved!=0{
            let r=g.rect(x,START,w,g.h-START);
            IntersectClipRect(p.dc,r.left,r.top,r.right,r.bottom);
            appearance::draw(p,x,START-offset,w,a.preferences.get(),hot);
            RestoreDC(p.dc,saved);
        }
        return;
    }
    let rows = a.settings_rows();
    let count = visible(g);
    let first = a.panel.offset.get().min(rows.len().saturating_sub(count));
    a.panel.offset.set(first);
    for (i, item) in rows.iter().skip(first).take(count).enumerate() {
        let y = START + STEP * i as i32;
        let danger = matches!(item.id, 108 | 603);
        let fg = if danger { 0xff9a97 } else { WHITE };
        let bg = if item.id != 0 && hot == item.id {
            HOVER
        } else {
            ITEM
        };
        p.pill(x, y, w, 60, 13, bg, BASE);
        p.text(
            x + 7,
            y,
            42,
            60,
            item.icon,
            ICON,
            if danger { fg } else { 0xc8c8c8 },
            DT_CENTER,
        );
        let text_w = w - if item.checked.is_some() { 125 } else { 96 };
        p.text(x + 53, y + 7, text_w, 24, &item.label, NAME, fg, 0);
        p.text(x + 53, y + 31, text_w, 21, &item.detail, SUB, GRAY, 0);
        if let Some(on) = item.checked {
            let tone = if on { WHITE } else { 0x525252 };
            p.pill(x + w - 60, y + 19, 40, 22, 11, tone, bg);
            p.pill(
                x + w - if on { 40 } else { 57 },
                y + 22,
                16,
                16,
                8,
                if on { PANEL } else { WHITE },
                tone,
            );
        } else if item.id != 0 {
            p.text(
                x + w - 45,
                y,
                43,
                60,
                "\u{e76c}",
                TINY_ICON,
                GRAY,
                DT_CENTER,
            );
        }
    }
    if rows.len() > count {
        let track = count as i32 * STEP - 7;
        let thumb = (track * count as i32 / rows.len() as i32).max(20);
        let y = START + (track - thumb) * first as i32 / (rows.len() - count) as i32;
        p.pill(x + w + 10, y, 4, thumb, 2, 0x666666, BASE);
    }
}

impl App {
    pub(crate) fn accessible_settings(&self)->Vec<(usize,String,[i32;4],bool)>{
        let g=self.geo.get();let (s,left,w)=area(g);
        let mut out=vec![(9,"Назад".into(),[12,15,s-24,48],false)];
        for (i,(_,label)) in SECTIONS.iter().enumerate(){
            out.push((i+1,(*label).into(),[12,86+i as i32*46,s-24,46],self.panel.tab.get()==i+1));
        }
        if self.panel.tab.get()==LOOK{
            let offset=(self.panel.offset.get() as i32).min((appearance::CONTENT-(g.h-START-10)).max(0));
            let prefs=self.preferences.get();
            for (id,label,mut rect) in appearance::accessible_items(left,START-offset,w){
                let bottom=(rect[1]+rect[3]).min(g.h);
                rect[1]=rect[1].max(START);rect[3]=bottom-rect[1];if rect[3]<=0{continue}
                let (label,checked)=match id{
                    303=>(label.into(),prefs.motion),
                    430=>(format!("{label}: {}",match prefs.theme{0=>"По Windows",1=>"Тёмная монохромная",_=>"Светлая монохромная"}),false),
                    431=>(format!("{label}: {}",if prefs.wide_channel{"850 DIP"}else{"590 DIP"}),prefs.wide_channel),
                    436=>(format!("{label}: {}",if prefs.center_chats{"850 DIP по центру"}else{"Свободная ширина"}),prefs.center_chats),
                    432=>(format!("{label}: {}%",prefs.text_scale),false),433=>(format!("{label}: {} DIP, нажать для сброса",self.geo.get().side),false),434=>(format!("{label}: {}",crate::visual_data::profile_label(prefs.resource_profile)),false),435=>(format!("{label}: скрыть окно и приостановить автоматические медиа"),prefs.build_quiet),
                    _=>(label.into(),prefs.wallpaper as usize==id-300),
                };
                out.push((id,label,rect,checked));
            }
        }else{
            for (i,item) in self.settings_rows().into_iter().skip(self.panel.offset.get()).take(visible(g)).enumerate(){
                out.push((item.id,format!("{} — {}",item.label,item.detail),[left,START+i as i32*STEP,w,60],item.checked.unwrap_or(false)));
            }
        }
        out
    }
}
