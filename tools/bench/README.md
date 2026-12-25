# O02: сравнение неизменённых релизов и кандидата на одном Windows-хосте

Это **подготовка измерений**, а не результат пяти проходов оптимизации. Старые
предрелизные цифры из `BUILD19-BENCHMARK-BASELINE.md` относятся к EXE с SHA-256
`a4e0c50877805adefa763beace02176c9e3041e013be82cbbef28dd9be4e6949`.
Их нельзя выдавать за повторное измерение опубликованного релиза.

## Фиксированная база и проверка целостности

- [Build19 release](https://github.com/kpaakeh/Hadal/releases/tag/v0.0.1-build.19):
  коммит **336737810158f22c693b40bcb7d1c1e231cf8628**.
- [Build19 release assets](https://github.com/kpaakeh/Hadal/releases/expanded_assets/v0.0.1-build.19):
  официальный update ZIP SHA-256
  `6451b40f35d0fde1302e040360a0db5412fccec3eb691346e28c98cad49236b3`,
  portable ZIP SHA-256
  `ed75a572bc400845666cdcc9e2e30f2d1ce9ec0a729da1100e6fb6dfb9921df2`,
  манифест SHA-256
  `622396bb9721e8c7709eb7e5b7665f7ad8fe787cbe63e590c9410b22513c07d3`.
- Проверенный ранее EXE из опубликованного пакета имеет SHA-256
  `7ffe776fa654b5dd9494d37e82e8f9dbe5f32fbe01e2bd9ae1d44c6f732b380b`.
  Скрипт проверяет **все восемь** runtime-файлов по закреплённому точному
  манифесту, его идентификатор коммита и архивный дайджест. Пакеты не
  собираются заново, не меняется флаг benchmark в старом EXE, не подменяется
  старый TDLib/декодер.
- [Build18 release](https://github.com/kpaakeh/Hadal/releases/tag/v0.0.1-build.18):
  коммит e6c46f92fb3ea06344efa750b0bbd9ecf3f14c2d, update ZIP
  SHA-256 `04f8412ddab1f77f3f2c86013256d822934edbd867b53f7b2e5f190dace5d4a1`.
- [Точный исходный Build19 ui_bench.rs](https://raw.githubusercontent.com/kpaakeh/Hadal/336737810158f22c693b40bcb7d1c1e231cf8628/src/ui_bench.rs)
  имеет те же 14 сочетаний аргументов `--ui-bench` и одну и ту же исходную
  синтетическую ленту из 100 сообщений.
- [Build18 main.rs](https://raw.githubusercontent.com/kpaakeh/Hadal/e6c46f92fb3ea06344efa750b0bbd9ecf3f14c2d/src/main.rs)
  имеет скрытый `--bench`/ `--motion-bench`, но **нет** `--ui-bench`.
  Не передавать ему неизвестный CLI: обычный старт может активировать уже
  установленный клиент. Legacy idle использует проверенный `--bench`,
  где нет `startup()`, профиля/TDLib и IPC listener.

## Изоляция

`PrivateDesktop.cs` создаёт уникальный неактивный Win32 desktop, **никогда
не вызывает SwitchDesktop**, запускает проверенный EXE с `STARTUPINFO.lpDesktop`
на этой плоскости, suspended → собственный kill-on-close Job → resume.
Не допускается fallback на пользовательский desktop, даже если API создания
desktop или Job не сработали. Состояние input desktop сверяется до/после.
Ни один чужой HWND, имя окна, экран, история, account, OBS/game или камера не
читаются. Приложение может нарисовать свои окна на частном desktop, но они
не отображаются пользователю. Только собственный процесс/Job завершается при
таймауте; никаких KillProcess по имени или установки.

Каждый trial получает пустой локальный LOCALAPPDATA, APPDATA, TEMP, TMP,
USERPROFILE и минимальный whitelist системных переменных окружения. Сам
`--ui-bench` не проходит штатные функции startup, IPC, Telegram, автообновления.
Копируются исключительно восемь runtime-файлов в новый каталог; никакого
чтения/изменения профиля, установленного экземпляра или пути обновления.

## Как запустить

PowerShell на подключённой Windows, только в специально выделенной папке
проверки. Путь вывода должен ещё не существовать, его родитель — обычная
локальная директория. Сначала **dry-run** (нет `-Execute`):

```powershell
$script = '<isolated source>\tools\bench\Compare-Hadal.ps1'
$params = @{
  Build19RuntimeDirectory = '<verified Build19 runtime directory>'
  Build19Manifest = '<local exact public Hadal-update-Windows-x64.manifest>'
  CandidateRuntimeDirectory = '<isolated optimized candidate runtime>'
  CandidateExeSha256 = '<expected SHA256 of exact optimized candidate>'
  OutputDirectory = '<fresh isolated verification directory>\O02-pilot'
  Repeats = 1
  Scenarios = @('short')
  Modes = @('flat')
}
& $script @params
& $script @params -Execute
```

Pilot должен дать два валидных JSON: Build19 и кандидат соответственно.
Если inactive desktop не доставляет native WM_PAINT, report будет invalid/
timeout и trial остановится. Не обходить это запуском обычного окна без
разрешения владельца; тогда требуется иной совместимый offscreen измеритель
с отдельным обозначением метода, либо интерактивный согласованный тест.

После пилота новый OutputDirectory, Repeats=3, удалить ограничения Scenarios/
Modes. По умолчанию полный common matrix: short/long/history × flat/static/
motion; composer-steady/repaint × flat/static; hidden-idle × motion. 14×3
прогонов каждого EXE, парный порядок AB/BA по номеру повторения. Изменяем только
исполняемую версию, не workload, args, режим или систему. По умолчанию логические
1100×725; отдельная серия 1800×1050 возможна, но Build19 ограничивает ширину 1800,
а шкалу текста использует default, так что видео 1920×1080 и 110% нельзя
выдавать за воспроизведённую конфигурацию. Реальный DPI и клиентский размер
проверяются по отчётам. Совпадение physical history viewport отчётливо отмечено;
если он отличается из-за новой геометрии, результат отражает UX одного окна,
а не чистую эквивалентность вычислительной нагрузки. Native DWM FPS и GPU memory
не измеряются.

Опционально `-Build18UpdateZip '<exact downloaded archive>'` добавляет
отдельный одинаковый 5-секундный legacy hidden demo idle у трёх версий. Старый
режим живёт 90 секунд; завершение собственного Job на 5-й секунде
(`TimedOut=true`) **запланированное завершение resource-sampling**, не UI
timeout. Нет p95/p99 Build18 в этом файле, нельзя смешивать с `--ui-bench`.

## Артефакты и критерии

- plan.json: SHA каждого runtime, версия, параметры, OS/CPU/RAM без
  серийных номеров/имён пользователя, ambient uncontrolled load.
- *-app.json: реальные native input→paint samples и таймауты, cold layout,
  warm p50/95/99 (80 samples, p99 фактически почти максимум!), CPU work,
  motion ticks, renderer/layout/accessibility/cache counters.
- runs.ndjson: внешний elapsed/CPU/IO, peak working set, sampled peak
  private bytes, GDI/USER handles владельца **только** конкретного запуска.
  Внешний CPU относится всему процессу, а не только warm workload. GPU=null.
- pairs.json/summary.json: валидные пары требуют одинакового DPI/размера,
  loaded rows, draft units, expected event count и effective motion.
  Скрипт не усредняет невалидные прогоны, не выдаёт отказы/таймауты за выигрыш.
  Медиана per-run p95/p99, не слияние холодных и тёплых замеров.

## Оставшиеся отдельные нагрузки до пяти проходов

1. **Глубокая прокрутка.** Текущий неизменённый native scenario history содержит
   100 строк, но чередует колесо +120/-120 рядом с последней позицией. Это
   корректная общая база, но не deep-scroll тест. Для этой задачи добавлен
   отдельный `ExternalDemo.cs`: Build18/19 и кандидат открываются в скрытом
   demo `--bench`, без сети; 100 одинаковых сообщений отправляются в один
   локальный диалог через его native editor, затем колесо проходит 24 шага
   вверх и обратно, снимая hash собственных memory DIB каждого кадра. Также
   проверяются короткий и 10k Unicode draft, открытие панели emoji с её
   собственным визуальным изменением. `PrintWindow` рендерит только HWND
   процесса, не экран; это внешняя forced-render latency, не native
   input→paint и не compositor FPS. Неуспешный hidden rendering, неверный
   scroll/hash/roundtrip отмечаются как invalid, без видимого fallback.
   Добавить `-IncludeExternalDemo` либо `-ExternalOnly` к параметрам
   `Compare-Hadal.ps1` ниже; для Build18 обязательно точный `-Build18UpdateZip`.

2. **Media/emoji/picker.** Common fixture реально содержит текстовые emoji и
   длинный Unicode draft, но не реальные file/thumbnail/TGS/WebM decode jobs.
   Нужна отдельная кандидатная reproducer-серия из собственных локальных
   PNG/WebP/TGS fixtures, без сети, с одинаковыми размерами/ID,
   измерить scroll picker, cache hit/miss, очередь decoder, skipped frames,
   память после ухода. Не подменять отсутствие сравнимого старого fixture
   чужими цифрами; старый immutable EXE допускает лишь точно известные
   workload. Сравнение новых сценариев между контрольными сборками пяти
   оптимизаций возможно после завершения функций.
3. **Длинный форматированный ввод.** Общий long native benchmark вводит
   длинный Unicode draft, но не множество сущностей. Новый isolated
   `rich::native_mixed_composer_input_p95_p99` проверяет реальный RichEdit
   EM_REPLACESEL→EN_CHANGE 3–10k UTF16 с форматами и exact entity roundtrip;
   новый Windows native тест сравнивать между одинаковыми кандидатными
   версиями. Для опубликованного Build19 он отсутствует, поэтому
   ранее измеренные алгоритмические O05 reference vs new results не
   выдаются за latency опубликованного GUI.
4. **OBS/игра и физическая частота кадров.** Сейчас только штатная ambient
   нагрузка, без намеренного запуска OBS/игры/foreground и без захвата экрана.
   У пользователя разрешения на реальный фон и просмотр не спрашивали.
   Не измерены compositor FPS, input-to-photon, GPU, missed vsync, реальный
   Telegram decode/download. Для реального парного сравнения потребуются
   явно разрешённые одинаковый OBS scene/encoder, окно/настройки игры,
   тестовая сеть/аккаунт при необходимости. При сравнении частоты кадров
   видео 60fps записи не равно fps приложения.

## Кандидатная расширенная серия (после базового измерения)

`candidate-extended.patch` — отдельный **неприменённый** patch. После сохранения
точного первоначального функционального кандидата и завершения общего
AB/BA baseline можно выполнить `git apply --check tools/bench/candidate-extended.patch`,
затем применить, собрать и проверить. Он добавляет `--ui-bench` кейсы
`deep-history`, `media-history`, `mixed-composer`, `emoji-picker`, `visible-idle`
(без изменения существующих сценариев). Измерения кандидатов с одним и тем
же patch/workload не являются сравнением этих новых сценариев с Build18/19.
Фикстура 300 строк, масштаб текста 110%, точные локальные PNG/TGS, запись
готовых bitmap/очередей/памяти кеша, проверка фактического offset и exact
Unicode/entity roundtrip; `visible-idle` 3 секунды. WebM/видеодекод не покрыт.
Новые сценарии требуют действительно приватный неактивный `HadalBench_`
desktop. Patch проверяется отдельно; данные измерений ещё не получены.

## Полный набор Rust-тестов в приватном desktop

```powershell
Add-Type -Path @("$PSScriptRoot/PrivateDesktop.cs","$PSScriptRoot/ExternalDemo.cs")
[HadalBench.PrivateDesktop]::RunTests($testExecutable,@('--test-threads=1','--nocapture'),$freshFixtureDir,$freshStdout,$freshStderr,600000)
```
Запускаются только точный указанный EXE и его дочерние процессы в одном job;
рабочая директория EXE сохраняется, APPDATA/LOCALAPPDATA/TEMP/USERPROFILE
изолированы, stdout/stderr записываются в новые файлы. Никаких `--ignored`
или `--include-ignored`; реальные интеграционные тесты требуют отдельного
разрешения. `Add-Type` двух C# файлов на реальном Windows успешно проверен;
полноценные прогоны — отдельная стадия измерений и проверки.
