# Нативные медиа, Instant View, файлы

Восстановлено после сброса облачной рабочей среды на точном Build18 `e6c46f92`. Ветка не публиковалась, выпуск не производился.

| ID | Реализация |
|---|---|
| F01 | Точное TDLib 1.8.72 wire-поле `webPageInstantView.blocks` (pinned commit ba53e6aefe05047ca11c476bfad519c5d580e7d5), те же поля у вложенных блоков, нативный Reader. |
| F12 | Профиль, чат, сообщение, file ID, ревизия и текущая политика привязаны к native playback и fallback; мониторинг сохраняется на паузе, отзыв прав/удаление/смена файла закрывают оба. |
| F20 | Обязательная идентичность задачи сохранения независимо от optional history. Worker пишет и синхронизирует stage, UI проверяет текущую ревизию/профиль/разрешение и только затем атомарно переносит. При отмене RAII удаляет stage. |
| F25 | Проверка всех resolved A/AAAA (только глобально маршрутизируемые адреса), numeric endpoint закреплён до HTTP через Microsoft WinHTTP `WINHTTP_OPTION_RESOLUTION_HOSTNAME=165`. Оригинальный hostname сохраняется для TLS/Host; неподдерживаемая настройка — явная ошибка без запроса. Нет cookies, auth, прокси, redirect или HTML/JS. |
| F30 | Fresh getMessage заменяет кэш File; пропавший local path инициирует реальную повторную загрузку; экспорт использует свежую проверку. |
| F35 | Reader request и активный Reader ограничены профилем, чат/message/revision и доступом; известный deny TTL/группы/защиты отзывает разрешение. Повторная проверка после модального согласия на исходный link. |
| F38 | Активная обычная передача с неизвестной политикой отображается нейтральной строкой и поддерживает отмену с подтверждением TDLib; явный запрос недостающей политики. Нейтральная строка не попадает в историю, protected/secret данные исключены. |
| F40 | Очистка viewer-owned protected file ID хранится в mailbox прежней Session, retry с подтверждением до TDLib close; при неподтверждённом результате только DPAPI boolean warning старого профиля, не File ID и не path. |
| F41 | Неотправленный getMessage затрагивает только конкретную ready-задачу; остальные получают повторный таймер. |
| F42 | Явная отметка частичного просмотра при локальном превышении бюджетов rich text/tree/table/album, даже если server is_full=true. Индексы Details сохраняются. |
| F47 | distinct `richTextReference.name`, `richTextReferenceLink.reference_name`, переход и возврат к месту ссылки. |
| F48 | Play привязывается к уже выполняемой загрузке, не дублируя download; independent Fetch/Save сохраняется при отмене Play. Ошибки/таймауты очищают ожидаемое воспроизведение. |
| F51 | Общий native literal document viewer с 2 МиБ, UTF-8/UTF-16 BOM, явным Windows-1251, поиском и ограничением копирования/захвата защищённого; превышение даёт явную ошибку, не обрезание. |
| O10 | Decode DIB выполняет worker с неизменяемым локальным исходником; clipboard publication только UI после повторной проверки контекста, включая guard вокруг EmptyClipboard/SetClipboardData. |
| E06 | Typed `richTextIcon.document` в нативной DirectWrite геометрии, видимый ограниченный файл TDLib, реальный image preview и сохранение буквального mathematical expression; текст, таблица, details и текущий слайд. Спойлеры, protected и пользовательский ресурсный профиль соблюдаются, скрипты не исполняются. |
| E07 | Реальные 5-bit waveform bytes TDLib с bounded decoder и seek bars, 100 измеренных peaks собственного записанного PCM16 в `inputVoiceNote.waveform` с сохранением в Info. Явная настройка звука эмодзи выключена по умолчанию; только пользовательский click, реальный `animatedEmoji.sound:file` через TDLib и local audio decode, запрет в stream/lock/protected и при выключенной анимации. |
| V13 | Карточка документов с размером/расширением, одним ясным действием и настоящим статусом загрузки/отмены/сохранения/повтора. Win32 tracking tooltip полного имени, клавиатурно доступный media action с описанием. |

## Native export regression

В исходной реализации `FILE_RENAME_INFO.FileName` предполагал NUL только из padding. Фактический Win11 тестовый путь длиной 138 UTF-16 units давал 296 байт (20+276) — точно кратно восьми, без NUL, Windows 123. Исправлены explicit NUL, длина без NUL, размер buffer с NUL, нормализованный bound destination, extended DOS path, запрет перезаписи и retarget. Добавлены native regression tests aligned UTF-16/Unicode/конфликт/отмена.

## Проверка

- Portable parser suite 266 pass / 0 fail на последнем локальном прогоне; новые source fixtures wire references, inline icon/math, local truncation, public DNS pin, real waveform packing, measured PCM peak fixture, exact animated emoji sound file and size cap.
- Windows x64 `cargo check --offline --locked --target x86_64-pc-windows-gnu --tests` прошёл на интегрированном snapshot.
- Native test fixtures включают staged copy отмену до commit, точный cleanup ack, NUL alignment/Unicode publication и no overwrite/retarget.
- Реальный запуск нативных тестов под Windows и живые Telegram/WinHTTP paths в восстановленной итерации не подтверждены. Нет тестовых заглушек, fake waveform или генерации музыки/звука. Inline formula показывается буквальным исходным выражением, не выдаётся за TeX-рендеринг.
