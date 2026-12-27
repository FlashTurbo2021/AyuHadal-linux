//! Settings share the main window, but never the chat's edit controls or hit map.
use super::*;
use crate::profiles::{Profile, Settings};
mod layout;
mod palettes;
mod wallpapers;
mod chat;
mod privacy;
mod notification_chats;
mod notice_dialog;
mod quiet;
#[cfg(test)]
pub(crate) unsafe fn test_window_snapshot(h: HWND, name: &str) {
    notice_dialog::snapshot(h, name);
}
#[cfg(test)]
mod tests;
use layout::{area, Layout, START};
const SECTIONS: [(&str, &str); 6] = [
    ("\u{e77b}", "Аккаунты"),
    ("\u{e790}", "Оформление"),
    ("\u{e896}", "Данные и чтение"),
    ("\u{ea80}", "Астра и MCP"),
    ("\u{e946}", "О приложении"),
    ("\u{ea8f}", "Уведомления"),
];
pub const ACCOUNTS: usize = 1;
pub const LOOK: usize = 2;
pub const ASTRA: usize = 4;
pub const NOTICES: usize = 6;
// Stable tab IDs preserve shortcuts, settings search and saved selection.
// Visual order follows how frequently a person needs the controls.
const SECTION_ORDER:[usize;6]=[ACCOUNTS,NOTICES,LOOK,3,ASTRA,5];
fn adjacent_section(tab:usize,delta:i32)->usize{let i=SECTION_ORDER.iter().position(|v|*v==tab).unwrap_or(0)as i32;SECTION_ORDER[(i+delta).rem_euclid(SECTION_ORDER.len()as i32)as usize]}
#[derive(Default)]
pub struct Panel {
    pub(crate) tab: Cell<usize>,
    hot: Cell<usize>,
    offset: Cell<usize>,
    offsets:RefCell<std::collections::BTreeMap<usize,usize>>,
    last_tab:Cell<usize>,
    scroll_drag:Cell<Option<i32>>,
    layout:RefCell<Layout>,
    notice_query:RefCell<notification_chats::Request>,
    list: RefCell<Vec<Profile>>,
    detail_tip:RefCell<DetailTip>,
    autostart:RefCell<Option<Result<crate::autostart::Mode,String>>>,
}
#[derive(Default)]struct DetailTip{hwnd:HWND,owner:HWND,active:bool,text:Vec<u16>}
impl Drop for DetailTip{fn drop(&mut self){unsafe{if !self.hwnd.is_null(){DestroyWindow(self.hwnd);}}}}
impl DetailTip{
 unsafe fn info(&mut self)->windows_sys::Win32::UI::Controls::TTTOOLINFOW{use windows_sys::Win32::UI::Controls::*;let mut t:TTTOOLINFOW=zeroed();t.cbSize=size_of::<TTTOOLINFOW>() as u32;t.uFlags=TTF_TRACK|TTF_ABSOLUTE;t.hwnd=self.owner;t.uId=1;t.lpszText=self.text.as_mut_ptr();t}
 unsafe fn hide(&mut self){use windows_sys::Win32::UI::Controls::*;if self.active&&!self.hwnd.is_null(){let mut t=self.info();SendMessageW(self.hwnd,TTM_TRACKACTIVATE,0,(&mut t as *mut TTTOOLINFOW)as isize);SendMessageW(self.hwnd,TTM_DELTOOLW,0,(&mut t as *mut TTTOOLINFOW)as isize);}self.active=false;self.text.clear();}
 unsafe fn show(&mut self,owner:HWND,text:&str,point:POINT,dpi:i32){use windows_sys::Win32::UI::Controls::*;if self.active&&self.owner==owner&&self.text==accounts::wide(text){return}self.hide();if self.hwnd.is_null(){self.hwnd=CreateWindowExW(WS_EX_TOPMOST,w!("tooltips_class32"),null(),WS_POPUP|TTS_ALWAYSTIP|TTS_NOPREFIX,0,0,0,0,owner,null_mut(),GetModuleHandleW(null()),null());self.owner=owner;crate::visual_system::native_theme(self.hwnd);}
 if self.hwnd.is_null(){return}self.text=accounts::wide(text);let mut t=self.info();if SendMessageW(self.hwnd,TTM_ADDTOOLW,0,(&mut t as *mut TTTOOLINFOW)as isize)==0{return}
 self.active=true;SendMessageW(self.hwnd,TTM_SETMAXTIPWIDTH,0,scale(420,dpi)as isize);SendMessageW(self.hwnd,TTM_TRACKPOSITION,0,((point.x as u16 as usize)|((point.y as u16 as usize)<<16))as isize);SendMessageW(self.hwnd,TTM_TRACKACTIVATE,1,(&mut t as *mut TTTOOLINFOW)as isize);
 }
}
#[derive(PartialEq,Eq)]
struct Item {
    id: usize,
    icon: &'static str,
    label: String,
    detail: String,
    checked: Option<bool>,
    section:bool,
}
fn row(id: usize, icon: &'static str, label: &str, detail: &str) -> Item {
    Item {
        id,
        icon,
        label: label.to_owned(),
        detail: detail.to_owned(),
        checked: None,section:false,
    }
}
fn settings_max(g:Geo,content:i32)->i32{(content-(g.h-START-10).max(0)).max(0)}
fn settings_thumb(g:Geo,max:i32,offset:i32)->(i32,i32){
    let h=(g.h-START-10).max(1);if max<=0{return(START,h)}
    let size=(i64::from(h)*i64::from(h)/(i64::from(h)+i64::from(max)))as i32;let size=size.clamp(24.min(h),h);
    (START+((i64::from(h-size)*i64::from(offset.clamp(0,max))+i64::from(max)/2)/i64::from(max))as i32,size)
}
fn settings_drag_offset(g:Geo,max:i32,y:i32,grab:i32)->i32{let (_,size)=settings_thumb(g,max,0);let travel=(g.h-START-10-size).max(0);if travel==0{return 0}
    let pos=(y-grab-START).clamp(0,travel);((i64::from(pos)*i64::from(max)+i64::from(travel)/2)/i64::from(travel))as i32
}
fn grouped(tab:usize,mut rows:Vec<Item>)->Vec<Item>{
    let groups:&[(&str,&[usize])]=match tab{
        3=>&[
            ("Ввод и сообщения",&[405,410,455,780]),
            ("Открытый чат",&[810,811,812,813,814,815,816,817]),
            ("Окно и запуск",&[468,469,416,417]),
            ("Медиа и память",&[401,402,448,435,414,403]),
            ("Приватность и доступ",&[404,407,408,409,415,465]),
            ("Вкладки и отправка",&[424,781,783]),
            ("Хранилище и передачи",&[450,451,452,454,782]),
            ("Персонализация",&[460,456,457]),
        ],
        NOTICES=>&[
            ("Баннеры и звук",&[466,406,476,459,418]),
            ("Время и исключения",&[419,420,422,467]),
            ("Windows и фоновый режим",&[470,471,475,421]),
            ("Проверка и диагностика",&[473,472,474]),
        ],
        5=>&[
            ("Обновление",&[506]),
            ("Диагностика",&[508,510,511]),
            ("Сведения и управление",&[507,509,504,505]),
        ],
        _=>return rows,
    };
    let mut out=vec![];if tab==5{if let Some(i)=rows.iter().position(|r|r.id==0){out.push(rows.remove(i));}}
    for (title,ids) in groups{let mut items=vec![];for id in *ids{if let Some(i)=rows.iter().position(|r|r.id==*id){items.push(rows.remove(i));}}
        if !items.is_empty(){
            let mut heading=row(0,"",title,"");
            if matches!(items[0].id,810..=817)&&!items[0].detail.is_empty(){
                heading.label.push_str(" · ");
                heading.label.push_str(&items[0].detail);
            }
            heading.section=true;
            out.push(heading);
            out.extend(items);
        }
    }
    out.extend(rows);out
}
impl Panel {
    pub fn open(&self) -> bool {
        self.tab.get() != 0
    }
    pub fn hot(&self) -> usize {
        self.hot.get()
    }
    pub fn last_tab(&self)->usize{let tab=self.last_tab.get();if (1..=SECTIONS.len()).contains(&tab){tab}else{LOOK}}
    pub fn reset(&self) {
        unsafe{self.detail_tip.borrow_mut().hide();}
        let tab=self.tab.get();if tab!=0{self.last_tab.set(tab);self.offsets.borrow_mut().insert(tab,self.offset.get());}
        self.scroll_drag.set(None);
        self.tab.set(0);
        self.hot.set(0);
        appearance::release_stills();
        self.layout.take();
        self.list.borrow_mut().clear();
    }
}
impl App {
    fn settings_rows_for(&self,tab:usize) -> Vec<Item> {
        let mut rows = Vec::new();
        let m = self.model.borrow();
        match tab {
            ACCOUNTS => {
                let active = self.profile();
                let mut header=row(0,"","Профили на этом устройстве","");
                header.section=true;
                rows.push(header);
                let background=if m.stream {Vec::new()}else{self.background_rows()};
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
                        background.iter().find(|(p,_)|p==account).map(|(_,status)|status.clone()).unwrap_or_else(||format!("{tag} · Не подключён"))
                    };
                    let name=if m.stream {format!("Профиль {}",i+1)}else{account.name.clone()};
                    rows.push(row(
                        1000 + i,
                        if current { "\u{e73e}" } else { "\u{e77b}" },
                        &name,
                        &detail,
                    ));
                }
                if m.ready&&!m.bot&&!m.stream{rows.push(row(120,"\u{e717}","Журнал звонков","Голосовые и видеозвонки Telegram"));}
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
                    "Телефон, QR-код или настройка прокси",
                ));
                rows.push(row(
                    102,
                    "\u{e99a}",
                    "Подключить бота",
                    "Вход по токену от @BotFather",
                ));
                if active.is_some() || m.demo {
                    rows.push(row(
                        107,
                        "\u{e8a7}",
                        "Выбор другого профиля",
                        "Вернуться ко входу и сохранить сеанс",
                    ));
                }
                if m.ready && m.bot && !m.stream {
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
            LOOK => {
                let s=self.preferences.get();
                wallpapers::rows(&mut rows,s);
                rows.push(row(430,"\u{e790}","Тема приложения",&appearance::label(430,appearance::value(s,430))));
                palettes::rows(&mut rows, s);
                let mut motion=row(303,"\u{e768}","Анимация интерфейса",appearance::motion_detail(s));
                motion.checked=Some(s.motion);
                rows.push(motion);
                for (id,icon,label) in [
                    (432,"\u{e8e9}","Размер текста"),
                    (434,"\u{e945}","Расход ресурсов"),
                ] {
                    rows.push(row(id,icon,label,&appearance::label(id,appearance::value(s,id))));
                }
                rows.push(row(784,"\u{e713}","Профили спокойной работы","Готовые настройки для работы, игр и трансляций"));
                let mut transfer=row(0,"","Перенос настроек","");
                transfer.section=true;
                rows.push(transfer);
                rows.push(row(456,"","Экспорт интерфейса","Обои, палитра и сочетания клавиш в JSON"));
                rows.push(row(457,"\u{e896}","Импорт интерфейса","Предпросмотр и выбор настроек из файла"));
                let mut position=row(0,"","Расположение","");
                position.section=true;
                rows.push(position);
                for (id,icon,label) in [
                    (433,"\u{e8a4}","Ширина списка чатов"),
                    (436,"\u{e8e3}","Расположение чатов"),
                    (431,"\u{e8fd}","Ширина постов"),
                ] {
                    rows.push(row(id,icon,label,&appearance::label(id,appearance::value(s,id))));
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
                use crate::hotkey_data::{Action,DEFAULT};
                let enter_detail=if s.hotkeys.0[Action::Send as usize]!=DEFAULT {
                    if s.hotkeys.chord(Action::Send,s.ctrl_enter)==0 {
                        "Отправка с клавиатуры отключена в разделе «Настроить сочетания»".into()
                    } else {
                        format!("Личное сочетание {} имеет приоритет над этим правилом",self.shortcut_label(Action::Send))
                    }
                }else if s.ctrl_enter{
                    "Enter переносит строку. Ctrl+Enter отправляет сообщение".into()
                }else if s.hotkeys.chord(Action::Newline,s.ctrl_enter)==0{
                    "Enter отправляет сообщение. Сочетание для переноса строки отключено".into()
                }else{
                    format!("Enter отправляет сообщение. {} переносит строку",self.shortcut_label(Action::Newline))
                };
                let mut enter = row(
                    405,
                    "\u{e72a}",
                    "Отправлять по Ctrl+Enter",
                    &enter_detail,
                );
                enter.checked = Some(s.ctrl_enter);
                rows.extend([avatars, previews, enter]);
                let mut emoji_sound=row(448,"","Звуки анимированных эмодзи","Только после нажатия на эмодзи, если включена анимация");emoji_sound.checked=Some(s.emoji_sound);rows.push(emoji_sound);
                let mut density=row(460,"\u{e8fd}","Компактный вид","Уменьшить отступы между чатами и сообщениями, сохранив размер текста");density.checked=Some(s.compact_density);rows.push(density);
                rows.push(row(455,"","Настроить сочетания","Горячие клавиши и проверка конфликтов"));
                let mut mouse_reply=row(780,"","Быстрый ответ мышью","Двойной щелчок по краю — ответ, по тексту — реакция");mouse_reply.checked=Some(s.quick_reply_mouse);rows.push(mouse_reply);
                rows.push(row(456,"","Экспорт интерфейса","Сохранить оформление и сочетания в JSON без личных данных"));
                rows.push(row(457,"","Импорт интерфейса","Предпросмотр и выбор применяемых настроек"));
                rows.extend(self.chat_settings_links(&m));
                let startup=self.panel.autostart.borrow().clone().unwrap_or_else(||Err("Недоступно".into()));
                let mut autostart=row(468,"\u{e7e8}","Запускать с Windows",if startup.is_err(){"Запись автозапуска недоступна или принадлежит другой копии"}else{"Открывать Hadal при входе, если Windows разрешает автозагрузку"});
                autostart.checked=startup.as_ref().ok().map(|m|*m!=crate::autostart::Mode::Off);rows.push(autostart);
                if let Ok(mode)=startup{if mode!=crate::autostart::Mode::Off{let mut tray_start=row(469,"\u{e921}","Начинать свёрнутым","При запуске показывать только значок в трее");tray_start.checked=Some(mode==crate::autostart::Mode::Tray);rows.push(tray_start);}}
                let mut minimize=row(416,"\u{e921}","Сворачивать в трей","По кнопке «Свернуть» скрывать окно и оставаться на связи");minimize.checked=Some(s.minimize_to_tray);rows.push(minimize);
                let mut close=row(417,"\u{e8bb}","Закрывать в трей","Чтобы завершить Hadal, выбери «Выход» в меню значка");close.checked=Some(s.close_to_tray);rows.push(close);
                rows.extend([row(450,"","Локальные сообщения","Сохранённые сообщения и черновики доступны для чтения"),row(451,"","Папки сохранения","Предлагать папку по типу файла или чату"),row(452,"","Локальная статистика","Свои отправки, загрузки и кэш")]);
                rows.push(row(454,"","Менеджер передач","Загрузки, сохранение, поиск и история текущего профиля"));
                rows.push(row(414,"\u{e896}","Локальная автозагрузка",&self.autoload_label()));
                let mut pause=row(435,"","Пауза для медиа","Приостановить автозагрузку, анимацию и показ миниатюр");pause.checked=Some(s.build_quiet);rows.push(pause);
                rows.push(row(782,"","Локальная резервная копия","Заметки, безопасные черновики и вкладки · шифрование паролем"));
                if m.ready&&!m.bot&&!m.stream{rows.push(row(781,"","Наборы рабочего пространства","Сохранить или вернуть вкладки и позицию проекта"));rows.push(row(783,"","Очередь офлайн-отправок","Проверить и явно отправить сохранённые задания"));}
                if self.live_location_active(){rows.push(row(415,"\u{e707}","Остановить живую геопозицию",&if m.stream{"Трансляция активна".into()}else{self.live_location_label()}));}
                if m.ready {
                    let r = self.resume.borrow();
                    let mut hide = row(
                        407,
                        "\u{e72e}",
                        "Скрыть список и уведомления",
                        "При трансляции открытая переписка и поле ввода остаются видны",
                    );
                    hide.checked = Some(r.notices.stream);
                    rows.push(hide);
                    if !m.bot{rows.push(row(424,"","Вкладки чатов","Найти чат или тему и открыть во вкладке"));}
                    if !m.bot{rows.push(row(465,"","Уведомления","Настроить звук, расписание и исключения"));}
                }
                if m.ready && !m.bot {
                    let mut sync=row(410,"\u{e895}","Синхронизация черновиков","Передавать в Telegram только текст с форматированием");
                    sync.checked=Some(self.resume.borrow().draft_sync.enabled);rows.push(sync);
                    let mut ghost = row(
                        404,
                        "\u{e72e}",
                        "Невидимка",
                        "Не отправлять отметки о прочтении чатов. Просмотр истории может быть виден её автору. Исключения для чатов доступны в их меню",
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
            NOTICES=>{
                if !m.ready {
                    rows.push(row(501,"\u{e77b}","Подключить личный аккаунт","Уведомления настраиваются отдельно для каждого профиля"));
                }else if m.bot {
                    rows.push(row(501,"\u{e77b}","Перейти в личный аккаунт","Уведомления Hadal недоступны для профиля бота"));
                }else if self.resume.borrow().load_failed {
                    rows.push(row(477,"\u{e72c}","Повторить загрузку настроек","Не удалось прочитать локальные данные. Аккаунт останется открытым"));
                }else if !self.resume.borrow().loaded {
                    rows.push(row(0,"\u{e823}","Загружаем настройки уведомлений","Читаем локальные данные этого аккаунта"));
                }else{
                    let r=self.resume.borrow();
                    rows.push(row(466,"\u{e946}","Состояние и диагностика",&self.notice_settings_status(&m,&r.notices)));
                    let mut diag=row(472,"\u{e946}","Собирать диагностику","Только обезличенные счётчики и последние 128 причин в памяти");diag.checked=Some(r.notices.diagnostic);rows.push(diag);
                    rows.push(row(473,"\u{ea8f}","Проверить уведомления","Показать пример на этом устройстве без отправки в Telegram"));
                    if r.notices.diagnostic{rows.push(row(474,"\u{e8c8}","Экспортировать диагностику","Обезличенный JSON в буфер обмена"));}
    let mut banners = row(
        406,
        "\u{ea8f}",
        "Разрешить баннеры",
        "Левая кнопка открывает чат, правая закрывает баннер",
    );
    banners.checked = Some(r.notices.enabled);
    rows.push(banners);
    rows.push(row(476,"\u{e823}","Время показа уведомлений",&format!("{} · скрывать при открытии Hadal или нажатии",r.notices.popup_time.display())));
                    let mut system=row(470,"\u{ea8f}","Центр уведомлений Windows","Сохранять уведомления в Windows. Баннеры показывает Hadal");
                    system.checked=Some(r.notices.system);rows.push(system);
                    let mut reply=row(471,"\u{e72a}","Быстрый ответ из уведомления","Запрашивать подтверждение перед отправкой, не открывая чат");
                    reply.checked=Some(r.notices.quick_reply);rows.push(reply);
                    let mut background=row(475,"\u{e77b}","Уведомления этого аккаунта в фоне","Отдельное разрешение · до двух дополнительных сеансов · без текста сообщений");background.checked=Some(self.background.borrow().opted);rows.push(background);
    let mut signal=row(459,"\u{e767}","Звук новых уведомлений","Если Telegram и Windows разрешают звук");signal.checked=Some(r.notices.signal);rows.push(signal);
    let mut content=row(418,"\u{e8bd}","Содержание уведомлений","Имена и текст с разрешения Telegram. Защищённые данные скрыты");content.checked=Some(r.notices.content);rows.push(content);
    let quiet=r.notices.quiet.map(|q|format!("{} · время Windows",q.display())).unwrap_or_else(||"Выключены · настроить расписание".into());rows.push(row(419,"\u{e823}","Тихие часы",&quiet));
    let mut selected=row(420,"\u{e8b5}","Только выбранные чаты","Если список пуст, баннеры и группы событий отключены");selected.checked=Some(r.notices.only_selected);rows.push(selected);
    rows.push(row(422,"\u{e8a7}","Выбранные чаты",&format!("Выбрано {} · поиск по всем папкам",r.notices.count())));
    let mut grouped=row(421,"\u{e8bd}","Группы уведомлений в трее","Приглушённый индикатор событий отдельно от общего счётчика непрочитанных");grouped.checked=Some(r.notices.grouped_tray);rows.push(grouped);
                    rows.push(row(467,"\u{e713}","Правила Telegram","Звуки, заглушённые чаты, исключения и категории"));
                }
            }
            ASTRA => self.astra_settings_rows(&m,&mut rows),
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
                rows.push(row(508,"\u{e946}","Профиль производительности (30 с)",if profile_status==1 {
                    "Идёт сбор показателей"
                } else {
                    "Собирать показатели без текста и идентификаторов. Экспорт вручную"
                }));
                if profile_status==2 {
                    rows.push(row(510,"\u{e8b5}","Экспорт профиля в JSON","Только локальная статистика без личных данных"));
                }
                if crate::startup_timing::available() {
                    rows.push(row(511,"\u{e946}","Экспорт замеров запуска","Длительность каждого этапа запуска на этом устройстве"));
                }
                let (label,detail)=self.update_setting();
                rows.push(row(506,"\u{e896}",&label,&detail));
                rows.push(row(
                    0,
                    "\u{e8f2}",
                    "О клиенте",
                    "Неофициальный клиент Telegram · TDLib 1.8.72",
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
                    "Справка по клавишам",
                    "Действующие горячие клавиши для чатов, файлов и настроек",
                ));
            }
            _ => {}
        }
        grouped(tab,rows)
    }
    pub(crate) fn settings_search_entries(&self)->Vec<(usize,usize,String,String)>{
        let mut out=vec![];
        for tab in SECTION_ORDER{
            let section=SECTIONS[tab-1].1;
            let mut rows=self.settings_rows_for(tab);
            if tab==LOOK {
                for (id,kind,label) in appearance::gallery() {
                    let detail=if kind==0{"Однотонный фон"}else{"Обои для чатов · статичные или живые"};
                    rows.push(row(id,"",label,detail));
                }
            }
            for item in rows.into_iter().filter(|r|r.id!=0&&r.id<1000&&!(700..=731).contains(&r.id)&&!(tab==3&&matches!(r.id,456|457))){
                out.push((tab,item.id,item.label,format!("Настройки · {section} · {}",item.detail)));
            }
        }
        out
    }
    pub(crate) unsafe fn settings_jump(&self,tab:usize,id:usize){
        self.show_settings(tab);
        if self.panel.tab.get()!=tab{return}
        let wallpaper=if tab==LOOK{appearance::wallpaper(id)}else{None};
        let id=if wallpaper.is_some(){appearance::GALLERY}else{id};
        let page=self.settings_layout(true);
        if let Some([_,top,_,h])=page.target(id){
            let g=self.geo.get();
            let extent=g.h-START-10;
            let mut offset=top-(extent-h).max(0)/4;
            if matches!(id,810..=817){
                if let Some((_,[_,title,_,_]))=page.rows().take_while(|(_,r)|r[1]<top).filter(|(r,_)|r.section).last(){
                    if top+h-title<=extent{offset=offset.min(title);}
                }
            }
            self.panel.offset.set(offset.clamp(0,settings_max(g,page.height))as usize);
            self.panel.hot.set(id);
            drop(page);
            self.redraw();
            if let Some(kind)=wallpaper{self.pick_wallpaper(kind);}
        }
    }
    pub unsafe fn panel_next(&self, n: i32) {
        self.show_settings(adjacent_section(self.panel.tab.get(),n));
    }
    pub unsafe fn show_settings(&self, tab: usize) {
        self.settings_tip_hide();
        if self.busy.get() || !(1..=SECTIONS.len()).contains(&tab) {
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
        if tab==3{self.panel.autostart.replace(Some(std::env::current_exe().map_err(|e|e.to_string()).and_then(|p|crate::autostart::mode(&p))));}
        if self.contact_is_open(){self.contact_close();}
        self.picker_close();
        let previous=self.panel.tab.get();if previous!=0{self.panel.offsets.borrow_mut().insert(previous,self.panel.offset.get());}
        if previous==LOOK && tab!=LOOK {appearance::release_stills();}
        self.panel.tab.set(tab);self.panel.last_tab.set(tab);
        self.panel.layout.take();
        self.panel.hot.set(0);
        self.panel.offset.set(self.panel.offsets.borrow().get(&tab).copied().unwrap_or(0));
        self.discard_context();
        ShowWindow(self.search, SW_HIDE);
        self.refresh_ui();
        SetFocus(self.hwnd);
    }
    pub unsafe fn close_settings(&self) {
        self.settings_scroll_release();self.panel.reset();
        self.sync_search_visibility();
        self.refresh_ui();
        if self.show_editor() {
            SetFocus(self.editor);
        }
        self.viewed();
    }
    pub fn settings_hit(&self,x:i32,y:i32)->usize{
        let g=self.geo.get();
        if let Some((id,_))=layout::header(g,self.call_control_visible()).find(|(_,r)|crate::composer_geometry::contains(*r,x,y)) {return id}
        let (_,left,w)=area(g);
        if !(left..left+w).contains(&x)||y<START||y>=g.h-10{return 0}
        let page=self.settings_layout(false);
        page.hit(x-left,y-START+page.offset(self))
    }
    fn settings_scroll_max(&self)->i32{
        settings_max(self.geo.get(),self.settings_layout(false).height)
    }
    unsafe fn settings_scroll_to(&self,offset:usize){
        if self.panel.offset.replace(offset)==offset{return}
        self.settings_tip_hide();
        let g=self.geo.get();
        let (_,x,w)=area(g);
        let hot=self.panel.hot.replace(0);
        if let Some((_,[x,y,w,h]))=layout::header(g,self.call_control_visible()).find(|(id,_)|*id==hot){
            InvalidateRect(self.hwnd,&g.rect(x,y,w,h),0);
        }
        InvalidateRect(self.hwnd,&g.rect(x,START,w+16,g.h-START),0);
    }
    pub unsafe fn settings_scroll(&self,delta:i32){
        let next=self.panel.offset.get() as i32-delta.signum()*56;
        self.settings_scroll_to(next.clamp(0,self.settings_scroll_max())as usize);
    }
    pub(crate) unsafe fn settings_page(&self,delta:i32){
        let step=(self.geo.get().h-START-30).max(56);
        let next=self.panel.offset.get()as i32-delta.signum()*step;
        self.settings_scroll_to(next.clamp(0,self.settings_scroll_max())as usize);
    }
    pub(crate) fn settings_scroll_hit(&self,x:i32,y:i32)->bool{
        if !self.panel.open(){return false}
        let g=self.geo.get();
        let (_,left,w)=area(g);
        (left+w+4..(left+w+22).min(g.w)).contains(&x)&&(START..g.h-10).contains(&y)&&self.settings_scroll_max()>0
    }
    pub(crate) unsafe fn settings_scroll_press(&self,x:i32,y:i32)->bool{
        if self.busy.get()||!self.settings_scroll_hit(x,y){return false}
        let g=self.geo.get();let max=self.settings_scroll_max();
        let (top,h)=settings_thumb(g,max,self.panel.offset.get()as i32);let grab=if (top..top+h).contains(&y){y-top}else{h/2};
        self.panel.scroll_drag.set(Some(grab));SetCapture(self.hwnd);self.settings_scroll_move(y);true
    }
    pub(crate) unsafe fn settings_scroll_move(&self,y:i32)->bool{let Some(grab)=self.panel.scroll_drag.get()else{return false};if !self.panel.open(){self.settings_scroll_release();return false}
        let g=self.geo.get();let max=self.settings_scroll_max();let offset=settings_drag_offset(g,max,y,grab)as usize;
        self.settings_scroll_to(offset);true
    }
    pub(crate) unsafe fn settings_scroll_release(&self)->bool{if self.panel.scroll_drag.replace(None).is_some(){if GetCapture()==self.hwnd{ReleaseCapture();}true}else{false}}
    pub(crate) unsafe fn picker_tip_at(&self,text:&str,x:i32,y:i32){let g=self.geo.get();let mut pt=POINT{x:g.s(x+4),y:g.s(y+18)};ClientToScreen(self.hwnd,&mut pt);self.panel.detail_tip.borrow_mut().show(self.hwnd,text,pt,g.dpi);}
    pub(crate) unsafe fn settings_tip_hide(&self){self.panel.detail_tip.borrow_mut().hide();}
    pub(crate) unsafe fn settings_focus_detail(&self,id:usize){
        self.settings_tip_hide();
        if !self.panel.open()||self.locked.get(){return}
        let g=self.geo.get();
        if let Some((_,[x,y,w,h]))=layout::header(g,self.call_control_visible()).find(|(target,_)|*target==id) {
            let text=match id {
                layout::PICK_SECTION=>"Все разделы настроек",
                777 if w==44=>"Поиск настроек",
                9 if area(g).0==0=>"Закрыть настройки",
                _=>return,
            };
            self.show_sidebar_detail([x,y+h],text);
            return
        }
        let s=self.preferences.get();
        let explanation=appearance::explanation(id,s);
        if explanation.is_empty()&&!matches!(id,410|810..=817){return}
        let page=self.settings_layout(false);
        let Some((item,[x,y,_,h]))=page.visible(g,page.offset(self)).find(|(item,_)|item.id==id)else{return};
        let text=match id{
            410=>format!("{} · {}\r\nФайлы и незавершённые правки остаются на этом устройстве",item.label,item.detail),
            810..=817=>format!("{} · {}",item.label,item.detail),
            _=>format!("{} · {}\r\n{explanation}",item.label,item.detail),
        };
        drop(page);
        self.show_sidebar_detail([x+56,y+h],&text);
    }
    unsafe fn sidebar_title_tip(&self,x:i32,y:i32){
        let Some((point,text))=crate::sidebar_layout::detail(self,x,y,None) else{self.settings_tip_hide();return};
        self.show_sidebar_detail(point,&text);
        let mut event:TRACKMOUSEEVENT=zeroed();event.cbSize=size_of::<TRACKMOUSEEVENT>()as u32;
        event.dwFlags=TME_LEAVE;event.hwndTrack=self.hwnd;TrackMouseEvent(&mut event);
    }
    pub(crate) unsafe fn sidebar_focus_detail(&self,key:&str,[x,y,w,h]:[i32;4]){
        self.settings_tip_hide();
        if let Some((point,text))=crate::sidebar_layout::detail(self,x+w/2,y+h/2,Some(key)){
            self.show_sidebar_detail(point,&text);
        }
    }
    unsafe fn show_sidebar_detail(&self,[x,y]:[i32;2],text:&str){
        let g=self.geo.get();let mut point=POINT{x:g.s(x),y:g.s(y)};
        ClientToScreen(self.hwnd,&mut point);
        self.panel.detail_tip.borrow_mut().show(self.hwnd,text,point,g.dpi);
    }
    pub unsafe fn pointer(&self, x: i32, y: i32) {
        if !self.panel.open(){self.sidebar_title_tip(x,y);return}
        let hit = self.settings_hit(x,y);
        let previous=self.panel.hot.replace(hit);
        if previous != hit {
            self.settings_focus_detail(hit);
            let mut event:TRACKMOUSEEVENT=zeroed();
            event.cbSize=size_of::<TRACKMOUSEEVENT>()as u32;
            event.dwFlags=TME_LEAVE;
            event.hwndTrack=self.hwnd;
            TrackMouseEvent(&mut event);
            let g=self.geo.get();
            let invalid=|[x,y,w,h]:[i32;4]|{InvalidateRect(self.hwnd,&g.rect(x,y,w,h),0);};
            for (id,rect) in layout::header(g,self.call_control_visible()){
                if id==previous||id==hit {invalid(rect);}
            }
            if previous>9 || hit>9 {
                let page=self.settings_layout(false);
                for (r,rect) in page.visible(g,page.offset(self)) {
                    if r.id==previous||r.id==hit {invalid(rect);}
                }
            }
        }
    }
    pub unsafe fn settings_click(&self, id: usize) {
        self.settings_tip_hide();
        if self.locked.get()||self.busy.get(){return}
        if !self.settings_privacy_permits(id){return}
        match id {
            1..=6 => self.show_settings(id),
            465 => self.show_settings(NOTICES),
            777=> self.settings_palette(),
            layout::PICK_SECTION=>self.settings_section_menu(),
            810..=817=>self.chat_settings_action(id),
            477=>self.retry_profile_load(),
            609=>self.retry_mcp_state(),
            781=>self.workspace_sets_menu(),
            782=>self.portable_backup_menu(),
            783=>self.offline_queue_menu(),
            784=>self.scenario_presets_menu(),
            468|469=>{use crate::autostart::Mode;match std::env::current_exe().map_err(|e|e.to_string()).and_then(|p|crate::autostart::mode(&p).and_then(|on|crate::autostart::set(&p,if id==468{if on==Mode::Off{Mode::Tray}else{Mode::Off}}else if on==Mode::Tray{Mode::Window}else{Mode::Tray}))){Ok(())=>{self.panel.autostart.replace(Some(std::env::current_exe().map_err(|e|e.to_string()).and_then(|p|crate::autostart::mode(&p))));self.redraw();},Err(e)=>self.alert(&e)}},
            466=>self.notice_diagnostics(),
            473=>self.notice_test(),
            474=>self.notice_diag_export(),
            467=>{self.close_settings();self.open_server_settings();},
            9 => self.close_settings(),
            120=>{self.close_settings();self.call_log_open();},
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
            450=>{self.close_settings();self.offline_inbox();},
            451=>{self.close_settings();self.save_rules();},
            452=>{self.close_settings();self.local_file_stats();},
            454=>{self.close_settings();self.transfer_manager();},
            101 | 102 | 107 | 108 | 504 => {
                self.close_settings();
                self.account_action((id % 100) as u8);
            }
            109 => {self.close_settings(); self.open_own_profile();}
            110 => {let g=self.geo.get();let anchor=self.accessible_settings().into_iter().find(|row|row.0==110).map(|row|(row.2[0]+row.2[2]/2,row.2[1]+row.2[3])).unwrap_or((crate::sidebar_layout::RAIL,g.h-80));self.close_settings(); self.proxy_settings_at(anchor.0,anchor.1);}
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
            palettes::PALETTE | palettes::ACCENT => self.pick_colors(id),
            appearance::GALLERY=>self.pick_wallpaper(self.preferences.get().wallpaper),
            appearance::MOVEMENT if self.preferences.get().wallpaper==0=>self.pick_wallpaper(0),
            430..=434 | 436 | appearance::INTENSITY | appearance::SPEED => self.settings_select_value(id),
            300..=316 | appearance::MOVEMENT | 435 | 448 | 460 | 401 | 402 | 405 | 416 | 417 | 780 => {
                let mut s = self.preferences.get();
                match id {
                    303 => s.motion = !s.motion,
                    appearance::MOVEMENT=>s.wallpaper_animated=!s.wallpaper_animated,
                    448=>s.emoji_sound=!s.emoji_sound,
                    460=>s.compact_density=!s.compact_density,
                    435=>s.build_quiet=!s.build_quiet,
                    405 => s.ctrl_enter = !s.ctrl_enter,
                    780=>s.quick_reply_mouse=!s.quick_reply_mouse,
                    416=>s.minimize_to_tray=!s.minimize_to_tray,417=>s.close_to_tray=!s.close_to_tray,
                    401 => s.avatars = !s.avatars,
                    402 => s.thumbnails = !s.thumbnails,
                    _ => {
                        let Some(kind) = appearance::wallpaper(id) else { return };
                        s.wallpaper = kind;
                        s.wallpaper_light=true;
                    }
                }
                if s==self.preferences.get(){return}
                if let Err(e) = profiles::save_settings(s) {
                    self.alert(&e);
                    return;
                }
                if appearance::wallpaper(id).is_some()||id==appearance::MOVEMENT {
                    self.apply_wallpaper(s);
                }else{self.apply_settings(s);}

            }
            404 => {
                let enabled = !self.resume.borrow().ghost;
                self.configure_read(None, Some(enabled));
            }
            475 => self.background_toggle(),
            406 | 407 | 418 | 419 | 420 | 421 | 422 | 459 | 470 | 471 | 472 | 476 => self.notice_pref(id, None),
            424=>self.chat_tabs_menu(),
            408 => self.lock_configure(),
            409 => {self.close_settings();self.lock_app();},
            410 => self.toggle_draft_sync(),
            414=>self.autoload_settings(),
            415=>self.live_location_stop(),
            403 => {
                self.files.borrow_mut().pictures.clear();
                self.alert(
                    "Кэш изображений в памяти очищен. Файлы на диске и сообщения сохранены.",
                );
            }
            501 => self.show_settings(ACCOUNTS),
            505 => self.shortcut_help(),
            605=>self.work_journal(),606=>self.work_settings(),607=>self.work_prune_routes(),608=>{self.close_settings();self.work_help_result();},
            601..=604 | 700..=731 => self.astra_action(id - 600),
            _ => {}
        }
    }
    pub unsafe fn apply_settings(&self, s: Settings) {
        self.panel.layout.take();
        let previous=self.preferences.replace(s);self.apply_scenario_retry(s.resource_profile);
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
        crate::visual_system::set_colors(s.palette,s.accent);
        crate::visual_system::refresh(s.theme);
        if previous.theme != s.theme || previous.text_scale != s.text_scale || previous.palette!=s.palette || previous.accent!=s.accent {
            self.refresh_call_style();
        }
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
pub fn gear(_g: Geo, x: i32, y: i32) -> bool {
    crate::composer_geometry::contains(crate::sidebar_layout::settings(),x,y)
}
pub unsafe fn draw(p:&Pen,a:&App){
    layout::draw(p,a);
}

impl App {
    pub(crate) fn accessible_settings(&self)->Vec<(usize,String,[i32;4],bool)>{
        let g=self.geo.get();
        let tab=self.panel.tab.get();
        if tab==0{return vec![]}
        let mut out=Vec::new();
        for (id,rect) in layout::header(g,self.call_control_visible()) {
            let label=match id {
                9=>"Закрыть настройки".into(),
                777=>"Поиск настроек".into(),
                layout::PICK_SECTION=>format!("Все разделы настроек · {}",SECTIONS[tab-1].1),
                _=>SECTIONS[id-1].1.into(),
            };
            out.push((id,label,rect,tab==id));
        }
        let page=self.settings_layout(true);
        for (item,rect) in page.visible(g,page.offset(self)) {
            let selected=item.checked.unwrap_or(false);
            let mut label=format!("{} · {}",item.label,item.detail);
            if let Some(on)=item.checked {label.push_str(if on {" · включено"} else {" · выключено"});}
            out.push((item.id,label,rect,selected));
        }
        out
    }

    /// Use the same native, keyboard-accessible checked menu as the editor.
    /// No choice is written when the menu closes or the owner has changed.
    unsafe fn settings_choice(&self,id:usize,options:Vec<popup::EditorRow>)->usize{
        if self.locked.get()||self.busy.get()||!self.panel.open(){return 0}
        let Some((_,_,[x,y,w,h],_))=self.accessible_settings().into_iter().find(|r|r.0==id)else{return 0};
        let tab=self.panel.tab.get();
        let g=self.geo.get();
        self.busy.set(true);
        let anchor=if id==layout::PICK_SECTION{x}else{x+(w-280).max(0)};
        let choice=popup::editor(self,&options,&[],g.s(anchor),g.s(y+h));
        self.busy.set(self.locked.get());
        if self.locked.get()||self.panel.tab.get()!=tab {0}else{choice}
    }
    unsafe fn settings_section_menu(&self) {
        let options=SECTION_ORDER.into_iter().map(|id|popup::EditorRow{
            id,label:SECTIONS[id-1].1.into(),enabled:true,checked:id==self.panel.tab.get()
        }).collect();
        let choice=self.settings_choice(layout::PICK_SECTION,options);
        if choice!=0&&choice!=self.panel.tab.get(){self.show_settings(choice);}
    }
    unsafe fn settings_select_value(&self,id:usize){
        let s=self.preferences.get();
        let values=appearance::options(s,id,self.geo.get().w);
        let options=values.iter().enumerate().map(|(i,&n)|popup::EditorRow{
            id:i+1,label:appearance::label(id,n),enabled:true,checked:n==appearance::value(s,id)
        }).collect();
        let choice=self.settings_choice(id,options);
        if self.preferences.get()!=s{return}
        if let Some(next)=appearance::pick(s,id,&values,choice){
            if let Err(e)=profiles::save_settings(next){self.alert(&e);return}
            if matches!(id,appearance::INTENSITY|appearance::SPEED) {
                self.apply_wallpaper(next);
                return
            }
            self.apply_settings(next);
            // A text scale change can reflow the whole page. Keep the chosen
            // control visible instead of retaining a stale pixel offset.
            if id==appearance::SCALE {
                let page=self.settings_layout(true);
                if let Some([_,top,_,h])=page.target(id){
                    let g=self.geo.get();
                    let view=(g.h-START-10).max(0);
                    let offset=page.offset(self).min(top).max(top+h-view);
                    self.panel.offset.set(offset.clamp(0,settings_max(g,page.height))as usize);
                }
            }
        }
    }
}
