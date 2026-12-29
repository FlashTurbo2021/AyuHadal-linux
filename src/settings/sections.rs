//! Each section emits the same ordered rows for painting, search and accessibility.
//! Resolve account-specific visibility before producing any searchable text.
use super::*;

pub(super) fn heading(rows: &mut Vec<Item>, title: &str) {
    let mut item = row(0, "", title, "");
    item.section = true;
    rows.push(item);
}
fn toggle(id: usize, icon: &'static str, title: &str, detail: &str, on: bool) -> Item {
    let mut r = row(id, icon, title, detail);
    r.checked = Some(on);
    r
}

impl App {
    pub(super) fn settings_rows_for(&self, tab: usize) -> Vec<Item> {
        let mut rows = Vec::new();
        let m = self.model.borrow();
        let s = self.preferences.get();
        let personal = m.ready && !m.bot;
        let unmasked = personal && !m.stream;
        match tab {
            ACCOUNTS => {
                let active = self.profile();
                if !self.panel.list.borrow().is_empty() {
                    heading(&mut rows, "Профили на этом устройстве");
                    let background = if m.stream { Vec::new() } else { self.background_rows() };
                    for (i, account) in self.panel.list.borrow().iter().enumerate() {
                        let current = active.as_ref() == Some(account);
                        let tag = if account.bot { "Бот" } else { "Личный аккаунт" };
                        let detail = if current {
                            format!(
                                "{tag} · {}",
                                if m.ready && m.connected {
                                    "Активен"
                                } else if m.ready {
                                    "Активен, без сети"
                                } else {
                                    "Подключение"
                                }
                            )
                        } else {
                            background
                                .iter()
                                .find(|(p, _)| p == account)
                                .map(|(_, status)| status.clone())
                                .unwrap_or_else(|| format!("{tag} · Не подключён"))
                        };
                        let name = if m.stream { format!("Профиль {}", i + 1) } else { account.name.clone() };
                        rows.push(row(1000 + i, if current { "\u{e73e}" } else { "\u{e77b}" }, &name, &detail));
                    }
                }
                if !m.stream && (m.ready || active.is_some()) {
                    heading(&mut rows, "Текущий аккаунт");
                    if unmasked {
                        rows.push(row(109, "\u{e77b}", "Профиль Telegram", "Имя, фото и описание"));
                        rows.push(row(
                            113,
                            "\u{e713}",
                            "Настройки Telegram",
                            "Уведомления, приватность и автоудаление",
                        ));
                    }
                    if m.ready && m.bot {
                        rows.push(row(119, "\u{e99a}", "Данные бота", "Имя, идентификатор, описание и команды"));
                    }
                    if active.is_some() {
                        rows.push(row(110, "\u{e968}", "Прокси Telegram", self.account_ui.connection()));
                    }
                }
                if unmasked {
                    heading(&mut rows, "Звонки");
                    rows.push(row(
                        116,
                        "\u{e720}",
                        "Устройства для звонков",
                        "Микрофон, динамики, камера и проверка связи",
                    ));
                    rows.push(row(120, "\u{e717}", "Журнал звонков", ""));
                }
                heading(&mut rows, "Вход и выход");
                rows.push(row(101, "\u{e710}", "Добавить аккаунт", "Телефон, QR-код или прокси"));
                rows.push(row(102, "\u{e99a}", "Подключить бота", "По токену от @BotFather"));
                if active.is_some() || m.demo {
                    rows.push(row(107, "\u{e8a7}", "Сменить профиль", "Текущий сеанс сохранится"));
                }
                if m.ready {
                    rows.push(row(108, "\u{e8bb}", "Выйти из аккаунта", "Завершить сеанс на этом устройстве"));
                }
            }
            LOOK => {
                wallpapers::rows(&mut rows, s);
                rows.push(row(430, "\u{e790}", "Тема приложения", &appearance::label(430, appearance::value(s, 430))));
                palettes::rows(&mut rows, s);
                rows.push(row(432, "\u{e8e9}", "Размер текста", &appearance::label(432, appearance::value(s, 432))));
                rows.push(toggle(
                    460,
                    "\u{e8fd}",
                    "Компактный вид",
                    "Меньше отступов в списке чатов и переписке",
                    s.compact_density,
                ));
                rows.push(toggle(303, "\u{e768}", "Анимация интерфейса", appearance::motion_detail(s), s.motion));
                heading(&mut rows, "Перенос настроек");
                rows.push(row(456, "\u{e8a7}", "Экспорт интерфейса", "Обои, палитра и горячие клавиши в JSON"));
                rows.push(row(457, "\u{e896}", "Импорт интерфейса", "Просмотреть файл и выбрать настройки"));
                heading(&mut rows, "Расположение");
                for (id, icon, label) in [
                    (433, "\u{e8a4}", "Ширина списка чатов"),
                    (436, "\u{e8e3}", "Расположение чатов"),
                    (431, "\u{e8fd}", "Ширина постов"),
                ] {
                    rows.push(row(id, icon, label, &appearance::label(id, appearance::value(s, id))));
                }
            }
            MESSAGES => {
                heading(&mut rows, "Ввод и отправка");
                use crate::hotkey_data::{Action, DEFAULT};
                let enter_detail = if s.hotkeys.0[Action::Send as usize] != DEFAULT {
                    if s.hotkeys.chord(Action::Send, s.ctrl_enter) == 0 {
                        "Отправка с клавиатуры отключена в «Горячих клавишах»".into()
                    } else {
                        format!("Назначено другое сочетание для отправки · {}", self.shortcut_label(Action::Send))
                    }
                } else if s.ctrl_enter {
                    "Enter переносит строку".into()
                } else if s.hotkeys.chord(Action::Newline, s.ctrl_enter) == 0 {
                    "Enter отправляет · перенос строки отключён".into()
                } else {
                    format!("Enter отправляет · {} переносит строку", self.shortcut_label(Action::Newline))
                };
                rows.push(toggle(405, "\u{e72a}", "Отправка по Ctrl+Enter", &enter_detail, s.ctrl_enter));
                rows.push(toggle(479, "\u{e72a}", "Подтверждать отправку текста",
                    "Для текстовых сообщений из поля ввода без вложений", s.confirm_send_text));
                rows.push(row(455, "\u{e765}", "Горячие клавиши", "Назначить сочетания и проверить конфликты"));
                rows.push(row(RECORD_DEVICES, "\u{e720}", "Микрофон и камера", "Для голосовых и видеосообщений"));
                rows.push(toggle(
                    780,
                    "\u{e97a}",
                    "Быстрый ответ мышью",
                    "Двойной щелчок по краю — ответ, по тексту — реакция",
                    s.quick_reply_mouse,
                ));
                if personal {
                    rows.push(toggle(
                        410,
                        "\u{e895}",
                        "Синхронизация черновиков",
                        "В Telegram попадёт только текст с форматированием",
                        self.resume.borrow().draft_sync.enabled,
                    ));
                }
                rows.push(toggle(
                    448,
                    "\u{e799}",
                    "Звук анимированных эмодзи",
                    "При нажатии, если включена анимация",
                    s.emoji_sound,
                ));
                let chat = self.chat_settings_links(&m);
                if let Some(first) = chat.first() {
                    let mut group = "Открытый чат".to_owned();
                    if !first.detail.is_empty() {
                        group.push_str(" · ");
                        group.push_str(&first.detail);
                    }
                    heading(&mut rows, &group);
                    rows.extend(chat);
                }
                if personal {
                    heading(&mut rows, "Вкладки и очередь");
                    rows.push(row(424, "\u{e896}", "Вкладки чатов", "Открыть чат или тему во вкладке"));
                    if unmasked {
                        rows.push(row(
                            781,
                            "\u{e8a7}",
                            "Наборы вкладок",
                            "Сохранить или вернуть вкладки и позицию проекта",
                        ));
                        rows.push(row(
                            783,
                            "\u{e823}",
                            "Очередь офлайн-отправок",
                            "Проверить и отправить сохранённые задания",
                        ));
                    }
                }
            }
            STORAGE => {
                heading(&mut rows, "Медиа");
                rows.push(toggle(401, "\u{e77b}", "Фото чатов", "В списке и заголовке переписки", s.avatars));
                rows.push(toggle(402, "\u{eb9f}", "Миниатюры вложений", "Превью видимых фото и файлов", s.thumbnails));
                rows.push(row(414, "\u{e896}", "Автозагрузка медиа", &self.autoload_label()));
                rows.push(toggle(
                    435,
                    "\u{e769}",
                    "Пауза для медиа",
                    "Остановить автозагрузку, анимацию и миниатюры",
                    s.build_quiet,
                ));
                rows.push(row(403, "\u{e74d}", "Освободить память", "Выгрузить изображения из оперативной памяти"));
                heading(&mut rows, "Файлы и хранилище");
                rows.push(row(454, "\u{e896}", "Менеджер передач", "Загрузки и история этого профиля"));
                rows.push(row(451, "\u{e8b8}", "Папки сохранения", "По типу файла или чату"));
                if personal {
                    rows.push(row(480, "\u{e81c}", "Журнал правок и удалений",
                        "Включить локальную историю и открыть сохранённые версии"));
                }
                rows.push(row(450, "\u{e896}", "Локальные сообщения", "Читать сохранённые сообщения и черновики"));
                rows.push(row(452, "\u{e9d9}", "Локальная статистика", "Отправки, загрузки и кэш"));
                rows.push(row(782, "\u{e8b7}", "Резервная копия с паролем", "Заметки, безопасные черновики и вкладки"));
            }
            PRIVACY => {
                heading(&mut rows, "На этом устройстве");
                rows.push(toggle(
                    408,
                    "\u{e72e}",
                    "Локальный PIN",
                    if self.privacy.auto() {
                        "Блокировать при запуске и Win+L"
                    } else {
                        "Блокировать при запуске и вручную"
                    },
                    self.privacy.enabled(),
                ));
                if self.privacy.enabled() {
                    rows.push(row(
                        409,
                        "\u{e72e}",
                        "Заблокировать Hadal",
                        &self.shortcut_label(crate::hotkey_data::Action::Lock),
                    ));
                }
                if m.ready {
                    rows.push(toggle(
                        407,
                        "\u{e72e}",
                        "Скрыть список и уведомления",
                        "При трансляции открытый чат и поле ввода остаются видны",
                        self.resume.borrow().notices.stream,
                    ));
                }
                if personal {
                    rows.push(toggle(404,"\u{e72e}","Невидимка","Не отправлять отметки о прочтении. Автор истории может увидеть просмотр. Исключения — в меню чата", self.resume.borrow().ghost));
                }
                rows.push(toggle(478, "\u{e72e}", "Скрыть набор текста",
                    "Не показывать собеседникам, что ты печатаешь", s.hide_typing));
                if self.live_location_active() {
                    rows.push(row(
                        415,
                        "\u{e707}",
                        "Остановить живую геопозицию",
                        &if m.stream {
                            "Трансляция активна".into()
                        } else {
                            self.live_location_label()
                        },
                    ));
                }
                if unmasked {
                    heading(&mut rows, "Защита аккаунта Telegram");
                    rows.push(row(111, "\u{e770}", "Активные устройства", "Посмотреть и завершить отдельные сеансы"));
                    rows.push(row(114, "\u{e72e}", "Двухэтапная защита", "Пароль, резервная почта и восстановление"));
                    rows.push(row(115, "\u{e72e}", "Секретные чаты", "Зашифрованные диалоги на этом устройстве"));
                }
            }
            SYSTEM => {
                use crate::autostart::Mode;
                heading(&mut rows, "Запуск и окно");
                let startup = self.panel.autostart.borrow();
                let mut launch = row(
                    468,
                    "\u{e7e8}",
                    "Запускать с Windows",
                    if matches!(&*startup, Some(Err(_))) {
                        "Автозапуск недоступен или настроен для другой копии"
                    } else {
                        "Открывать Hadal при входе в систему"
                    },
                );
                launch.checked =
                    startup.as_ref().and_then(|result| result.as_ref().ok()).map(|mode| *mode != Mode::Off);
                rows.push(launch);
                if let Some(Ok(mode)) = &*startup {
                    if *mode != Mode::Off {
                        rows.push(toggle(
                            469,
                            "\u{e921}",
                            "Запускать свёрнутым",
                            "Показывать только значок в трее",
                            *mode == Mode::Tray,
                        ));
                    }
                }
                rows.push(toggle(416, "\u{e921}", "Сворачивать в трей", "По кнопке «Свернуть»", s.minimize_to_tray));
                rows.push(toggle(
                    417,
                    "\u{e8bb}",
                    "Закрывать в трей",
                    "Для завершения выбери «Выход» в меню значка",
                    s.close_to_tray,
                ));
                heading(&mut rows, "Производительность");
                rows.push(row(434, "\u{e945}", "Расход ресурсов", &appearance::label(434, appearance::value(s, 434))));
                rows.push(row(784, "\u{e713}", "Профили работы", "Готовые настройки для работы, игр и трансляций"));
            }
            NOTICES => {
                if !m.ready {
                    rows.push(row(
                        501,
                        "\u{e77b}",
                        "Подключить личный аккаунт",
                        "Уведомления настраиваются отдельно для каждого профиля",
                    ));
                } else if m.bot {
                    rows.push(row(
                        501,
                        "\u{e77b}",
                        "Перейти в личный аккаунт",
                        "Уведомления Hadal недоступны для профиля бота",
                    ));
                } else if self.resume.borrow().load_failed {
                    rows.push(row(
                        477,
                        "\u{e72c}",
                        "Повторить загрузку настроек",
                        "Не удалось прочитать локальные данные. Аккаунт останется открытым",
                    ));
                } else if !self.resume.borrow().loaded {
                    rows.push(row(
                        0,
                        "\u{e823}",
                        "Загружаем настройки уведомлений",
                        "Читаем локальные данные этого аккаунта",
                    ));
                } else {
                    let r = self.resume.borrow();
                    let n = &r.notices;
                    heading(&mut rows, "Баннеры и звук");
                    rows.push(row(466, "\u{e946}", "Состояние и диагностика", &self.notice_settings_status(&m, n)));
                    rows.push(toggle(
                        406,
                        "\u{ea8f}",
                        "Показывать баннеры",
                        "Левый щелчок открывает чат, правый закрывает баннер",
                        n.enabled,
                    ));
                    rows.push(row(476, "\u{e823}", "Время показа", &n.popup_time.display()));
                    rows.push(toggle(
                        459,
                        "\u{e767}",
                        "Звук уведомлений",
                        "Если Telegram и Windows разрешают звук",
                        n.signal,
                    ));
                    rows.push(toggle(
                        418,
                        "\u{e8bd}",
                        "Имена и текст",
                        "По правилам Telegram. Защищённые данные скрыты",
                        n.content,
                    ));
                    heading(&mut rows, "Расписание и исключения");
                    let quiet = n
                        .quiet
                        .map(|q| format!("{} · время Windows", q.display()))
                        .unwrap_or_else(|| "Выключены".into());
                    rows.push(row(419, "\u{e823}", "Тихие часы", &quiet));
                    rows.push(toggle(
                        420,
                        "\u{e8b5}",
                        "Только выбранные чаты",
                        "Пустой список отключает баннеры и группы событий",
                        n.only_selected,
                    ));
                    rows.push(row(422, "\u{e8a7}", "Выбранные чаты", &format!("Выбрано {}", n.count())));
                    rows.push(row(
                        467,
                        "\u{e713}",
                        "Правила Telegram",
                        "Звуки, заглушённые чаты, исключения и категории",
                    ));
                    heading(&mut rows, "Windows и фоновый режим");
                    rows.push(toggle(
                        470,
                        "\u{ea8f}",
                        "Центр уведомлений Windows",
                        "Сохранять в Windows. Баннеры показывает Hadal",
                        n.system,
                    ));
                    rows.push(toggle(
                        471,
                        "\u{e72a}",
                        "Ответ из уведомления",
                        "Перед отправкой потребуется подтверждение",
                        n.quick_reply,
                    ));
                    rows.push(toggle(
                        475,
                        "\u{e77b}",
                        "Этот аккаунт в фоне",
                        "До двух дополнительных сеансов без текста сообщений",
                        self.background.borrow().opted,
                    ));
                    rows.push(toggle(
                        421,
                        "\u{e8bd}",
                        "Группы уведомлений в трее",
                        "Отдельно от счётчика непрочитанных",
                        n.grouped_tray,
                    ));
                    heading(&mut rows, "Проверка и диагностика");
                    rows.push(row(
                        473,
                        "\u{ea8f}",
                        "Проверить уведомления",
                        "Локальный пример без отправки в Telegram",
                    ));
                    rows.push(toggle(
                        472,
                        "\u{e946}",
                        "Собирать диагностику",
                        "Обезличенные счётчики и 128 последних причин в памяти",
                        n.diagnostic,
                    ));
                    if n.diagnostic {
                        rows.push(row(474, "\u{e8c8}", "Скопировать диагностику", "Обезличенный JSON в буфер обмена"));
                    }
                }
            }
            ASTRA => self.astra_settings_rows(&m, &mut rows),
            ABOUT => {
                rows.push(row(
                    0,
                    "\u{e946}",
                    concat!("Hadal ", env!("CARGO_PKG_VERSION")),
                    concat!("Сборка ", env!("HADAL_BUILD"), "  ·  Windows x64"),
                ));
                heading(&mut rows, "Обновление");
                let (label, detail) = self.update_setting();
                rows.push(row(506, "\u{e896}", &label, &detail));
                heading(&mut rows, "Диагностика");
                let profile_status = crate::ui_bench::live_status();
                rows.push(row(
                    508,
                    "\u{e946}",
                    "Замер производительности · 30 с",
                    if profile_status == 1 {
                        "Идёт сбор показателей"
                    } else {
                        "Без текста и идентификаторов. Экспорт вручную"
                    },
                ));
                if profile_status == 2 {
                    rows.push(row(
                        510,
                        "\u{e8b5}",
                        "Экспорт профиля в JSON",
                        "Только локальная статистика без личных данных",
                    ));
                }
                if crate::startup_timing::available() {
                    rows.push(row(
                        511,
                        "\u{e946}",
                        "Экспорт замеров запуска",
                        "Длительность каждого этапа запуска на этом устройстве",
                    ));
                }
                heading(&mut rows, "Сведения и управление");
                rows.push(row(507, "\u{e8c8}", "Скопировать версию", env!("HADAL_BUILD")));
                rows.push(row(509, "\u{e8c8}", "Лицензии и исходники", "Скопировать уведомления и ссылки этой сборки"));
                rows.push(row(504, "\u{e7f4}", "Деморежим", "Открыть примеры чатов без подключения к Telegram"));
                rows.push(row(505, "\u{e765}", "Справка по клавишам", "Горячие клавиши для чатов, файлов и настроек"));
                rows.push(row(0, "\u{e8f2}", "О клиенте", "Неофициальный клиент Telegram · TDLib 1.8.72"));
            }
            _ => {}
        }
        rows
    }
}
