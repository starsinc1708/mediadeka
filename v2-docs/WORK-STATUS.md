---
id: quality.work-status
status: active
type: handoff
sources:
  - AGENTS.md
  - v2-docs/LEAD-PROTOCOL.md
---

# Состояние работы

## UI-first интеграция

Рабочая ветка GitHub: `implementation/ui-integration`. База:
`eb35a3493062149148382da72723b87e9d0c281a`. Включены Product Polish 4,
локальный видеокаталог и провайдеры, поиск и палитра, рекомендации,
ListenBrainz и MusicBrainz, спектр и непрерывное воспроизведение.
Изменение в файле авторизации Яндекса остаётся только в облачной ветке
Product Polish 4 из-за проверки публикации.

Отдельными коммитами добавлены общие Fluid Glass контролы, единый
MusicScope, компактная главная, альбомы и артисты, медиатека и плейлисты,
плеер и очередь, настройки и счётчики диагностики. ListenBrainz outbox
неактивен до регистрации миграции 72; сохраняется исходное поведение.

### Сквозная UI-волна

Начата от опубликованного `3ee1e6e2ef1c6c881d911b4c1184332d2956c842`.
Коммиты остаются в `implementation/ui-integration` без слияния в `main`.

| Сценарий | Реализация | Что проверить позднее |
| --- | --- | --- |
| Поиск | Ctrl+K, переходы по идентичности, состояние каждой записи навигации | Одинаковый запрос из двух областей, назад/вперёд, фокус и прокрутка |
| Сейчас играет | Источник и фактический сигнал, синхронизация, явный перевод TTML | Смена трека и источника, тексты без перевода и устаревшие снимки |
| Первый запуск | Гостевой режим, отмена входа, профиль, повтор подключения | Ожидание, отказ, отмена и повтор для каждого способа входа |
| Рекомендации | Причины и реакции, сохранение локального микса, состояние радио | Завершение импорта, смена области, активное и остановленное радио |
| Desktop | Короткое окно, mini-player, fullscreen и возврат фокуса | 800 × 400 при 150%, системный выход и reduced motion |
| Звук и контролы | EQ, выход, профили, popover | Применение профиля, смена устройства, ошибка ввода и клавиатура |
| История | Журнал и статистика сохраняются при сбое обновления той же области | Ошибка/повтор, изменение периода и отключение аккаунта |

Статус: `IMPLEMENTED_UNVERIFIED`. Сборка, тесты, ревью, профилирование,
CI и визуальная приёмка текущих срезов не выполнялись. Карточки Linear
не закрыты.

### Структурная оптимизация

- GPUI: меню плейлистов подготавливает поисковые ключи при изменении
  данных, а умные плейлисты используют один результат для счётчика и строк.
- Fluid Glass: пропускает графическую работу для пустой области. Маска
  тонкого дока не интегрирована: непересечение с границей sidebar и
  идентичность кадра ещё не подтверждены.
- Обложки: новый размер не копирует сжатый оригинал. Готовая палитра
  используется напрямую, без отдельного маленького декодирования.
- Медиатека: построение очереди заимствует строки проекции, а обработка
  пакетов файлов переиспользует подготовленные запросы удаления.
- Фоновые задачи: отмена совместного чтения освобождает промежуточные
  страницы; ненужные HTTP-ответы освобождаются до ожидания повтора.
- Звук: повторная очистка PCM устранена, визуализация проверяет новую
  публикацию до чтения, FFT нужен только действующим потребителям спектра.

Для следующего цикла приоритетны отдельные улучшения с основанием в коде.
До измерений не делаются выводы об FPS, RAM/VRAM, задержках или экономии энергии.
Режимы вывода и графические эффекты не менять без отдельной приёмки.

## Цикл Linear: 10 декабря, 05:00 Самара

База `aa2cf2c8`, публикация только в `implementation/ui-integration`.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-79 | Tab и Shift+Tab выходят из палитры; клик снаружи не перехватывается | Нативный фокус и клавиатура |
| TIM-68 | Горячая клавиша не фокусирует скрытый селектор; Escape возвращает исходный фокус | 800 × 400 при 150%, смена области |
| TIM-158 | Неактивные точки EQ больше не объявляются регулируемыми | Нативное дерево доступности и режимы EQ |
| TIM-92 | Поздний ответ поиска не восстанавливает очищенный кэш | Очистка и отзыв при запросе в полёте |
| TIM-80 | Индекс учитывает жёсткие ссылки, сохраняя идентификатор видео и историю | Windows/Unix, добавление и удаление ссылки |
| TIM-31 | Код не изменён | Для нативной визуальной проверки нет готового облачного артефакта нужного SHA |

Изменения не проходили сборку, автотесты, ревью, визуальную проверку и CI.
Статусы Linear не менялись.

## Product Polish 4

База `eb35a3493062149148382da72723b87e9d0c281a`, ветка
`wave/product-polish-4`. Волна H не входит в объём. Сетевой отчёт в
постановке охватывает 4 мин 58 с и 1187 событий без вытеснения; исходного
JSON в Git нет. Источник серии из 17 HTTP 401 по этим агрегатам неизвестен.

| Направление | Приёмка |
| --- | --- |
| TIM-122, сессии Spotify | Раздельно измерить подключения и чтение, проверить изоляцию и смену авторизации, отмену и shutdown без регрессии воспроизведения. |
| TIM-122, HTTP и Яндекс Музыка | Связать новые ответы с источником и причиной, обезличить объекты в пределах одного экспорта. |
| TIM-92 / TIM-141, кэш и изображения | Отдельно измерить холодный и тёплый проход, сохранить правила retry, TTL и профильную изоляцию. |

[Маршрут повторной диагностики](quality/external-acceptance.md#повторная-диагностика-сетевого-маршрута)
выполняется на разрешённом тестовом профиле. До него экономия трафика и
ускорение живого Spotify не подтверждены. Облачный Linux не имеет
development-пакета GLib, поэтому локальный `cargo check --locked --lib`
базы остановился на `glib-sys`. Кроссплатформенные проверки и Windows
Snapshot относятся к дальнейшей приёмке интегрированной ревизии.

## Product Polish 3

База `84864ac4eeb47006b50a9355991ce697e0011067`, [PR #111](https://github.com/starsinc1708/mediadeka/pull/111).
Ветка `wave/product-polish-3` находится в `C:\git\mediadeka-polish` и использует
собственный `app2\target`. Последний интегрированный Windows x64 снапшот
находится в `C:\git\mediadeka-open\dist\snapshot-84864ac4`.

| Задача | Приёмка волны |
| --- | --- |
| TIM-172 | Один сценарий на синтетическом профиле с loopback, сбоем фонового обновления, завершением приложения и проверкой SQLite после запуска. |
| TIM-68 | Селектор MusicScope в обычном и минимальном окне при 96 и 144 DPI. Проверить состояния фокуса, доступности и взаимодействие с плеером. |
| TIM-67 | Изоляция фильтров и данных профилей, отмена фоновой работы, состояние очереди при навигации и перезапуске. |
| TIM-31 | Нативные материалы, состояния контролов, ввод с клавиатуры и мыши. |
| TIM-122 | Анализ отчёта Spotify и Яндекс Музыки после получения от владельца. |

Нативные кадры, деревья доступности и метаданные сборок лежат в
`app2/target/acceptance/polish-3`. Исходный `--library-stage4 ... wide`
остановился после удаления «Тихого вечера» и поиска «вечер» в оставшемся
списке. Ещё одна ошибка стенда оставляла курсор в меню на «Играть следующим»
перед открытием подменю плейлистов стрелкой вправо. После исправления данных
и выбора активного пункта весь прогон на `97519b0e` прошёл при 1920 × 1080
и 800 × 400. Проверены отбор и выбор строк, сортировка, колесо, ширина колонок,
переход к текущей записи и операции с плейлистами, включая частичный отказ.
Дополнительный прогон выявил гонку в стенде: проверка открывала назначения
плейлиста до установки проекции после массового лайка. Установка новой
проекции отменяет старый выбор и меню. Сценарий ждёт готовую проекцию и
проверяет повторный выбор обеих строк перед открытием назначений.

При 800 × 400 и 144 DPI в заполненном обзоре исходная кнопка «Открыть
медиатеку» оставляла видимой только верхнюю часть карточек. На `97519b0e`
«Моя волна» и две соседние карточки целиком помещаются над плеером.
Сравнимые файлы `home-minimum-150-all.png` находятся в `baseline/exact-home`
и `97519b0e/home`. Для показателя тёплого альбома базовый замер
8,55 мс и результат 8,59 мс не показывают ускорения. На обоих вариантах
измерено ноль запросов.

| Поверхность | Что изменили и проверяем |
| --- | --- |
| Главная | Команды в строке режима, «Подключения» прокручивает к разделу и передаёт фокус, локальный обзор открывает локальные треки. Селектор, Escape, «Для вас», фоновые обновления и возврат страницы полки покрыты `--home combined-1920` и `shelf-motion`. |
| Треки | Escape сворачивает поиск с сохранением запроса, кнопка очистки сбрасывает запрос и сохраняет фильтры площадок. Сортировка и подменю проверяются Stage4. |
| Артист и альбом | Компактная шапка артиста освобождает место для первой строки. Страницы артиста, альбома и переходы проверяются `--fluid-glass --details`. |
| Плейлист | У сохранённого списка ошибка обновления и действие остаются в короткой строке над доступными треками. Проверка с loopback `native_playlist_uses_prefetched_snapshot`. |
| Плеер и панель | Читаемая подпись пустого плеера, название вкладки в заголовке компактной панели, фокус по возвращении. Проверки `--player`, `--fluid-glass --controls` и `--high-contrast`. |
| Настройки | «Обновления» доступны из общей навигации по разделам. Сценарий `--settings` проверяет переходы, сохранение, зависимости эффектов и Tab-обход при 96 и 144 DPI. |

Сравнимый тест подготовки медиатеки описан в
[замерах проекции](quality/performance-baseline.md). Убрана нормализация
текста глобального поиска из пути подготовки строк. p50 All/Recent при
10 000 локальных треков снизился с 324,43 до 258,50 мс, при 50 000
с 1 620,18 до 1 353,72 мс. Это измерение работы фонового исполнителя.

## Product Polish 2

База от 2026-12-09 — `ac9b47e3d240054ef2bd6539976465503ab023e4`,
[PR #110](https://github.com/starsinc1708/mediadeka/pull/110). Windows/Linux/macOS
CI и Main merge verification прошли. Снапшот базы — `dist/snapshot-ac9b47e3`.
Работа идёт в `wave/product-polish-2`, `C:\git\mediadeka-polish`,
изолированный `CARGO_TARGET_DIR=C:\git\mediadeka-polish\app2\target`.
Локальные и удалённые ветки `task/product-polish` и `wave/product-polish-1` удалены после
проверки чистоты и отсутствия уникальных коммитов.

| Linear | Статус | Оставшийся критерий |
| --- | --- | --- |
| TIM-68 | In Progress | Нативная приёмка селектора на 100% и 150%, компактное и обычное окно, фокус, профиль и сохранение плеера. |
| TIM-122 | In Progress | Матрица контрактов и live-статусов, управляемые ответы, связь с Issues и независимая приёмка. Live-блокеры описаны в [USER-ACTIONS](USER-ACTIONS.md). |
| TIM-172 | Todo | Один компактный сценарий с синтетическим профилем и loopback, включая состояние SQLite после сбоев и перезапуска. |

Linear связал все три карточки по идентификаторам в заголовке PR #110.
История состояний показывает `Done` в течение четырёх секунд после merge.
Связь по заголовку применяет правило PR merge даже при описании частичной
работы. Для частичных PR использовать `Relates to` в описании и заголовок
без ID незакрытых карточек, после merge проверить историю состояний.
[Документация интеграции Linear](https://linear.app/docs/github#magic-words).

Исследование гостевых Spotify и Яндекс Музыки находится в
[сценариях внешней приёмки](quality/external-acceptance.md#сравнение-гостевых-каталогов-spotify-и-яндекс-музыки).
Авторизованные сценарии ждут разрешённого профиля. Локальная диагностика
описана в [контракте HTTP](integrations/http-transport.md#локальная-диагностика-сети).
Проверка рабочего дерева до последних двух правок Home дала
1193 passed, 0 failed, 171 ignored, strict Clippy PASS. Loopback подтверждает
один ответ 429, блокировку следующей операции и отмену до отправки.
Тест фонового продолжения дискографии отдельно проверяет, что после сбоя
немедленное повторное открытие использует сохранённые данные без повторного
вызова расширения. Сетевые бюджеты и серверные паузы сохранены.

Гостевой baseline QA воспроизвёл перекрытие фокуса плейлистов и подключений
на 800×400 при 96 DPI и симулированных 144 DPI. На промежуточной debug-сборке
(`capture,embedded-dxbc`, EXE SHA-256
`22a4d7988e4b60233db04fc94d52f1e65411e3981f3b3447525e7bdf89b782b1`)
после Tab обе цели целиком видны над закреплёнными настройками. Та же сборка
прошла Start → Home → Stop → Export через системный диалог → Clear
на изолированном гостевом профиле. У пустого отчёта проверена схема.
Чувствительные строки проверены отдельно в loopback-отчёте с событиями.
Кадры и A11y лежат в `%LOCALAPPDATA%/Temp/opencode/polish2-candidate-regression-rail*`
и `polish2-candidate-seeded-netdiag-20261209121535`.

На RX 6600M медиана от запуска baseline до наблюдаемой UIA-навигации
гостевого профиля составила 323 мс (5 из 8 успешных проб, 3 таймаута UIA).
Новый профиль до UIA приветствия — 370 мс (7 из 8, 1 таймаут). Это не
измерение Present или сравнение производительности. Сырые данные —
`%LOCALAPPDATA%/Temp/opencode/polish2-startup-baseline-20261209120615`.
Остаток — повторная независимая проверка итоговой ревизии, нативная матрица,
волновой CI, post-merge проверка и Windows x64 snapshot.
Волна H и публикация Beta не входят в работу.

## Product Polish 1 — история интеграции

Владелец остановил новые крупные функции; волну H не начинать.
Актуальные `origin/main` и PR #109 подтверждены:
`7f2fa93dd1ea7a7be00180c179ad25d6f19770e7`, merge verification PASS.
Linear проверен через Windows Credential Manager `Mediadeka.Linear` и GraphQL:
workspace `timofey-argus`, team `my-projs`/TIM, 11 проектов с меткой Mediadeka;
исходно 151 карточка, 37 Done / 4 In Review / 2 In Progress / 4 Todo / 104 Backlog.
TIM-68, TIM-122 и TIM-172 назначены ограниченными частями в In Progress;
крупные карточки не закрываются. Остатки TIM-92/30/141 сохраняются.

MAIN LEAD: `task/product-polish`, `C:\git\mediadeka-polish`,
`CARGO_TARGET_DIR=C:\git\mediadeka-polish\app2\target`, Rust 1.100.0.
Все временные доказательства — `%LOCALAPPDATA%\Temp\opencode\polish-*`.
Используется private Win32 desktop без `SwitchDesktop`, изолированные профили,
без пользовательских credentials. Первые три explore-агента не работали
из-за лимита OpenCode Go; повторные исполнители явно используют
`openai/gpt-6.1-sol`. Ruflo MCP в доступном каталоге инструментов отсутствует.

| Направление | Владелец / ветка | Выполнено и остаток |
| --- | --- | --- |
| Reliability | API Sol, `task/polish-api`, отдельный `mediadeka-polish-api/app2/target` | `e6ecbbd5` → `37ff02e0`: повтор discovery после semaphore и немедленный retry Web API `QUOTA_EXCEEDED`. `0ca97a89`/`257b8048` → `e93a94d9`/`9490b4f5`: общий Flight полного списка лайков Яндекса по профилю/отпечатку гранта. Baseline/патч: discovery 2→1, quota 3→1 попытки; Яндекс 2→1 HTTP на пересекающуюся пару разных треков. Provider-тесты автора 220/0/57, 4 новых loopback-сценария; оба source-review APPROVED. Live-сценарии открыты. |
| UX / GUI settings | Settings Sol, `task/polish-settings` | `e6e3d99d` принят как `0b60c50d`: General, Genius в Connections, typography в Appearance, Library & storage, последовательные полноширинные секции, ключи данных сохранены. На интеграции найден и исправлен отсутствующий `id` перед `role` у нового heading; окончательное ревью/нативные кадры открыты. |
| Навигация / фильтры | MAIN LEAD | `01e03fca`/`1a5d5ba5`: глобальные tabs и существующие selectors в рейке, видео-навигация вместо музыкальной, возврат музыкального `PageState`, устранение двойного чтения видеотеки. Три регрессии фильтров/Space: baseline 23 pass / 3 fail, patched 26 pass; routes 20 pass. Ревью нашло поздний video-detail и конфликт Tab: regression сначала FAIL, затем исправлен; GUI source-review APPROVED `1a5d5ba5`. Убраны дубли sign-in CTA главной, не подключения. |
| Performance | Performance Sol | Только source-supported кандидаты: preload recovery до первого окна, повтор projection при возврате, offscreen scroll-fade pass. Не оптимизированы без замеров. Частоты кадров, RAM/VRAM и live-трафик NOT VERIFIED. |
| Exploratory QA / review | Независимый QA Sol | Нашёл три подтверждённые регрессии фильтров. Source-review настроек APPROVED исходного SHA, не нативная приёмка. После финального diff требуется повтор. |

Интеграционные локальные проверки на чистом `eefeac40`: Rust 1.100.0,
`capture,embedded-dxbc`, lib **1184 pass / 0 fail / 171 ignored**,
fmt и strict all-target Clippy PASS. Architecture/GUI/docs/comments PASS
(95 документов; финальный docs-diff проверяется повторно перед PR).
Первый полный прогон выявил старое ожидание TorrServer в музыкальном toolbar:
тест адаптирован к согласованной видимости только в Video, без снятия проверок.

Промежуточный повтор на `f29e6923`: Clippy PASS, lib **1183/1/171**. Новый loopback-тест
Яндекса упал на чтении заголовков с WinSock `WouldBlock` (10035):
accepted socket у nonblocking listener не возвращён в blocking mode.
Это дефект фикстуры, не основание ослаблять retry/таймауты или объявлять
последний прогон зелёным. Исправление `d5046163` → `e5f84c09` возвращает
accepted socket в blocking mode; delayed-header reproducer подтвердил
ошибку до исправления, после — 5 целевых тестов и 20 контролируемых
прогонов без падений. На итоговом коде `bc8c3e6d`: **1185 pass / 0 fail /
171 ignored**, strict all-target Clippy и architecture/GUI/docs/comments PASS.
Первый anchored settings capture подтвердил
видимость форм на wide, но оборвался в compact Appearance; диагностический
повтор со stderr выявил float-погрешность на 150% (55,999878 против 56 DIP).
`bc8c3e6d` ставит измеренный anchor на `space::XS` внутрь viewport;
строгие проверки containment не ослаблены.

Нативные доказательства:

- Baseline production: `polish-baseline-native-settled`, обычный гостевой
  вход, Home/History/Tracks/Albums/Artists/Playlists/Settings/Video.
  Ранние чёрные кадры остаются INCONCLUSIVE; helper исправлен: точный HWND
  Mediadeka и ожидание готовности, а не первый `MainWindowHandle`.
- `polish-before-video`: baseline 1440×900 и 800×400.
- `polish-final-video`: `eefeac40`, capture EXE
  `b1b74a0e34a642a5165fed0591b48877564b4e5da0a6a7c3bf64f67a94fa07c8`;
  независимая ограниченная приёмка трёх размеров, Tab/Enter и возврата
  открытого сериала. Первоначальный 150% прогон не принят из-за px/DIP в harness.
- `polish-final-video-dpi`: `30aa16b4`, только исправление единиц harness,
  EXE `d5cc6c9afb2d34f6c7da9920629de57bd7f4cffe5904d0a5a06fb50407d91fa1`;
  четыре размера, включая 800×400 DIP / 144 DPI, PASS. Независимый QA
  подтвердил ограниченную 150% пробу; постер 138 px = 92 DIP, ratio 2:3.
- `polish-final-settings`: `eefeac40`, 1920×1080 и 800×400 при 96/144 DPI;
  Tab/Enter, Escape/focus restore, сохранение typography, очистка обложек
  без потери очереди/профиля. Независимо приняты ограниченные кадры entry,
  Appearance, typography, jumps, validation. Last.fm/ListenBrainz form
  PNG были offscreen: tree-presence не является доказательством; исправление
  capture `01422028` → `5558ed28` переносит позиционирование на измеренные
  anchors и проверяет геометрию полей. Финальный
  `polish-final-settings-visible` на чистом `bc8c3e6d` прошёл три размера:
  PNG/tree содержат видимые формы и `capture_geometry`. Capture EXE SHA-256
  `d963643d895b0780902064510b42d77675823b4879602e422ca846d6ee80ca7b`;
  независимый QA APPROVED всех шести form-пар (два сервиса × три размера),
  включая PasswordInput, маскирование, фокус и strict containment.
- Production `polish-production-eefeac40`: реальный EXE, все перечисленные
  гостевые страницы, global return и resize 800×400; не только фикстуры.
  Отдельный `polish-release-smoke-eefeac40`: UIA Window, Windows close, exit 0.

Предварительный **локальный snapshot ветки**, не Beta и не merge `main`:
`C:\git\mediadeka-polish\dist\snapshot-eefeac40`.
EXE `Mediadeka-0.2.1-preview-windows-x64\mediadeka.exe`, SHA-256
`82ad03cafa556802f97dbe772287204f0e2f12f6acb62041f813178376d992b6`;
ZIP SHA-256 `6cc5653468e715ad75db76456da105fc44302de0eef07f6df8f5b48f030929ce`.
Rust 1.100.0, release, только `embedded-dxbc`, `working_tree_dirty=false`.
Манифесты, полные логи и environment inventory лежат рядом с `polish-*`.
Фактический стенд имеет RX 6600M, а не целевую RTX 3060; GPU/display
performance на RTX не подтверждена.

Локальная приёмка ограниченного пакета и source-review завершены; это не
завершение всех трёх Polish-итераций. Следующее конечное действие —
один интеграционный PR `wave/product-polish-1` с Windows/Linux/macOS CI;
не считать его влитым или волну законченной до проверки GitHub. После merge
пересобрать snapshot на merge SHA и повторить smoke.

Остаток полировки: нормализованная безопасная HTTP-телеметрия отсутствует
(текущие счётчики агрегатные; librespot/Soloist/WebView не покрыты общим ureq),
live-замеры и полная причинность ошибок владельца NOT VERIFIED. Требуется
явно разрешённый изолированный профиль Spotify/Яндекса; не копировать
пользовательский vault. Далее — cache-first/SWR и повторные открытия,
организация полок Home/меню, полная согласованность фильтров и измеренное
профилирование. Из source-QA остался существующий конфликт Tab индексов
connection/primary в Settings при нескольких аккаунтах, не проверенный гостем.
TIM-68/92/122/172 целиком не закрывать, TIM-31/67 не считать принятыми по этим
ограниченным кадрам. Новые крупные функции и волну H не начинать.

Волна G завершена: [PR #108](https://github.com/starsinc1708/mediadeka/pull/108)
влит в `main` как `f6a04a3208cce8cb4554d2f6db9d2095401370b5`.
Windows/Linux/macOS CI и
[Main merge verification](https://github.com/starsinc1708/mediadeka/actions/runs/47981620016)
прошли. Активны миграции 1–68. Снапшот волны G — `dist/snapshot-f6a04a32`.

Это база интеграции Acceptance & Consolidation. Итоговый merge SHA и
состояние `main` определяются по GitHub и фиксируются в Linear по итогам
PR. Перед возобновлением сверь удалённый `main`, `git status --porcelain`,
worktrees и карточки Linear. Волну H не начинать.

## Acceptance & Consolidation

Проверены все 18 исходных карточек `In Review`. Дельта приёмки —
`dddf492760e8dc2edbd30f7e9a79861e7eb5d854`,
`task/acceptance-review-backlog`, worktree `C:\git\mediadeka-acceptance`,
изолированный `app2/target`. В этом же PR ведутся код и handoff.

| Состояние по результатам аудита | Карточки |
| --- | --- |
| Собственные критерии приняты, `Done` после merge и проверки | TIM-27, TIM-142, TIM-143 |
| Остаются `In Review` | TIM-31 — визуальные проверки; TIM-67 — сквозной нативный MusicScope; TIM-93 — аппаратный тракт; TIM-158 — собственные критерии и TIM-108 |
| `Todo` | TIM-79, TIM-80 |
| `Backlog` | TIM-61, TIM-68, TIM-71, TIM-73, TIM-78, TIM-92, TIM-95, TIM-96, TIM-110 |

До интеграции: 151 карточка, 34 Done, 7 In Review, 2 In Progress,
4 Todo, 104 Backlog. После подтверждённого закрытия трёх карточек ожидаются
37 Done и 4 In Review; остальные числа проверяются по Linear.

Исправлены сохранение и общий Retry языка/интеграций, изоляция фильтров
MusicScope и очистка устаревших видов при disconnect/reconnect, подписи
профилей History, стабильная геометрия массового меню smart-плейлиста и
загрузка локальных назначений, возврат viewport после Win32 fullscreen,
блокировка редактирования EQ на неподдерживаемом тракте и при bypass,
а также завышенная формулировка подтверждения bit-perfect. TIM-142 получил
воспроизводимый офлайн-базис и критерии оценки.

Объединённое ревью TIM-27 выявило ещё один пограничный случай: повторная
отправка сохранённого ID теперь замещает неудачную запись, чтобы общий Retry
не вернул устаревшее значение. Случай добавлен к `--settings-save`.

Нативные доказательства сохранены вне worktree:
`%LOCALAPPDATA%\Temp\opencode\mediadeka-acceptance-f6a04a32`.
TIM-27 — `8222de7e-settings-save`; TIM-142 — `tim_142_offline_ranking_baseline`;
TIM-143 — `dddf4927-native-fullscreen-801x401`,
`dddf4927-fullscreen-private-desktop` и `dddf4927-smart-selection-*`.
Для TIM-143 использовались скрытые тестовые окна и `ao=null`; широкий
fullscreen принят на отдельном Win32 desktop. Полный lib-прогон 1167/0/171
на `8222de7e` является историческим; итоговые результаты относятся к SHA
интеграционного PR.

Внешние действия см. в [USER-ACTIONS](USER-ACTIONS.md): TIM-73 — публичный
контакт MusicBrainz и ограниченная проба API; TIM-93 — изолированный WASAPI
Exclusive и цифровой захват. ADR-019 остаётся `proposed`, TIM-102
заблокирован. После merge — локальный Windows x64 Release Snapshot и smoke;
Beta не публикуется. Следующие задачи автоматически не назначаются.

## Политика CI и handoff

После волны f отдельный postmerge docs-PR не создаётся: `WORK-STATUS`, handoff
и мелкие обновления документов входят в следующую функциональную волну.
Merge SHA, ссылки на PR, CI и снапшоты фиксируются в Linear сразу после merge.
Полный CI запускается одним PR волны в `main`; task-ветки в ветку волны проходят
локальные целевые проверки и независимое ревью. `skip-ci`, обход branch
protection и ослабление обязательных проверок не используются.

## Распределение направлений

MAIN LEAD — единственный владелец интеграционной ветки, общего реестра
`MIGRATIONS`, Cargo workspace-зависимостей, `INDEX.md`, `GRAPH.md`, `SPEC.md`,
`WORK-STATUS.md` и итогового CI. Владельцы направлений присылают проверенные
коммиты; LEAD принимает их после ревью, проверки зависимостей и совместимости.

| Направление | Карточки | Границы |
| --- | --- | --- |
| MAIN LEAD | MusicScope, главная, ListenBrainz, MusicBrainz, рекомендации, аудиоанализ, Fluid Glass, нативная приёмка, Beta, архитектура, миграции, интеграция, CI | этот worktree и `wave/integration-*` |
| Search & Cache | TIM-57, TIM-92 и зависимости | поиск, FTS, кэш, инвалидация |
| Video Ecosystem | TIM-59 и зависимости | видео, TorrServer, видео-поверхности |
| Audio Engine | TIM-58, TIM-93, TIM-94 и зависимости | DSP, вывод, аудиотракт |
| Backup & Device Sync | TIM-107, TIM-61, TIM-140 и зависимости | backup/restore, экспорт, sync |

## Принятые результаты

| Источник | Ревизия | Что принято | Граница |
| --- | --- | --- | --- |
| Предыдущая волна | `425141a2` | MusicScope 64/65, ListenBrainz, canonical identity, taste profile, стабилизация, research/UX, Beta-аудит | нативная/визуальная приёмка оставалась открытой |
| Волна 2026-12-07b | `d45f7e1c`, PR #100 | `SpaceSwitcher`, `HomeSpace`/`HomeMode`, `space.*`, capture-сценарии | полная матрица A01–A20 и `--musicscope-ux` не закрыты |
| Postmerge handoff | `6d1bd518`, PR #101 | состояние main, CI, snapshot `dist/snapshot-d45f7e1c` | документы и handoff |
| Backup & Sync | `66e7023e` (merge), ветка `048d1b6b` | `storage/backup.rs`, CLI export/preview/import, partial export, remapped pins/history, preview=import, `format_version = 2`, `profile-backup.md`, ADR-019 | GUI-страница и TIM-102/103/123/163 открыты |
| Audio Engine | `0a18a70d` + `9c21d391` | `playback/output.rs`, режимы вывода, `EqPreset`, AutoEQ, `loudnorm`, ADR-017, `audio-pipeline.md` | аппаратный exclusive/bit-perfect — NOT VERIFIED |
| Video Ecosystem | `3843b316` | `app2/src/video`, модель, идентичность, прогресс, маршруты, ADR-018, `video-library.md` | экраны, провайдеры, плеерные функции и миграция 67 — следующие задачи |
| Search & Cache | `0c5841ef` | `SearchQuery`/normalization, FTS5-заготовка, fuzzy fallback, `storage/cache`, `local-search.md` | живой поиск, release/100k, Ctrl+K и benchmark TIM-141 открыты |

Все четыре task-ветки слиты; TIM-107 дополнительно принят в
`wave/integration-2026-12-07d` (`048d1b6b`). ADR перенумерованы:
**017 — audio output modes**, **018 — video library**, **019 — device sync**.

TIM-107 после первого merge выровнял preview с import и поднял
`format_version` до 2; pre-release копии версии 1 отклоняются явно. Это
заменяет временный legacy digest fallback из `dabe0be9`/`2adf87ad`.

CI wave c выявил дефект аудиотракта: `audio-reload` вызывался при каждом
`Command::Load` и на внутренней аудиодорожке возвращал `MPV_ERROR_COMMAND`.
Исправление `9c21d391` удалило команду и сделало повторный режим вывода
no-op; libmpv переоткрывает выход по `UPDATE_AUDIO` у `audio-exclusive`,
а `af`, `volume` и ReplayGain применяются своими свойствами. ADR-017 и
`audio-pipeline.md` приведены в соответствие.

## Волна 2026-12-07e (влита в main)

- База `f04bb043`; ветка `wave/integration-2026-12-07e`, worktree
  `C:\git\mediadeka-integration-c`. Первый коммит `f63671c0`: активация миграций
  66 (FTS5) и 67 (видеокаталог) и перераспределение резервов 68–79.
- Объём волны — видимые пользовательские функции, а не новые контракты.
- Параллельные направления волны:
  | Направление | Ветка | Worktree | Карточки | Результат для пользователя |
  | --- | --- | --- | --- | --- |
  | Video | `task/TIM-80-95-video-library` | `C:\git\mediadeka-video` | TIM-80, TIM-95 | подключение папки, каталог, экраны фильмов и сериалов |
  | Search | `task/TIM-78-79-search-ui` | `C:\git\mediadeka-search` | TIM-78, TIM-79 | Ctrl+K и локальный поиск на FTS5 |
- Обе ветки влиты в волну (`610cf53a`, `2f105894`); объединённое дерево:
  fmt pass, clippy `--all-targets -D warnings` pass, lib-тесты **1091 passed,
  0 failed, 165 ignored**, xtask `--docs --comments` pass.
- Визуальная приёмка влита (`4c3bcd35`, ветка
  `task/TIM-80-95-visual-acceptance`): сценарии `capture-window`
  `--video-library <кадры> seeded|empty` и `--search-palette <кадры>`, кадры
  1440×900 и 800×400 с JSON-доказательствами. Постеры 148×222 при ratio 0,667;
  палитра — 8 строк в 4 группах, строка 36 DIP, подсветка ровно одной строки,
  Esc закрывает и возвращает фокус.
- Кадры вскрыли и исправили 5 дефектов UI: дубликат узла доступности на
  «Обзоре», дубль «Смотреть» вместо имени файла, невидимый курсор меню
  (`ControlVariant::MenuItem` без фона active), обрезка подписей и выход за
  нижнюю границу окна у палитры на 800×400.
- Открытые ограничения: `aria-activedescendant` палитры не выставляется
  (фокус остаётся в поле — нужен отдельный контракт доступности); на 800×400
  постер 225 DIP не помещается в область прокрутки ~160 DIP; вкладка
  «Продолжить» наполняется только из плеера (TIM-96).
- Следующие в очереди после приёмки этих двух: GUI резервного копирования
  (TIM-107 остаток) и графический EQ (TIM-158).
- Snapshot базы волны: `dist/snapshot-f04bb043`
  (`Mediadeka-0.2.1-preview-windows-x64.zip`, smoke: окно 571 мс, exit 0).
- Проверки на объединённом дереве волны (`CARGO_TARGET_DIR=D:\target\wave-c`,
  Rust 1.100.0, feature `capture`, Windows x64): `cargo fmt --all -- --check`
  pass; `cargo clippy --all-targets -D warnings` pass; `cargo test --lib` —
  **1091 passed, 0 failed, 165 ignored**; `xtask quality --docs --comments`
  pass. Те же проверки прошли в CI PR #104 на Windows, Linux и macOS.
- Приёмка кадров: `capture-window --video-library … seeded|empty` и
  `--search-palette …` на 1440×900 и 800×400; постеры 148×222 (ratio 0,667),
  палитра 8 строк в 4 группах, строка 36 DIP, Esc возвращает фокус. Кадры —
  `app2/target/acceptance/wave-e-check/` и `wave-e-visual/`.
- Snapshot волны: `dist/snapshot-69e6c3b2`
  (`Mediadeka-0.2.1-preview-windows-x64.zip`, SHA-256
  `813ffe8e…e641`, smoke: окно 825 мс, exit 0).
- Индекс поиска адресуется rowid через `local_track_search_doc`:
  `large_local_playlist_survives_restart...` (10 000 строк, 9 998 дублей одного
  пути) укладывается в доли секунды вместо прежних >60 с.

## Волна 2026-12-07f (влита в main)

- База `2d734562`; ветка `wave/integration-2026-12-07f`, worktree
  `C:\git\mediadeka-wave-f`. Влиты обе ветки: `task/TIM-107-backup-ui`
  (страница настроек «Резервная копия») и `task/TIM-158-eq-editor`
  (графический параметрический EQ).
- Объединённое дерево: fmt pass, clippy `--all-targets -D warnings` pass,
  lib-тесты **1098 passed, 0 failed, 165 ignored**, `xtask --docs --comments`
  pass.
- Back-up GUI: `app2/src/ui/settings/backup.rs` — экспорт через
  `prompt_for_new_path`, предпросмотр архива с разделами/дубликатами/
  конфликтами/пропущенными разделами и предупреждениями, Merge/Replace с
  подтверждением, сообщение о перезапуске, ошибки и индикатор, всё вне UI-потока.
- EQ: `app2/src/playback/eq_response.rs` + `ui/settings/sound/equalizer*` —
  вычисляемая АЧХ (RBJ peaking biquad), узлы 1–12 полос на лог-оси 20 Гц–20 кГц
  и ±12 дБ, drag и клавиатура, preamp с предупреждением о клиппинге, пресеты и
  импорт AutoEQ/REW, read-only при bit-perfect.
- Визуальная приёмка влита (`518bf9c1`): сценарии `--backup-settings` и
  `--eq-editor`, кадры 1440×900 и 800×400 с JSON-доказательствами (границы
  панели копии 1072×408 / 680×435, плот EQ 1070×188 / 678×188, три узла с
  проверкой позиций по gain, 9 точек кривой, peak/clipping, режим bit-perfect).
- Кадры вскрыли и исправили 4 дефекта: поле имени пресета схлопывалось
  (`max_w` без ширины), колонка предусиления разъезжалась, пояснения обрезались
  на 800×400 без `w_full`, дубль accessibility-id `settings-backup`.
- По итогам кадров добавлена подпись осей EQ (логарифмическая 20 Гц–20 кГц,
  ±12 дБ) и предупреждение о клиппинге скрыто в bit-perfect — раньше оно
  противоречило пояснению «эквалайзер обойдён».
- Не проверено: занятость копии кадром не снята (переходное состояние),
  узлы полос на краях 20 Гц/20 кГц наполовину обрезаны `overflow_hidden`,
  мышиный drag в живом окне и системные диалоги файла — только код и тесты.

- Итог волны f: `main` = `9c7af040`. Проверки PR #106: fmt, clippy
  `--all-targets -D warnings`, lib **1098 passed / 0 failed / 165 ignored**,
  xtask `--docs --comments`; CI Windows 13m23s, Linux 13m21s, macOS 20m04s
  (первый прогон macOS был `cancelled` без падавших шагов — перезапуск прошёл).
- Снапшот волны f: `dist/snapshot-9c7af040`
  (`Mediadeka-0.2.1-preview-windows-x64.zip`, ZIP SHA-256 `4911cf93…99c7`,
  EXE `b40acb40…`, smoke: окно 789 мс, exit 0).
- Кадры приёмки волны f сохранены в `app2/target/acceptance/wave-f-visual/`
  (копия профиля и EQ, 1440×900 и 800×400), сценарии в harness:
  `--backup-settings`, `--eq-editor`.
- Слитые ветки и worktree волн e/f удалены; сохранены `wip/backup-2026-12-04`,
  stash-записи и пользовательские данные.

## Волна 2026-12-08g (влита в main, исторический handoff)

- База `18716f8e`; ветка `wave/integration-2026-12-08g`, worktree
  `C:\git\mediadeka-integration-c`. Task-worktrees волны: `g-search`, `g-video`,
  `g-audio`, `g-backup`, `g-music`.
- Направления:
  | Направление | Ветка | Worktree | Карточки |
  | --- | --- | --- | --- |
  | MAIN LEAD / Music | `task/TIM-60-68-69-music` | `C:\git\mediadeka-g-music` | TIM-60, TIM-68, TIM-69, TIM-67 |
  | Search & Cache | `task/TIM-181-search-fix` | `C:\git\mediadeka-g-search` | TIM-181, TIM-78/79, TIM-141 |
  | Video Ecosystem | `task/TIM-80-95-110-video` | `C:\git\mediadeka-g-video` | TIM-80, TIM-95, TIM-110; TIM-96 следующим |
  | Audio Engine | `task/TIM-158-audio` | `C:\git\mediadeka-g-audio` | TIM-158, TIM-159, TIM-109 |
  | Backup & Sync | `task/TIM-107-61-backup` | `C:\git\mediadeka-g-backup` | TIM-107, TIM-61, TIM-140, TIM-102 после ADR-019 |
- TIM-181: дефект метаданных дублирующегося пути исправлен миграцией 68.
  Модель — одна запись на путь, метаданные представителя по
  `(added, playlist_id, ordinal)`, совпадающего с `occurrence = 1` в результатах;
  триггеры пересчитывают документ и обе FTS-таблицы на insert/update/delete,
  включая смену `path`. Тесты `duplicate_path_*` и
  `metadata_migration_repairs_duplicate_paths_from_version_67` — 5 passed.
  Ветка `task/TIM-181-search-fix`, коммиты `e9c9ec50`, `76b7d2b7`.
  Карточка восстановлена в Linear (UTF-8, проект Smart Search & Collections).
- Независимая приёмка (Acceptance Lead, база `18716f8e`): TIM-50 и TIM-94
  закрыты по собственному DoD с доказательствами в комментариях; TIM-107 (Done)
  подтверждён, закрытие не преждевременное. Остальные `In Review` требуют
  доработки или нативных прогонов, вердикты зафиксированы в Linear.
- Повреждённые комментарии Linear (`????`) в TIM-78/79/80/95/158/107 — след
  старой записи; GraphQL с явным UTF-8 проходит round-trip (проверено). Тела
  нужно переотправить, исходный текст утрачен на стороне записи.
- TIM-181 после независимого ревью: добавлен композитный индекс
  `local_playlist_track_canonical(path, added, playlist_id, ordinal)`, иначе
  выбор представителя на дублях шёл через temp B-tree (10k — 17 с). После
  индекса 10k-тест — 0.9–1.1 с, lookup использует covering index без temp
  B-tree; query plan test требует именно `local_playlist_track_canonical` и
  отсутствие `TEMP B-TREE`. Добавлены тесты на смену представителя через
  `added`, удаление неканонического дубля, fixture версии 65 → 66 → 68 и
  прикладной `UPDATE … FROM temp.import_track` при пересканировании папки.
  Миграция 68 ни разу не применялась к сохранённому профилю: default-профиль
  `%LOCALAPPDATA%\Mediadeka\app2` имеет `user_version = 67`, тесты используют
  temp-каталоги, поэтому индекс добавлен в ещё не выпущенную 68 без нарушения
  append-only. Полный lib-набор — 1104 passed, 0 failed, 165 ignored.
- TIM-79: вместо неработающего в закреплённой версии GPUI
  `aria-activedescendant` (фокус остаётся в поле, список — сосед) добавлен
  live-регион `Role::Status` `workspace-search-palette-status`, объявляющий
  выбранную строку и позицию; capture-сценарий проверяет совпадение с выбранной
  строкой. Команды/действия палитры остаются открытыми.
- ADR-019: независимые Security Reviewer и Architect дали
  **CHANGES_REQUESTED**. Утверждён MVP-1: 2 desktop, один `space_id`,
  `FolderTarget` с иммутабельными объектами первым транспортом, pairing bundle
  + код + SAS, epoch 1 без ротации, синхронизация только `smart_playlist`,
  provider `pinned_object`, `interface_language`; history/локальные
  плейлисты/лайки/видео/очередь/Android вне MVP. Миграции 74–80. TIM-102
  заблокирован до повторного APPROVED; решение записано в TIM-61.
- Backup & Sync (TIM-107, TIM-61): ветка `task/TIM-107-61-backup` (tip
  `47351c43`, ревью APPROVED; предыдущий tip `186eeaa2`) — GUI-приёмка `check-backup.ps1` на temp-профилях 1440×900 и
  800×400: экспорт, занятость, preview/Merge, Replace с подтверждением и
  отменой, повреждённый архив, отсутствие credentials, rollback. Найден и
  исправлен stale preview после ошибки чтения. `storage::backup` — 26 passed,
  `sync_local_transport` — 5 passed, fmt/clippy/docs gates pass. ADR-019 пакет
  и дельта MAIN LEAD готовы, ADR остаётся proposed; TIM-102 ждёт повторного
  APPROVED.
- Удалены подтверждённо интегрированные ветки `docs/wave-e-postmerge`,
  `docs/wave-f-postmerge`, `wave/integration-2026-12-07e`,
  `wave/integration-2026-12-07f`.

### Состояние направлений волны G

| Направление | Ветка | Tip | Состояние |
| --- | --- | --- | --- |
| Search TIM-181/79 | `task/TIM-181-search-fix`, `task/TIM-79-search-a11y` | `e0a07864`, `cf6d1e9d` | влито в волну (`0b672a7f`, `55ddb67d`); TIM-181 APPROVED, TIM-79 live-статус подтверждён |
| Backup TIM-107/61 | `task/TIM-107-61-backup` | `47351c43` | APPROVED, влито (`2983ffab`): приёмка GUI, stale preview, диапазон 74–80, security-раздел, device_id |
| Audio TIM-158 | `task/TIM-158-audio` | `81a8170d` | APPROVED, влито (`4432a1f3`): отступ 14 DIP/запас 2 DIP, пустой preamp=0, тест через `read_profile`, OS-level drag 0→7.2 дБ |
| Music TIM-60/68/69 | `task/TIM-60-68-69-music` | `6dc01670` | APPROVED, влито (`8bff6cf6`): матрица capabilities, глобальный переключатель, History/typeahead/likes, All |
| Video TIM-80/95/110 | `task/TIM-80-95-110-video` | `8b4edbb3` | APPROVED, влито (`395ecc36`): single-copy прогресс, постер после скана, fallback, security, compact caption |
| Player TIM-96 | `task/TIM-96-video-player` | `f7f1bbe9` | APPROVED, влито (`ab66fd9b`): дорожки/субтитры/главы, next episode, hwdec, Ambilight, guest-only resume, Continue Watching |
| TIM-141 | — | — | debug-замеры: 10k 23.6/19.9 мс, 100k 244/197 мс; release/50k/RAM впереди |

- Все направления используют отдельные worktree/target; тяжёлые сборки
  ограничены (`CARGO_BUILD_JOBS=2–4`). Полный локальный прогон и один PR волны —
  после завершения приёмки; кроссплатформенный CI только на PR в `main`.
- TIM-96 меняет `app2/src/ui/video.rs` и `storage.rs` (mod/re-export), видео-срез
  TIM-80/95/110 — `ui/video/library.rs` и `storage/video_library.rs`; при
  слиянии разрешать конфликты в пользу обоих наборов, не откатывая player.

### Итог волны G

- База `18716f8e`; все пять направлений влиты, итоговый merge `ab66fd9b`.
  88 файлов, +9748/−644. Добавлена одна миграция — 68 (TIM-181). `Cargo.toml`,
  `Cargo.lock`, `.github/workflows/`, `AGENTS.md`, `LEAD-PROTOCOL.md`,
  `INDEX.md`, `GRAPH.md`, `SPEC.md` не менялись.
- Полный локальный прогон (`D:\target\g-wave`, Rust 1.100.1, feature `capture`):
  `cargo fmt --all -- --check` pass; `cargo clippy --all-targets --features
  capture -- -D warnings` pass; `cargo test --features capture --lib` —
  **1161 passed, 0 failed, 169 ignored**; `xtask quality --docs --comments` —
  95 документов, граф согласован, новых комментариев нет; `--architecture
  --legacy --gui --security` — pass (0 уязвимостей, разрешённые предупреждения).
- Один PR волны в `main` запускает Windows/Linux/macOS CI. После merge —
  snapshot в `dist/snapshot-<merge>`, smoke и Linear-фиксация; отдельный
  postmerge docs-PR не создаётся.

## Реестр миграций

- `MIGRATIONS` в `app2/src/storage.rs` содержит **68** записей; версия профиля —
  68.
- Реализованы 63–65: `space_view`, `space_selection`, индекс журнала; **66** —
  FTS5 `local_track_search` (+trigram, триггеры); **67** — таблицы видеокаталога;
  **68** — пересборка `local_track_search_doc`/FTS и триггеры модели метаданных
  дублирующегося пути (TIM-181).
- Резервы сдвинуты: 69–71 — canonical identity, 72 — personalization
  (`listening_outbox`), 73 — audio analysis (`media.madok-wave`), 74–80 —
  `media.device-sync` (ADR-019, proposed).
- Перераспределение 2026-12-07: ни один номер 66–72 не был применён ни к одному
  сохранённому профилю (максимум — 65), технических зависимостей между
  контрактами нет, поэтому Search и Video заняли 66/67 по готовности.
  Применённые 1–65 не изменялись; пустых заглушек нет.
- Порядок append-only сохраняется: новые записи добавляет только MAIN LEAD
  после согласования номера.

## Статусы направлений до Acceptance & Consolidation

| Направление | Linear | Состояние | Открытый остаток |
| --- | --- | --- | --- |
| MusicScope UI | TIM-62, TIM-68 | влито в main, PR #100 | полная матрица A01–A20, `--musicscope-ux`, Pending/static A11y |
| MusicScope core | TIM-67 | In Review; код 64/65 влит | нативная оконная приёмка |
| Backup & Sync | TIM-107, TIM-61, TIM-140 | In Review; PR #103 (`wave/integration-2026-12-07d`) | GUI-страница, target/LAN |
| Audio Engine | TIM-58, TIM-93, TIM-94 | In Review; PR #102 влит в main | аппаратный exclusive/bit-perfect, UX профилей, визуализация |
| Video | TIM-59 → TIM-80/81/110 | In Review; модель и ADR-018 слиты в PR #102 | миграция 67, экраны, провайдеры, плеерные функции |
| Search & Cache | TIM-57, TIM-92 | In Review; код слит в PR #102 | живой поиск, release/FTS5 100k, Ctrl+K, хранение/офлайн, TIM-141 |
| Beta | TIM-52, TIM-66, TIM-126 | TIM-52 Done; TIM-66 Backlog | TIM-176/TIM-180, release notes, кандидат, TIM-126 |
| Остальные | TIM-71/73/133/143/27/31/50/142 | In Review/In Progress | см. карточки; без новых Done |

## Незавершённое и сохранённое

- `TIM-107` WIP, найденный незакоммиченным в worktree, сохранён в
  `stash@{0}` как резервная копия. Ветка затем получила `fd14dcf7`
  (partial export и dedupe remapped pins/history), `f31c2cbb` и позднее
  `ff2d2c7c`/`11c021f2` (preview=import, `format_version = 2`); интегрирован
  merge `66e7023e`, который добавляет `file.omitted.clone()` — без этой
  однострочной правки ветка не собирается. Stash не применяется.
- Аппаратные проверки Audio Engine, нативные видео-сценарии, живой поиск
  площадок и release/FTS5 100k остаются `NOT VERIFIED`.
- Backend-контракты canonical identity, taste profile, durable outbox и
  аудиоанализ не выдаются за готовые пользовательские функции.

## Права и лицензии

Политика закреплена в `AGENTS.md`, `LEAD-PROTOCOL.md` и Skills. Агенты не
интерпретируют лицензии/Terms и не выдают юридические GO/NO-GO; нерешённые
вопросы получают `OWNER_REVIEW_REQUIRED` и выносятся владельцу через Linear и
`USER-ACTIONS.md`. Spotify остаётся основной поддерживаемой интеграцией.
`quality/license-audit.md` — технический аудит, а не юридическое заключение.

## Решения по Beta

Beta — настольный релиз Windows x64, Linux x64, macOS arm64. Spotify
поддерживается; Apple Music/TIDAL/Deezer — после Beta; DLNA/Cast могут быть
экспериментальными; новые платные сервисы не подключаются; первый Beta может
использовать ручную установку обновлений. TIM-176 и TIM-180 блокируют TIM-66.
Beta не публикуется автоматически.

## Выполненные проверки

Ревизия — `wave/integration-2026-12-07d` (main `655071d9` + merge `66e7023e`).
`CARGO_TARGET_DIR=D:\target\wave-c`, Rust 1.100.0, feature `capture`,
Windows x64.

| Проверка | Команда | Результат |
| --- | --- | --- |
| Форматирование | `cargo fmt --all --check` | pass |
| Clippy | `cargo clippy --all-targets --locked --features capture -- -D warnings` | pass |
| Библиотечные тесты | `cargo test --locked --features capture --lib` | **1086 passed, 165 ignored** |
| Backup | `cargo test --locked --features capture --lib storage::backup` | 24 passed |
| Search | `cargo test --locked --features capture --lib model::search`, `storage::local_search`, `storage::cache`, `music::search` | 7/2/2/4 passed, 1 ignored |
| Video | `cargo test --locked --features capture --lib video::` | 31 passed, 6 ignored |
| Audio | `cargo test --locked --features capture --lib playback::` | 117 passed, 31 ignored |
| Xtask | `cargo test --locked -p xtask` | 4 passed |
| Docs/comments | `cargo xtask quality --docs --comments` | 93 документа, комментариев нет |
| Architecture/legacy/gui/security | `cargo xtask quality --architecture --legacy --gui --security` | pass; 0 уязвимостей, 10 разрешённых предупреждений |
| Diff hygiene | `git diff --check` | pass |
| Миграции | `MIGRATIONS` | 65 записей на базе `f04bb043`; 66–67 добавляются в волне `e` |

Полный кроссплатформенный CI — на PR #102 (`wave/integration-2026-12-07c`)
и на PR #103 (`wave/integration-2026-12-07d`) в `main`. Локальные прогоны
выше относятся к итоговому дереву до push.

## Linear до завершения волны G

- `TIM-107`, `TIM-58`, `TIM-93`, `TIM-94`, `TIM-59`, `TIM-57`, `TIM-92`,
  `TIM-61`, `TIM-140` остаются `In Review`; `Done` — только после приёмки
  остатка, не по факту merge.
- `TIM-80` остаётся `Backlog` до решения о слоте 67.
- Ссылки на PR, merge SHA, проверки и сохранённый WIP добавить после merge.

## Зависимости по историческому handoff (не назначены)

1. Video: TIM-80 после решения по слоту 67, затем TIM-81/110, TIM-95/160/96/121.
2. Audio: TIM-108/109/158/159/120; аппаратная приёмка exclusive/bit-perfect.
3. Search: TIM-78/79/156/141; release/FTS5 и живой поиск площадок.
4. Backup: GUI-страница TIM-107, TIM-102/103/123/163 после ADR-019.
5. Beta: TIM-176/TIM-180 → TIM-66 → TIM-126; TIM-143/27/31/50/67/71/73/142.

## Backup & Sync (TIM-107, TIM-61)

- Ветка `task/TIM-107-profile-backup` (worktree `C:\git\mediadeka-tim107`),
  код `11c021f2`, tip `048d1b6b`. Backup-формат поднят до `format_version = 2`;
  pre-release `format_version = 1` явно отклоняется, preview совпадает с import
  по duplicates/conflicts, `omitted` использует kebab-case имена разделов.
  Интеграционный merge `66e7023e` добавляет `file.omitted.clone()`: tip ветки
  без этой правки не собирается.
- Ревью: **APPROVED** для `11c021f2`; merge-разрешение `66e7023e` проверяется
  отдельно.
- TIM-61/140: `decisions/ADR-019-device-sync.md` (proposed); нужны
  подтверждение MAIN LEAD, диапазон миграций 74–80 и решения по target/LAN.
- Остаток: GUI-страница настроек поверх готового API; TIM-102/103/123/163 не
  начаты до подтверждения ADR.

## Историческая очистка после волны d

После merge `wave/integration-2026-12-07d` в `main` удалить task-ветки и
worktrees четырёх направлений, `docs/wave-2026-12-07b-postmerge` и
`wip/search-docs-2026-12-07` (его коммит уже в истории main). Сохранить
worktree `C:\git\mediadeka-integration-c` для следующей волны,
`wip/backup-2026-12-04`, stash-записи, `refs/backup/stash-0…8`, `flac/` и
пользовательские данные. Beta не публиковать.
