//! Settings share the main window, but never the chat's edit controls or hit map.
use super::*;
use crate::profiles::{Profile, Settings};
const BASE: u32 = 0x1b1b1b;
const PANEL: u32 = 0x202020;
const ITEM: u32 = 0x292929;
const HOVER: u32 = 0x303030;
const WHITE: u32 = 0xf2f2f2;
const GRAY: u32 = 0xc3c3c3;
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
fn section_at(y:i32)->Option<usize>{let row=y.checked_sub(86)?;if row<0{return None}let i=usize::try_from(row/46).ok()?;SECTION_ORDER.get(i).copied()}
fn adjacent_section(tab:usize,delta:i32)->usize{let i=SECTION_ORDER.iter().position(|v|*v==tab).unwrap_or(0)as i32;SECTION_ORDER[(i+delta).rem_euclid(SECTION_ORDER.len()as i32)as usize]}
#[test]fn settings_sidebar_order_ids_and_key_navigation_agree(){
    assert_eq!(section_at(85),None);
    for (i,id) in SECTION_ORDER.into_iter().enumerate(){assert_eq!(section_at(86+46*i as i32),Some(id));assert_eq!(section_at(131+46*i as i32),Some(id));assert_eq!(adjacent_section(id,1),SECTION_ORDER[(i+1)%SECTION_ORDER.len()]);}
    assert_eq!(section_at(86+46*SECTION_ORDER.len()as i32),None);
}

const START: i32 = 111;
const STEP: i32 = 67;
#[derive(Default)]
pub struct Panel {
    pub(crate) tab: Cell<usize>,
    hot: Cell<usize>,
    offset: Cell<usize>,
    offsets:RefCell<std::collections::BTreeMap<usize,usize>>,
    last_tab:Cell<usize>,
    scroll_drag:Cell<Option<i32>>,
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
fn area(g: Geo) -> (i32, i32, i32) {
    let side = g.side.clamp(230, 272);
    let w = (g.w - side - 64).clamp(340, 780);
    (side, side + (g.w - side - w) / 2, w)
}
fn row_step(row:&Item)->i32{if row.section{34}else{STEP}}
fn row_positions(rows:&[Item])->impl Iterator<Item=(i32,&Item)>{
    rows.iter().scan(0,|at,row|{let top=*at;*at+=row_step(row);Some((top,row))})
}
fn content(rows:&[Item])->i32{rows.iter().map(row_step).sum()}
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
            ("Ввод и сообщения",&[405,455,458,410,411,412,413,424,425,783,780]),
            ("Окно и запуск",&[468,469,416,417]),
            ("Медиа и память",&[401,402,448,435,414,403]),
            ("Приватность и доступ",&[404,407,408,409,423,415,782]),
            ("Рабочие материалы",&[450,451,452,453,454,781]),
            ("Персонализация",&[460,456,457]),
        ],
        NOTICES=>&[
            ("Статус и диагностика",&[466,472,473,474]),
            ("Как показывать",&[406,476,470,471,475,459,418,421]),
            ("Время и исключения",&[419,420,422,467]),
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
        if !items.is_empty(){let mut title=row(0,"",title,"");title.section=true;out.push(title);out.extend(items);}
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
        self.list.borrow_mut().clear();
    }
}
impl App {
    fn settings_rows(&self)->Vec<Item>{self.settings_rows_for(self.panel.tab.get())}
    fn settings_rows_for(&self,tab:usize) -> Vec<Item> {
        let mut rows = Vec::new();
        let m = self.model.borrow();
        match tab {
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
                        self.background_rows().iter().find(|(p,_)|p==account).map(|(_,status)|status.clone()).unwrap_or_else(||format!("{tag} · Не подключён"))
                    };
                    rows.push(row(
                        1000 + i,
                        if current { "\u{e73e}" } else { "\u{e77b}" },
                        &account.name,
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
                let mut mouse_reply=row(780,"","Быстрый ответ мышью","Двойной клик по свободному краю сообщения; клик по тексту оставляет быструю реакцию.");mouse_reply.checked=Some(s.quick_reply_mouse);rows.push(mouse_reply);
                rows.push(row(456,"","Экспорт интерфейса","JSON: вид, ресурсы, клавиатура — без личных данных"));
                rows.push(row(457,"","Импорт интерфейса","Предпросмотр и выбор применяемых настроек"));
                if m.selected().is_some(){rows.push(row(458,"","Восстановить неотправленное","В текущем чате; также доступно через назначенное сочетание"));}
                let startup=self.panel.autostart.borrow().clone().unwrap_or_else(||Err("Недоступно".into()));
                let mut autostart=row(468,"\u{e7e8}","Запускать с Windows",if startup.is_err(){"Запись автозапуска недоступна или принадлежит другой копии"}else{"При входе в Windows; отключение в «Автозагрузка приложений» учитывается"});
                autostart.checked=startup.as_ref().ok().map(|m|*m!=crate::autostart::Mode::Off);rows.push(autostart);
                if let Ok(mode)=startup{if mode!=crate::autostart::Mode::Off{let mut tray_start=row(469,"\u{e921}","Начинать свёрнутым","Автозапуск без открытия окна; значок в трее");tray_start.checked=Some(mode==crate::autostart::Mode::Tray);rows.push(tray_start);}}
                let mut minimize=row(416,"\u{e921}","Сворачивать в трей","Скрывать окно при нажатии «Свернуть»; Telegram остаётся подключённым");minimize.checked=Some(s.minimize_to_tray);rows.push(minimize);
                let mut close=row(417,"\u{e8bb}","Закрывать в трей","Крестик скрывает окно; Выход из меню значка завершает приложение");close.checked=Some(s.close_to_tray);rows.push(close);
                rows.extend([row(450,"","Локальный inbox","Ранее доступные сообщения и черновики, только чтение"),row(451,"","Папки сохранения","Предложение папки по типу файла или текущему чату"),row(452,"","Локальная статистика","Собственные отправки, загрузки и известный кэш"),row(453,"","Прикрепить ещё раз","Недавние явно выбранные вложения")]);
                rows.push(row(454,"","Менеджер передач","Загрузки, сохранение, поиск и история текущего профиля"));
                rows.push(row(414,"\u{e896}","Локальная автозагрузка",&self.autoload_label()));
                let mut pause=row(435,"","Приостановить автоматические медиа","Экономия: без автозагрузки, анимаций и миниатюр. Окно не закрывается.");pause.checked=Some(s.build_quiet);rows.push(pause);
                rows.push(row(782,"","Локальная резервная копия","Заметки, безопасные черновики и вкладки · шифрование паролем"));
                if m.ready&&!m.bot&&!m.stream{rows.push(row(781,"","Наборы рабочего пространства","Сохранить или вернуть вкладки и позицию проекта"));rows.push(row(783,"","Очередь офлайн-отправок","Проверить и явно отправить сохранённые задания"));}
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
                    if !m.bot{rows.push(row(465,"","Уведомления","Отдельный раздел: состояние, звук, исключения и диагностика"));}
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
            NOTICES=>{
                if !m.ready||m.bot||!self.resume.borrow().loaded{
                    rows.push(row(501,"\u{e77b}","Подключи личный аккаунт","Настройки локальны для каждого аккаунта"));
                }else{
                    let r=self.resume.borrow();
                    rows.push(row(466,"\u{e946}","Состояние и диагностика",&self.notice_settings_status(&m,&r.notices)));
                    let mut diag=row(472,"\u{e946}","Собирать диагностику","Только обезличенные счётчики и последние 128 причин в памяти");diag.checked=Some(r.notices.diagnostic);rows.push(diag);
                    rows.push(row(473,"\u{ea8f}","Проверить уведомления","Синтетический локальный тест; Telegram не затрагивается"));
                    if r.notices.diagnostic{rows.push(row(474,"\u{e8c8}","Экспортировать диагностику","Обезличенный JSON в буфер обмена"));}
    let mut banners = row(
        406,
        "\u{ea8f}",
        "Разрешить баннеры",
        "Новые сообщения: несколько групп, открытие чата, отключение по ПКМ",
    );
    banners.checked = Some(r.notices.enabled);
    rows.push(banners);
    rows.push(row(476,"\u{e823}","Время показа уведомлений",&format!("{} · скрывать при открытии Hadal или нажатии",r.notices.popup_time.display())));
                    let mut system=row(470,"\u{ea8f}","Центр уведомлений Windows","Сохранять события в Windows; всплывающие баннеры показывает Hadal");
                    system.checked=Some(r.notices.system);rows.push(system);
                    let mut reply=row(471,"\u{e72a}","Быстрый ответ из уведомления","Открывает отдельный подтверждаемый ответ без перехода и прочтения чата");
                    reply.checked=Some(r.notices.quick_reply);rows.push(reply);
                    let mut background=row(475,"\u{e77b}","Уведомления этого аккаунта в фоне","Отдельное разрешение · до двух дополнительных сеансов · без текста сообщений");background.checked=Some(self.background.borrow().opted);rows.push(background);
    let mut signal=row(459,"\u{e767}","Звук новых уведомлений","Звук, выбранный в Telegram; без звука, если событие тихое или Windows блокирует уведомления.");signal.checked=Some(r.notices.signal);rows.push(signal);
    let mut content=row(418,"\u{e8bd}","Содержание уведомлений","Имена, чаты и текст только если Telegram разрешает превью; без защищённых данных");content.checked=Some(r.notices.content);rows.push(content);
    let quiet=r.notices.quiet.map(|q|format!("{} · время Windows",q.display())).unwrap_or_else(||"Выключены · ежедневное расписание".into());rows.push(row(419,"\u{e823}","Тихие часы",&quiet));
    let mut selected=row(420,"\u{e8b5}","Только выбранные чаты","Фильтр баннеров и групп событий; пустой список отключает их");selected.checked=Some(r.notices.only_selected);rows.push(selected);
    rows.push(row(422,"\u{e8a7}","Список выбранных чатов",&format!("{} выбрано · можно отметить чат также из его меню",r.notices.count())));
    let mut grouped=row(421,"\u{e8bd}","Группы уведомлений в трее","Приглушённый индикатор событий отдельно от общего счётчика непрочитанных");grouped.checked=Some(r.notices.grouped_tray);rows.push(grouped);
                    rows.push(row(467,"\u{e713}","Правила Telegram","Звуки, заглушённые чаты, исключения и категории"));
                }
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
        grouped(tab,rows)
    }
    pub(crate) fn settings_search_entries(&self)->Vec<(usize,usize,String,String)>{
        let mut out=vec![];
        for tab in SECTION_ORDER{let (_,section)=&SECTIONS[tab-1];if tab==LOOK{
            for(id,label,_)in appearance::accessible_items(0,0,500){out.push((tab,id,label.into(),format!("Настройки · {section}")));}
        }else{for item in self.settings_rows_for(tab).into_iter().filter(|r|r.id!=0&&r.id<1000&&!(700..=731).contains(&r.id)){
            out.push((tab,item.id,item.label,format!("Настройки · {section} · {}",item.detail)));
        }}}out
    }
    pub(crate) unsafe fn settings_jump(&self,tab:usize,id:usize){
        self.show_settings(tab);if self.panel.tab.get()!=tab{return}
        let target=if tab==LOOK{appearance::accessible_items(0,0,500).into_iter().find(|r|r.0==id).map(|r|r.2[1])}else{row_positions(&self.settings_rows()).find(|(_,r)|r.id==id).map(|(top,_)|top)};
        if let Some(top)=target{self.panel.offset.set((top-(self.geo.get().h-START).max(0)/4).max(0).min(self.settings_scroll_max())as usize);self.panel.hot.set(id);self.redraw();}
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
        self.panel.tab.set(tab);self.panel.last_tab.set(tab);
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
        let g=self.geo.get();let(s,left,w)=area(g);
        if x<s{if (12..s-12).contains(&x)&&(15..63).contains(&y){return 9}
            if (12..s-12).contains(&x){return section_at(y).unwrap_or(0)}return 0}
        if (left+w-105..left+w).contains(&x)&&(32..66).contains(&y){return 777}
        if !(left..left+w).contains(&x)||y<START||y>=g.h-10{return 0}
        let offset=(self.panel.offset.get()as i32).min(self.settings_scroll_max());
        if self.panel.tab.get()==LOOK{return appearance::hit(left,START-offset,w,x,y)}
        row_positions(&self.settings_rows()).find(|(top,item)|!item.section&&(*top..*top+60).contains(&(y-START+offset))).map_or(0,|(_,r)|r.id)
    }
    fn settings_scroll_max(&self)->i32{settings_max(self.geo.get(),if self.panel.tab.get()==LOOK{appearance::CONTENT}else{content(&self.settings_rows())})}
    pub unsafe fn settings_scroll(&self,delta:i32){self.settings_tip_hide();let max=self.settings_scroll_max();self.panel.offset.set((self.panel.offset.get()as i32-delta.signum()*56).clamp(0,max)as usize);self.panel.hot.set(0);self.redraw();}
    pub(crate) unsafe fn settings_page(&self,delta:i32){self.settings_tip_hide();let max=self.settings_scroll_max();let step=(self.geo.get().h-START-30).max(56);self.panel.offset.set((self.panel.offset.get()as i32-delta.signum()*step).clamp(0,max)as usize);self.panel.hot.set(0);self.redraw();}
    pub(crate) fn settings_scroll_hit(&self,x:i32,y:i32)->bool{if !self.panel.open(){return false}let g=self.geo.get();let(_,left,w)=area(g);self.settings_scroll_max()>0&&(left+w+4..left+w+25).contains(&x)&&(START..g.h-10).contains(&y)}
    pub(crate) unsafe fn settings_scroll_press(&self,x:i32,y:i32)->bool{
        if !self.panel.open()||self.busy.get(){return false}let g=self.geo.get();let(_,left,w)=area(g);let max=self.settings_scroll_max();if max<=0||!(left+w+4..left+w+25).contains(&x)||!(START..g.h-10).contains(&y){return false}
        let (top,h)=settings_thumb(g,max,self.panel.offset.get()as i32);let grab=if (top..top+h).contains(&y){y-top}else{h/2};
        self.panel.scroll_drag.set(Some(grab));SetCapture(self.hwnd);self.settings_scroll_move(y);true
    }
    pub(crate) unsafe fn settings_scroll_move(&self,y:i32)->bool{let Some(grab)=self.panel.scroll_drag.get()else{return false};if !self.panel.open(){self.settings_scroll_release();return false}
        let g=self.geo.get();let max=self.settings_scroll_max();let offset=settings_drag_offset(g,max,y,grab)as usize;
        if self.panel.offset.replace(offset)!=offset{self.panel.hot.set(0);self.redraw();}true
    }
    pub(crate) unsafe fn settings_scroll_release(&self)->bool{if self.panel.scroll_drag.replace(None).is_some(){if GetCapture()==self.hwnd{ReleaseCapture();}true}else{false}}
    pub(crate) unsafe fn picker_tip_at(&self,text:&str,x:i32,y:i32){let g=self.geo.get();let mut pt=POINT{x:g.s(x+4),y:g.s(y+18)};ClientToScreen(self.hwnd,&mut pt);self.panel.detail_tip.borrow_mut().show(self.hwnd,text,pt,g.dpi);}
    pub(crate) unsafe fn settings_tip_hide(&self){self.panel.detail_tip.borrow_mut().hide();}
    pub(crate) unsafe fn settings_focus_detail(&self,id:usize){
        self.settings_tip_hide();if !self.panel.open()||self.panel.tab.get()==LOOK{return}
        let g=self.geo.get();let (_,left,w)=area(g);let rows=self.settings_rows();let offset=self.panel.offset.get()as i32;let Some((top,item))=row_positions(&rows).find(|(top,r)|r.id==id&&*top+60>offset&&*top<offset+g.h-START-10)else{return};
        let text_w=w-if item.checked.is_some(){125}else{96};let dc=GetDC(self.hwnd);if dc.is_null(){return}
        let fonts=self.fonts.borrow();let exceeds=|text:&str,font:usize|{let units:Vec<u16>=text.encode_utf16().collect();if units.len()>96{return true}SelectObject(dc,fonts.0[font]);let mut size:SIZE=zeroed();GetTextExtentPoint32W(dc,units.as_ptr(),units.len()as i32,&mut size)!=0&&size.cx>g.s(text_w)};
        let saved=SaveDC(dc);let clipped=exceeds(&item.label,NAME)||exceeds(&item.detail,SUB);RestoreDC(dc,saved);drop(fonts);ReleaseDC(self.hwnd,dc);
        if clipped{let y=START+top-offset;let mut point=POINT{x:g.s(left+53),y:g.s(y+59)};ClientToScreen(self.hwnd,&mut point);self.panel.detail_tip.borrow_mut().show(self.hwnd,&format!("{}
{}",item.label,item.detail),point,g.dpi);}
    }
    unsafe fn sidebar_title_tip(&self,x:i32,y:i32){
        if self.panel.open()||self.locked.get()||self.busy.get()||self.nav.open.get()||self.picker_open(){self.settings_tip_hide();return}
        let g=self.geo.get();if !(crate::sidebar_layout::RAIL+71..g.side-65).contains(&x)||y<TOP||((y-TOP)%crate::model::chat_row_height())>35{self.settings_tip_hide();return}
        let m=self.model.borrow();if m.stream||m.find.active{drop(m);self.settings_tip_hide();return}
        let Some(i)=m.filtered().skip(m.first).nth(((y-TOP)/crate::model::chat_row_height())as usize)else{drop(m);self.settings_tip_hide();return};let title=m.chats[i].name.clone();drop(m);
        let dc=GetDC(self.hwnd);if dc.is_null(){return}let saved=SaveDC(dc);SelectObject(dc,self.fonts.borrow().0[NAME]);let wide:Vec<u16>=title.encode_utf16().collect();let mut extent:SIZE=zeroed();let truncated=wide.len()>96||GetTextExtentPoint32W(dc,wide.as_ptr(),wide.len()as i32,&mut extent)!=0&&extent.cx>g.s(g.side-145);RestoreDC(dc,saved);ReleaseDC(self.hwnd,dc);
        if truncated{let row=TOP+(y-TOP)/crate::model::chat_row_height()*crate::model::chat_row_height();let mut point=POINT{x:g.s(crate::sidebar_layout::RAIL+71),y:g.s(row+34)};ClientToScreen(self.hwnd,&mut point);self.panel.detail_tip.borrow_mut().show(self.hwnd,&title,point,g.dpi);let mut event:TRACKMOUSEEVENT=zeroed();event.cbSize=size_of::<TRACKMOUSEEVENT>()as u32;event.dwFlags=TME_LEAVE;event.hwndTrack=self.hwnd;TrackMouseEvent(&mut event);}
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
            1..=6 => self.show_settings(id),
            465 => self.show_settings(NOTICES),
            777=> self.settings_palette(),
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
            300..=303 | 430..=436 | 448 | 460 | 401 | 402 | 405 | 416 | 417 | 780 => {
                let mut s = self.preferences.get();
                match id {
                    303 => s.motion = !s.motion,
                    448=>s.emoji_sound=!s.emoji_sound,
                    460=>s.compact_density=!s.compact_density,
                    430=>s.theme=(s.theme+1)%3,
                    431=>s.wide_channel=!s.wide_channel,436=>s.center_chats=!s.center_chats,
                    432=>s.text_scale=crate::visual_data::next_scale(s.text_scale),433=>s.sidebar_width=0,434=>s.resource_profile=(s.resource_profile+1)%4,435=>s.build_quiet=!s.build_quiet,
                    405 => s.ctrl_enter = !s.ctrl_enter,
                    780=>s.quick_reply_mouse=!s.quick_reply_mouse,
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

            }
            404 => {
                let enabled = !self.resume.borrow().ghost;
                self.configure_read(None, Some(enabled));
            }
            475 => self.background_toggle(),
            406 | 407 | 418 | 419 | 420 | 421 | 422 | 459 | 470 | 471 | 472 | 476 => self.notice_pref(id, None),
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
    crate::composer_geometry::contains(crate::sidebar_layout::settings(),x,y)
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
    for (i,id) in SECTION_ORDER.into_iter().enumerate() {
        let (icon,label)=SECTIONS[id-1];let y = 86 + i as i32 * 46;
        let active = tab == id;
        if active || hot == id {
            p.pill(
                12,
                y,
                side - 24,
                42,
                11,
                if active { 0x333333 } else { 0x262626 },
                PANEL,
            );
            if active{p.pill(13,y+11,3,20,1,WHITE,0x333333);}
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
    p.text(x,32,w-110,36,title,TITLE,WHITE,0);
    p.pill(x+w-103,32,103,34,8,if hot==777{HOVER}else{ITEM},BASE);
    p.text(x+w-99,32,30,34,"",ICON,WHITE,DT_CENTER);
    p.text(x+w-69,32,65,34,"Поиск",SUB,WHITE,DT_CENTER);
    let desc = match tab {
        ACCOUNTS => "Профили Telegram на этом компьютере",
        LOOK => "Фон, размеры, анимация и расположение чатов",
        3 => "Ввод, окно, медиа, приватность и рабочие материалы",
        NOTICES => "Показ, звук, исключения и диагностика",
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
        let max=settings_max(g,appearance::CONTENT);if max>0{let (top,h)=settings_thumb(g,max,offset);p.pill(x+w+10,START,6,(g.h-START-10).max(1),3,0x303030,BASE);p.pill(x+w+9,top,8,h,4,0x888888,BASE);}
        return;
    }
    let rows = a.settings_rows();
    let max=settings_max(g,content(&rows));let offset=(a.panel.offset.get()as i32).clamp(0,max);a.panel.offset.set(offset as usize);
    let saved=SaveDC(p.dc);if saved!=0{let r=g.rect(x,START,w,g.h-START-10);IntersectClipRect(p.dc,r.left,r.top,r.right,r.bottom);}
    for (top,item) in row_positions(&rows) {
        let y=START+top-offset;if y+row_step(item)<=START||y>=g.h-10{continue}
        if item.section{p.text(x+4,y,w-8,30,&item.label,BOLD,WHITE,DT_LEFT);continue}
        let danger = matches!(item.id, 108 | 603);
        let fg = if danger { 0xff9a97 } else { WHITE };
        let hovered=item.id!=0&&hot==item.id;
        let bg=if hovered{HOVER}else{BASE};
        if hovered{p.pill(x,y,w,60,10,bg,BASE);}
        // One lightweight divider instead of four antialiased corners on
        // every row, with the original click/keyboard bounds unchanged.
        p.fill(x+53,y+60,(w-59).max(1),1,0x343434);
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
            let tone = if on { WHITE } else { 0x4c4c4c };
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
    if saved!=0{RestoreDC(p.dc,saved);}
    if max>0{let(top,h)=settings_thumb(g,max,offset);p.pill(x+w+10,START,6,(g.h-START-10).max(1),3,0x303030,BASE);p.pill(x+w+9,top,8,h,4,0x888888,BASE);}
}

impl App {
    pub(crate) fn accessible_settings(&self)->Vec<(usize,String,[i32;4],bool)>{
        let g=self.geo.get();let (s,left,w)=area(g);
        let mut out=vec![(9,"Назад".into(),[12,15,s-24,48],false),(777,"Поиск настройки".into(),[left+w-103,32,103,34],false)];
        for (i,id) in SECTION_ORDER.into_iter().enumerate(){
            let (_,label)=SECTIONS[id-1];out.push((id,label.into(),[12,86+i as i32*46,s-24,46],self.panel.tab.get()==id));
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
                    431=>(format!("{label}: {}",if prefs.wide_channel{"Широкая"}else{"Обычная"}),prefs.wide_channel),
                    436=>(format!("{label}: {}",if prefs.center_chats{"По центру"}else{"На всю ширину"}),prefs.center_chats),
                    432=>(format!("{label}: {}%",prefs.text_scale),false),433=>(format!("{label}: {}, нажать для сброса",if prefs.sidebar_width==0{"Авто"}else{"Вручную"}),false),434=>(format!("{label}: {}",crate::visual_data::profile_label(prefs.resource_profile)),false),784=>(label.into(),false),
                    _=>(label.into(),prefs.wallpaper as usize==id-300),
                };
                out.push((id,label,rect,checked));
            }
        }else{
            let rows=self.settings_rows();let off=(self.panel.offset.get()as i32).min(settings_max(g,content(&rows)));
            for(top,item)in row_positions(&rows){if item.id==0||item.section{continue}let y=START+top-off;let bottom=(y+60).min(g.h-10);let y=y.max(START);if bottom>y{out.push((item.id,format!("{} — {}",item.label,item.detail),[left,y,w,bottom-y],item.checked.unwrap_or(false)));}}

        }
        out
    }
}

#[cfg(test)]mod tests{use super::*;#[test]fn compact_group_geometry_and_scroll_reversible(){let g=Geo::from_pixels(1100,700,96);let rows=grouped(3,vec![row(405,"","Ввод",""),row(403,"","Память",""),row(468,"","Автозапуск","")]);assert_eq!(rows.iter().filter(|r|r.section).count(),3);assert_eq!(content(&rows),3*(34+STEP));let max=1300;let(top,h)=settings_thumb(g,max,0);assert_eq!(top,START);assert_eq!(settings_drag_offset(g,max,top+h/2,h/2),0);let(bottom,h)=settings_thumb(g,max,max);assert_eq!(bottom+h,g.h-10);assert_eq!(settings_drag_offset(g,max,bottom+1,1),max);}}
