---
id: gui.musicscope-visual-acceptance
status: accepted
type: acceptance-plan
sources:
  - v2-docs/gui/musicscope-ux.md
  - v2-docs/quality/visual-matrix.md
  - v2-docs/quality/artifact-provenance.md
  - app2/examples/capture_window.rs
  - app2/examples/capture_window/home.rs
  - app2/examples/capture_window/home/listening.rs
  - app2/examples/capture_window/home/local_acceptance.rs
  - app2/examples/capture_window/home/shelf_motion.rs
  - app2/examples/capture_window/shell.rs
  - app2/examples/capture_window/liked.rs
  - app2/examples/capture_window/music.rs
  - app2/src/ui/home/sources.rs
  - app2/src/ui/home/acceptance.rs
  - app2/src/ui/workspace/navigation/space_switcher.rs
  - app2/src/ui/music/search.rs
  - app2/src/playback/queue_resume.rs
  - experiments/musicscope/verify_search_queue_scope.py
  - app2/src/state.rs
  - app2/src/state/home.rs
  - app2/src/ui/music/collections/header.rs
  - app2/src/ui/music/collections/filters.rs
  - app2/src/ui/design_system/controls.rs
  - app2/src/ui/design_system/adaptive_layout.rs
  - app2/src/ui/fluid_glass/tokens.rs
depends_on:
  - gui.musicscope-ux
  - quality.visual-matrix
  - quality.artifact-provenance
related:
  - gui.interaction
  - quality.quality-gates
---

# Визуальная приёмка MusicScope

## Назначение

Проверяемый план приёмки для [UX MusicScope](musicscope-ux.md): какие окна,
DPI, состояния, кадры и деревья доступности нужны, чтобы считать клетку
`PASS`, и какие команды воспроизводят доказательство. Документ не заменяет
[матрицу нативных экранов](../quality/visual-matrix.md) и не ослабляет её
правила: без пары «PNG + A11y/отчёт» из одного прогона клетка остаётся `OPEN`.

## Границы

- Приёмка относится к нативному Windows-клиенту, GPUI Direct3D 11.
- `SpaceSwitcher` и `HomeModeControl` реализованы в TIM-62. Сценарий
  `--musicscope-ux` **NOT IMPLEMENTED**; существующий `--home combined`
  подтверждает переключатель пространства и выбор профиля, но не полную
  матрицу A01–A20. Клетки, которых нет в новом прогоне, остаются `NOT VERIFIED`.
- Финальная визуальная приёмка нового UX (PNG + A11y + `report.json` +
  provenance) остаётся в TIM-62.
- Существующие сценарии `--home`, `--shell`, `--library-stage4`,
  `--music-pages` подтверждают только те состояния, которые проверяют.
- Команда «Подключения» в меню источников открывает раздел сервисов в начале
  страницы настроек и переводит фокус на его заголовок.
- Глобальная точка входа `Ctrl+Shift+S`/`OpenSpaceSwitcher`, кнопка
  `Пространство` в панели инструментов, фокус фильтра History и восстановление
  прокрутки по `SpaceKey` проверены модульными тестами
  (`the_global_space_action_opens_the_library_switcher`,
  `the_toolbar_space_button_focuses_the_history_filter`,
  `the_space_menu_handles_home_end_and_down_keys`,
  `switching_space_restores_the_previous_scroll_position`); нативные кадры для
  них остаются `NOT VERIFIED`.
- Каталог `app2/target/acceptance/` в Git не входит; пути ниже — локальные
  артефакты машины приёмки.

## Прогон TIM-62: переключатель пространства

| Поле | Значение |
| --- | --- |
| База | `425141a2` (`main`) |
| Ветка | `wave/integration-2026-12-07b` |
| Target | `app2\target` |
| Feature flags | `--features capture` |
| Бинарь | `app2\target\debug\examples\capture-window.exe` |
| SHA-256 бинаря | `50fe5202635a72f006d332a475ae6d4bb388261c8449e4c01fad2d556216592d` |
| Размер | 104 319 488 байт |
| Состояние дерева | чистое; коммит `5edaf147` |
| Provenance | `app2\target\acceptance\wave-2026-12-07b\artifact-provenance.json`; `binaryNotOlderThanCommit = false`, поэтому клетка `PARTIAL` |
| Команда | `capture-window --home app2\target\acceptance\wave-2026-12-07b\combined combined-1920` |
| Окна | 1920×1080, 800×400, 800×400 @ 150% (1200×600 px) |
| Результат | PARTIAL: PNG и парные A11y JSON сняты; `report.json` и `artifact-provenance.json` не созданы, поэтому клетка не `PASS` |

Сценарий проверяет: закрытый триггер `Пространство · Все`, открытое меню
`Role::Menu` с пунктами `Role::MenuItem`, выбор профиля Jellyfin, сохранение
фокуса на триггере и возврат на `All`. Полная матрица A01–A20 и режимы
`Главная площадки`/`Для вас` требуют отдельного `--musicscope-ux`.

## Подготовленный срез TIM-116: локальный режим «Для вас»

В `capture-window --home <каталог кадров> listening <test.wav>` используйте
синтетический PCM WAV длительностью не менее 20 секунд. В Windows задайте
`MEDIADEKA_LOCALIZATION_CAPTURE=1` для процесса захвата: libmpv использует
`ao=null`, а API гостевой витрины заменяется пустым локальным ответом.
Сценарий добавляет исходный файл и его архивную копию в тестовый плейлист,
пишет измеренную историю и локальную отметку «Нравится» и подставляет
синтетические витрины нескольких площадок без токенов. На 800 × 400 DIP при 96/144 DPI
сначала проверяется восстановление позиции штатным плеером. Затем клавиатурой
выбираются «На компьютере» → «Для вас»: пункт «Главная площадки» в меню
объясняет недоступность и не объявляет `Click`; выбор «Для вас» возвращает
фокус триггеру, не показывает сервисную витрину и не заменяет играющую очередь.
Прежний сценарий искал кнопку очереди «Для вас» в режиме «Обзор»,
где этот блок больше не строится. Запись прогресса, кадр паузы и повторный
запуск имеют отдельные сроки ожидания, чтобы чтение кадра с GPU и сохранение
PNG не расходовали срок перехода плеера. Восстановление позиции
проверяется по смене ревизии очереди и текущему индексу. Появление записи
в журнале проверяется своим сроком после подтверждения позиции.

Фикстура сохраняет пары `home-<scene>-local-{overview,modes,for-you}.{png,json}`
и `home-<scene>-for-you{,-queue}.{png,json}`,
`home-<scene>-local-snapshots.{png,json}` с локальными полками, плюс
`home-<scene>-local-mode-playback.json` со статусом, ревизией очереди,
её длиной и текущей позицией в очереди до и после выбора режима.
Сценарий дополняет A06/A09/A10/A14. Для загрузки и пустой гостевой главной
действуют штатные `--home <каталог> skeleton` и `empty`. Сценарий
`soundcloud-partial` открывает «Главную площадки» в синтетическом профиле
SoundCloud, проверяет статус частичного обновления и снимает пары до и после
прокрутки к сохранённой ленте подписок при 96 и 144 DPI.

На чистом `119bbc70` в `D:/md-1213/sol116/acceptance/baseline` получены
пары `combined-1920`, `skeleton`, `empty` и `fresh`. SHA-256 EXE
`835540b05929a5f41bca003e75f61ecbb232cd4f7e3154760336a0b9437aa038`,
признаки сборки `capture,embedded-dxbc`. В All переключатель показывает
«Обзор», а заголовок — «Для вас»; в режиме «Для вас» заголовок «Главная».
Старый `soundcloud-partial` записал пустую медиатеку без A11y, поэтому
этот артефакт не доказывает частичное состояние главной. Старый `listening`
завершился на ожидании снятия паузы после первого кадра. Зачёт этого
прогона ограничен успешными сценариями. На `d760e7b3` кадры Overview,
Service и For You при 96/144 DPI и имена соответствующих Heading совпали
с контрактом. `soundcloud-partial` снял статус и остающуюся ленту из
одного прогона при обоих DPI. `skeleton` подтвердил статус холодной
загрузки и пульсацию. Артефакты и provenance сохранены в
`D:/md-1213/sol116/acceptance/d760e7b3`.

В `928c815c` `listening` прошёл в трёх размерах. В 800 × 400 DIP при
96/144 DPI первый кадр Local показывает заголовок «Для вас», фокус на
переключателе режима и статусы загрузки локальных снимков. Следующие кадры
и A11y подтверждают «Ежедневный микс», «Недавно добавленное», «На повторе» и
«Забытые любимые» с одинаковым порядком предпросмотра в двух размерах.
Ревизия, индекс и длина очереди совпали до и после All → Local → «Для вас»,
плеер сохранил состояние воспроизведения. Escape вернул фокус кнопке
очереди. Сырые пары и отчёты лежат в `D:/md-1213/sol116/acceptance/928c815c`.

Полная приёмка TIM-116 остаётся открытой. Остаток включает происхождение
внешних рекомендаций, стабильность всех снимков после перезапуска,
редактирование полок и остальные сочетания пространства и режима.

## TIM-149: локальная персонализация, волна и измеренное время

В Windows выполните `capture-window --home <каталог> local-acceptance`
с `MEDIADEKA_LOCALIZATION_CAPTURE=1`. Без параметра сценарий открывает
800 × 400 DIP при 144 DPI. Параметры `wide` и `compact` открывают
1500 × 850 и 800 × 400 DIP при 96 DPI соответственно. Каждому прогону
соответствует новый профиль. Используются два синтетических PCM-файла
длительностью 10 секунд, два измерения по 7500 мс за последние дни и
архивное измерение с локальной отметкой «Нравится». Аудиовыход libmpv —
`null`.

В меню локального файла без подключений отсутствует «Радио по треку».
После загрузки снимков Tab и Enter выключают персонализацию. Тест ждёт,
пока настройка сохранится, проверяет исчезновение персональных полок,
сохранение «Недавно добавленного» и ту же очередь. В статистике должна
отображаться сумма 15 секунд и два измеренных прослушивания. Затем тест
повторно включает персонализацию и запускает «Локальную волну». Компактная
очередь содержит обе локальные записи, плеер продвигает позицию. Кнопка
«Текст песни» нижнего плеера открывает текст из тестового LRC. Escape
возвращает фокус к кнопке и сохраняет запись и очередь. После исчерпания
локальных кандидатов «Для вас» показывает одно доступное сообщение. Его текст
целиком помещается в первый экран при нулевой прокрутке. Обе кнопки блока
доступны, фокус остаётся на кнопке «Текст песни».

Пары PNG и A11y фиксируют меню трека, включённый и выключенный режимы,
статистику, проигрывание и исчерпание волны. Для последнего состояния
`local-wave-exhausted-geometry.json` фиксирует границы отрисованного текста и
первого экрана в DIP, смещение прокрутки, фокус, число сообщений и кнопки.
В режиме `compact` в том же профиле сценарий затем запускает локальную волну
из «Обзора» пространства «Вся музыка». Пара `local-overview-wave-exhausted`
и отчёт геометрии фиксируют сообщение, кнопки и фокус на кнопке волны.
`local-acceptance.json` сохраняет
настройку профиля, состояния очереди, число и сумму измерений,
позицию волны и данные GPU. Этот сценарий не использует API и аккаунты
ListenBrainz, модели, стороннее радио и пользовательскую библиотеку.

## TIM-112: headless-проверка поиска и очереди

База [`778478c7`](https://github.com/starsinc1708/mediadeka/commit/778478c7d7bc319e9b19d90e5c2c7292e4bebb59),
дерево `39df58045ba1ae16df34813371aefb7827b75914`. Из облачного Linux
worktree, Python 3 и `rustc` 1.100.0 с edition 2024:

```text
python3 experiments/musicscope/verify_search_queue_scope.py
```

Стенд извлекает тела `apply_sidebar_space`, `retarget_catalog_search`,
`connected_search_sources`, `SearchSources`, `SpaceKey`, `Request::drop` и
методы очереди/снимка из исходников. GPUI, список подключений, регистрация
запросов и трековые DTO заменены фикстурами, временный тестовый бинарь
удаляется после запуска. Сетевой клиент и основной бинарь не запускаются.

| Шаг на маршруте Search, текст запроса одинаков | Передаваемый scope | Проверенный инвариант |
| --- | --- | --- |
| Spotify (`same-id`) → Яндекс Музыка (`same-id`) | Каждый раз только точная пара `(provider, profile_id)`; совпадающий текст ID не смешивает сервисы | Снимок очереди тот же; при выборе Яндекса активная сессия остаётся Spotify |
| На компьютере → Все источники | Только Local, затем Local + обе подключённые пары; флаг независимой выдачи только в All | Старый `Request::drop` устанавливает флаг отмены; повторный выбор любого из четырёх видов не запускает повторную регистрацию |
| Отсоединённый профиль Spotify, сохранённый в синтетическом пункте меню | Нового запроса нет, сохраняются выбор All и его активный запрос | Источник недоступен даже при подключённом другом профиле той же площадки; очередь и сессия не меняются |

После каждого шага тот же `Arc` плана, ревизия 1, порядок `[2,1,0]`,
те же треки/привязки, курсор `Some(1)`, запись `now`, позиция 42,5 с и
`Repeat::All`. Успешный прогон подтверждает только часть headless-контракта,
не доставку поздних асинхронных ответов, внешний поиск, фактическое
воспроизведение или запись состояния на диск. Ни кадры, ни UIA, ни hash
Windows EXE не получены. Нативные DPI/клавиатура/фокус, источники звука и
назначения действий, остальные профили и offline/partial остаются `OPEN`.
Этот прогон не дублирует маршрут History (TIM-136) и «Для вас» (TIM-116).

## Базовый прогон этой ревизии

| Поле | Значение |
| --- | --- |
| База | `eb3cfe4f60da197552e30f45e7e0b5e2797b7bb9` (`main`) |
| Ветка | `task/TIM-50-space-ux-completion` |
| Worktree | `C:\Users\starsinc\.local\share\opencode\worktree\b9e958\wave-gui` |
| Target | `app2\target` (внутри worktree) |
| Feature flags | `--features capture` для `capture-window` |
| Бинарь | `app2\target\debug\examples\capture-window.exe` |
| SHA-256 бинаря | `3ccffcccfac3fe0448afe4e2921a4848747a15b0bcc14d798379862b8ba8c3db` |
| Размер и время | 103 989 760 байт, `2026-12-07T03:33:47.0934569+04:00` |
| Состояние дерева | на момент захвата изменён только `v2-docs/gui/musicscope-ux.md`; код интерфейса не менялся |

Бинарь собран из чистой базы до правки документации. Результаты ниже помечены
как baseline текущей реализации, а не как приёмка закоммиченной ревизии с
новым UX.

## Команды

Из корня worktree:

```powershell
$wt = 'C:\Users\starsinc\.local\share\opencode\worktree\b9e958\wave-gui'
$env:CARGO_TARGET_DIR = Join-Path $wt 'app2\target'
Set-Location (Join-Path $wt 'app2')
cargo build --locked --features capture --example capture-window

$capture = Join-Path $env:CARGO_TARGET_DIR 'debug\examples\capture-window.exe'
$accept = Join-Path $env:CARGO_TARGET_DIR 'acceptance\TIM-50'

& $capture --shell (Join-Path $accept 'baseline-shell') --guest-routes-only
& $capture --home (Join-Path $accept 'baseline-shelf-motion') shelf-motion
& $capture --home (Join-Path $accept 'baseline-fresh') fresh
& $capture --home (Join-Path $accept 'baseline-workspace') workspace
& $capture --library-stage4 (Join-Path $accept 'baseline-library') wide
& $capture --home (Join-Path $accept 'baseline-combined') combined-1920 <profile>
```

`<profile>` — изолированный профиль с подключёнными аккаунтами. Профиль
пользователя для автоматической приёмки не используется.

Проверка происхождения:

```powershell
pwsh -NoProfile -File (Join-Path $wt 'scripts\Get-BinaryProvenance.ps1') `
    -Binary $capture `
    -TargetDir $env:CARGO_TARGET_DIR `
    -Features 'capture' `
    -CargoProfile 'dev' `
    -OutputFile (Join-Path $accept 'artifact-provenance.json')
```

## Состояние baseline-прогонов

| ID | Сценарий | Команда | Результат | Что подтверждает |
| --- | --- | --- | --- | --- |
| B01 | Гостевая оболочка, 1920 × 1080 | `--shell ... --guest-routes-only` | PASS | Текущая главная, загрузка, пусто, ошибка, пустые альбомы/исполнители/плейлисты; парные A11y. |
| B02 | Гостевая оболочка, 800 × 400 | `--shell ... --guest-routes-only` | PASS | Текущая компактная шапка, пустые состояния и нижний плеер; парные A11y. |
| B03 | Полка и клавиатура, 800 × 400 | `--home ... shelf-motion` | PARTIAL | Есть PNG и `shelf-motion.json`, но нет парного A11y; подтверждены карточки, 5 колонок и клавиатурный переход, семантика — нет. |
| B04 | Полка и клавиатура, 800 × 400 @ 150 % | `--home ... shelf-motion` | PARTIAL | Есть PNG 1200 × 600 и `shelf-motion.json`, A11y нет. Заголовки карточек обрезаны многоточием; вертикального обрезания нет. |
| B05 | Главная, 1920 × 1080 | `--home ... workspace` | FAIL | Кадр `home-desktop-fresh.png` снят; сценарий остановился на проверке клавиатурного перехода сайдбара, поэтому 800 × 400 и 150 % не получены. |
| B06 | Медиатека, 1920 × 1080 | `--library-stage4 ... wide` | FAIL | Кадры `tracks.png` и выбора сняты; сценарий остановился на запуске строки без `libmpv-2.dll`. Второй сцены и A11y нет. |
| B07 | Пустая главная, 1500/800 | `--home ... empty` | FAIL | Временный профиль получил `fresh` вместо `empty`; кадров нет. |
| B08 | Скелетон, 1500 × 850 | `--home ... skeleton` | FAIL | Два PNG записаны, но проверка пульсации не изменила пиксель; A11y нет. |

Вывод: существующие сценарии дают пригодный baseline для шапки, пустых
состояний, карточек, 800 × 400 и 150 % DPI, но не для переключателя
пространства, режимов главной и матрицы состояний нового UX. Неудачные
сценарии не считаются `PASS` и не заменяют новый сценарий.

## Сохранённые baseline-артефакты

Пути указаны от корня worktree.

| Артефакт | Размер | SHA-256 |
| --- | ---: | --- |
| `app2\target\acceptance\TIM-50\baseline-shell\guest-desktop\guest-ready.png` | 1 223 781 | `7ed5d86e7d5ca533944d22da4ac85ece6bd6adea7b76825c591e8958d5bca12e` |
| `...\guest-desktop\guest-ready-a11y.json` | 19 928 | `714b36f4a0ddf2bfca3f8220dcd6f6478767569979a3e5a6c8b21f4fce315532` |
| `...\guest-minimum\guest-ready.png` | 226 262 | `9258f6f3e41a96d10147124db0af6ab0f1bdb6eb3e0f627c81f9b177f631bede` |
| `...\guest-minimum\guest-ready-a11y.json` | 18 688 | `68edda89e7b42b6d1f3782adb522ebd9d2d5fd8828108341bbc0e4e6f999e53f` |
| `...\guest-minimum\home-empty.png` | 232 194 | `766190a208ed4d558b5ee610afb92e1580fac50090bd389ff0d7f00255437320` |
| `...\guest-minimum\home-empty-a11y.json` | 17 362 | `8aa2adf71ced8651055a6b8cbf22ccab98d79ae8e7452a734e9c3c184e1410a5` |
| `...\guest-minimum\albums-empty.png` | 264 969 | `e417a5657ec6723be255c62e3d5b7945ecc70906dff246fb677c59dde3451d34` |
| `...\guest-minimum\albums-empty-a11y.json` | 19 726 | `19aa47dba71f973e17bd651b7bba2fcfae1d1dadb3e3e951b74debbdce34669a` |
| `app2\target\acceptance\TIM-50\baseline-shelf-motion\minimum\00-rest.png` | 240 410 | `4886a191cc97b2b4fa458b33796df6a7c750c723a5ebe3d0c6495ecdb3e8dc72` |
| `...\minimum\shelf-motion.json` | 1 019 | `16743f5c6b47b1f04c9d0598532bd9e8a7f7af164aae4912233a452fcb4d6893` |
| `...\minimum-150\00-rest.png` | 630 479 | `b441bfba9c798347b732679aa40ad0510795b921fa39dbf028045f12c4fca7d0` |
| `...\minimum-150\shelf-motion.json` | 1 024 | `5666fac7df0d838c125d6b3f8ffd8f65f9cd66e2e984b39112776ecdeb358147` |
| `app2\target\acceptance\TIM-50\baseline-workspace\home-desktop-fresh.png` | 1 897 851 | `a15f75c6df7bd7bc30c9ed0ab0b5402867b5a9d053521f162cd9a09b153636c1` |

Наблюдения по baseline (не приёмка нового макета):

- `guest-desktop/guest-ready.png` показывает `Площадки · Все` в правом верхнем
  углу; отдельного переключателя режима и вкладок `Обзор`/`Моя волна` нет.
- `guest-minimum/home-empty.png` показывает `Главная` и `Площадки · Все` в одной
  строке; это подтверждает, что компактная шапка вмещает переключатель при
  пустом состоянии.
- `guest-minimum/guest-ready.png` показывает карточки без видимой строки
  площадок в первом экране; это подтверждает необходимость закрепить
  переключатель в шапке, а не в потоке ленты.
- `minimum-150/00-rest.png` — физический кадр 1200 × 600 при 800 × 400 DIP и
  150 %; карточки и нижний плеер не обрезаны, но переключатель пространства
  отсутствует.
- `guest-source-menu-a11y.json` фиксирует текущую семантику чипов: триггер
  `Button` с `expanded`, панель `TabList`, строки `Tab` с `selected`. Это
  baseline ряда чипов, а не целевая семантика dropdown: новый `SpaceSwitcher`
  использует существующий `MenuLayout` — `Role::Menu`/`Role::MenuItem` с
  `aria_selected`, как `overlay::Select`.

## Матрица приёмки нового UX

Каждая строка требует PNG и парный JSON из одного прогона. Пока сценарий
`--musicscope-ux` не реализован, все строки — `NOT VERIFIED`.

| ID | Сценарий | Окно / DPI | Обязательные файлы | Проверка |
| --- | --- | --- | --- | --- |
| A01 | All, `Обзор` (`Page::Home`) | 1920×1080, 800×400, 800×400@150 | `all-overview-<size>.png` + `-a11y.json` | Заголовок, `Пространство · Все`, `Обзор` вне `TabList`, ровно 4 `Tab`, карточки; My Wave нет |
| A02 | All, `Треки` / `Альбомы` | те же | `all-tracks-<size>.png`, `all-albums-<size>.png` + A11y | Сетка 8/4, строки 42/36, колонки не наложены |
| A03 | Spotify, `Обзор` | те же | `spotify-overview-<size>.png` + A11y | Площадка только в переключателе, счётчик, карточка My Wave отсутствует или неактивна |
| A04 | Spotify Profile, `Обзор` + radio/station card | 1920, 800 | `spotify-overview-<size>.png`, `spotify-radio-<size>.png` + A11y | Карточка — CTA, не вкладка; запуск только по действию |
| A05 | Яндекс Музыка Profile, `Обзор` + My Wave | те же | `yandex-overview-<size>.png`, `yandex-wave-<size>.png` + A11y | Профиль, карточка волны, «Антислоп» не меняет чужие источники |
| A06 | Local, `Обзор` и `Треки` | те же | `local-overview-<size>.png`, `local-tracks-<size>.png` + A11y | Нет credentials/My Wave; Local доступен и гостю |
| A07 | Переключатель closed/open/focus | 1920, 800, 800@150 | `switcher-closed.png`, `switcher-open.png`, `switcher-focus.png` + A11y | Trigger 32/px10/gap6, menu radius 12/padding 6/rows 34 (32 при высоте <500), `Menu`/`MenuItem`, `expanded`, `selected`, возврат Esc |
| A08 | Переключатель disabled/static/pending | 800, 800@150 | `switcher-disabled.png`, `switcher-static.png`, `switcher-pending.png` + A11y | Disabled/static: нет `Click` в `on_action`, есть `description`; Tab-обход не попадает на триггер. Pending: триггер в Tab, есть `Role::Status`/`ProgressIndicator` с `label=space.pending`; ошибка возвращает Closed |
| A09 | Режим `Обзор` → `Главная сервиса` | 1920, 800 | `mode-overview.png`, `mode-service.png` + JSON | Смена контента, фокус на триггере, плеер не пересоздан |
| A10 | `Для вас` доступен / disabled | 1920, 800 | `mode-for-you.png`, `mode-for-you-disabled.png` + A11y | Персональные карточки, причина disabled, отсутствие ложного микса |
| A11 | Loading / Partial / Unavailable | 1920, 800 | `state-loading.png`, `state-partial.png`, `state-unavailable.png` + A11y | Тексты, `Role::Status`/`label`, действия, loaded rows не исчезают; live — ручная проверка |
| A12 | Empty / Error / Stale | 1920, 800 | `state-empty.png`, `state-error.png`, `state-stale.png` + A11y | Разные роли/иконки, Retry, время, отсутствие сдвига строк |
| A13 | 800 × 400 overflow | 800 | `compact-selection.png`, `compact-filters.png`, `compact-playlists.png` + JSON | Не более 2 строк действий, меню поверх, нет наложения на плеер; страница без горизонтального скролла |
| A14 | 150 % DPI | 800×400@150 | `compact-150.png`, `switcher-150.png` + A11y | DIP не дробятся, 36 DIP строки = 54 px, 34 DIP меню = 51 px; многоточие допустимо, вертикального обрезания нет |
| A15 | High contrast / reduced motion | 1920, 800@150 | `contrast.png`, `reduced.png` + A11y | Непрозрачные токены, статичный skeleton, фокус видим |
| A16 | Provider, `Обзор` | 1920, 800, 800@150 | `provider-overview-<size>.png` + A11y | Provider без `Главной сервиса`, профиль не подставляется |
| A17 | Profile, `Главная сервиса` | 1920, 800, 800@150 | `profile-service-<size>.png` + A11y | Один `FeedSource`, профиль в переключателе, вкладки не новые |
| A18 | Guest, витрина | 1920, 800, 800@150 | `guest-showcase-<size>.png` + A11y | Переключателя режима нет; Local доступен; витрина не Profile |
| A19 | Stale / Error на 800@150 | 800@150 | `state-stale-150.png`, `state-error-150.png` + A11y | Метка/ошибка читаемы, строки не сдвинуты, фокус сохранён |
| A20 | Static и Pending на 800@150 | 800@150 | `switcher-static-150.png`, `switcher-pending-150.png` + A11y | Static не в Tab, без `Click`, с `description`; Pending в Tab, статус-узел `space.pending`, фокус не теряется |

`800×400@150` означает окно 800 × 400 DIP с `dpi = 144`; физический кадр —
1200 × 600. Для 1920 × 1080 физический кадр совпадает с DIP при 96 DPI.

## Граница A11y закреплённой gpui

В закреплённой ревизии gpui нет `aria_busy`/`aria_disabled`, а
`window/a11y/debug.rs` не сериализует `busy`, `disabled` и `live`. Поэтому
автоматический PASS использует только существующие сигналы:

- Pending: `Role::Status` или `Role::ProgressIndicator` с `label =
  space.pending`; триггер остаётся в Tab-обходе, `gpui_focus` остаётся на нём.
- Disabled/static: в `aria.on_action` нет `Click`; есть `description`
  (`space.static-description`); Tab-обход не попадает на узел.
- Live: ручная проверка скринридером. Автоматизация — отдельная задача на
  расширение форка gpui и `window/a11y/debug.rs`, зависимость TIM-62, а не
  текущее поведение.

## Маппинг данных и отчёты

| Данные | Ожидаемое состояние | Что проверяет сценарий |
| --- | --- | --- |
| `HomeContent::Loading` | `S-Load` | skeleton/индикатор, фокус, `Role::Status`/`label` |
| `HomeContent::Fresh` (непустой) | populated | заполненная сетка/список |
| `HomeContent::Fresh` (пустой) | `S-Empty` | нейтральное пусто, не `Alert` |
| `HomeContent::Partial { .. }` | `S-Partial` | загруженные строки + счётчик источников |
| `HomeContent::Cached { .. }` | `S-Stale` (+ `S-Unavail`) | время, фон, сохранённые строки |
| `HomeContent::Empty(Issue::Provider(auth/network/revoked))` | `S-Unavail` | причина и действия входа/повтора |
| `HomeContent::Empty(Issue::Provider(other))` | `S-Error` | `Alert`, Retry, остальной экран |
| `HomeContent::Empty(Issue::Storage(_))` | `S-Error` | сообщение хранилища, Retry |
| `Screen::Failed(Failure { .. })` | страничный `S-Error` | Retry/отмена по intent |

`report.json` обязателен для интерактивных клеток и содержит:

- окно в DIP, DPI и физический размер кадра;
- геометрию titlebar, rail, content margin, player;
- верх/высоту шапки, tabs, первой строки/карточки;
- границы меню, его ширину/высоту, число видимых строк и сторону открытия;
- фокус (`gpui_focus`), `aria.role`, `aria.label`, `aria.description`,
  `aria.on_action`, `expanded`, `selected`;
- `tab_order`: последовательность `gpui_focus` после Tab/Shift+Tab для
  Pending, Disabled и static;
- для 800 × 400 — `page_horizontal_scroll = false`,
  `tabs_horizontal_scroll` и `menu_internal_scroll`;
- для 150 % — DIP и px для строки, триггера, меню и вкладки.

`report.json` не содержит `busy`, `disabled` и `live`: закреплённая ревизия gpui
их не экспортирует. Pending/Disabled проверяются по `Role::Status`,
`on_action`, `description` и результату Tab-обхода; live-регион — только
вручную или отдельной задачей на расширение `window/a11y/debug.rs`.

`artifact-provenance.json` создаётся
`scripts/Get-BinaryProvenance.ps1` и фиксирует worktree, target, commit,
branch, dirty entries, features/profile, путь и SHA-256 бинаря, checks
`binaryInsideTarget`, `targetInsideWorktree`, `sha256MatchesRecorded`,
`binaryNotOlderThanCommit`, `cleanTree`. Без него клетка интерактивной
приёмки не `PASS`.

## Предлагаемый сценарий `--musicscope-ux`

Сценарий добавляется в `capture-window` под `feature = "capture"` отдельной
задачей; в TIM-50 он только специфицирован.

```text
--musicscope-ux <каталог кадров> [spaces|modes|states|compact] [<профиль>]
```

Обязательные проверки сценария:

1. Для каждого пространства (All, Spotify, Яндекс Музыка, Local) открыть
   `Обзор`, затем `Треки` и `Альбомы`; снять PNG и A11y на 1920, 800 и 800@150.
2. Открыть переключатель клавиатурой (`Enter`), пройти `↓`, выбрать `Esc`,
   проверить `expanded`, `selected` и возврат фокуса.
3. Переключить режим `Обзор` → `Главная сервиса` → `Для вас`; проверить, что
   текущий трек, очередь и позиция плеера не изменились.
4. Для состояния `Partial` оставить один источник отказавшим, для `Stale` —
   сохранённый снимок; проверить, что загруженные строки не исчезают.
5. Для `Empty` не подменять пустоту ошибкой; для `Error` оставить работающий
   остальной экран.
6. На 800 × 400 проверить отсутствие горизонтального скролла страницы,
   наложения меню на плеер и скрытых действий; отдельно допустить прокрутку
   строки вкладок и внутреннюю прокрутку меню. На 150 % — отсутствие
   вертикального обрезания и многоточие только по горизонтали.
7. Сохранить `report.json` с окном, DPI, геометрией шапки, меню, строк и
   флагами прокрутки.

Ожидаемые артефакты: `*.png`, `*-a11y.json`, `report.json`,
`artifact-provenance.json`. Без `report.json` интерактивная клетка не `PASS`.

## Что сохранять для ревью

- PNG кадра без обрезки UI и с полным окном.
- Парный A11y JSON из того же прогона (`nodes`, `gpui_focus`, `aria`).
- `report.json` с размерами окна, DPI, геометрией шапки/меню/строк.
- `shelf-motion.json` / семантический JSON, если сценарий проверяет переходы.
- SHA-256 бинаря и `artifact-provenance.json`.
- Вывод команды и путь target; дерево должно быть чистым либо явно помечено.

## Критерии PASS

- Все обязательные файлы существуют и относятся к одному прогону.
- В A11y есть ожидаемые роли, `label`, `description`, `on_action`, `expanded`,
  `selected` и фокус; live-регион проверяется вручную и не входит в PASS.
- В отчёте нет пересечения панели действий с строками и плеером.
- На 800 × 400 у страницы нет горизонтального скролла и скрытых без замены
  команд; прокрутка строки вкладок и меню допускается и записана в отчёте.
- На 150 % DPI размеры в DIP совпадают с 96 DPI; вертикального обрезания нет,
  горизонтальное многоточие допустимо.
- Состояния различаются визуально и семантически: Empty не `Alert`,
  Unavailable не `Empty`, Stale не `Error`.
- Скриншот и дерево сняты после последнего изменения визуального кода класса.

`FAIL`, `SKIP`, `BLOCKED` и `NOT VERIFIED` требуют записи о незакрытом
критерии в `WORK-STATUS.md` и карточке Linear.

## Открытые вопросы к приёмке

- Нужен ли отдельный профиль-фикстура с двумя профилями Spotify и Яндекс
  Музыки для проверки порядка пространств.
- Можно ли использовать существующий `--home combined-1920` как основу для
  `spaces` или нужен отдельный сценарий с `SpaceSwitcher`.
- Достаточно ли 800 × 400 и 1920 × 1080 или нужен промежуточный 1100 × 700.
- Нужен ли 200 % DPI в дополнение к 150 %.
- Должен ли `Stale` проверяться с реальным временем последнего успеха или
  детерминированной фикстурой.
