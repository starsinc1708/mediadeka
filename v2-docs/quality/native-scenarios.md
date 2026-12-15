---
id: quality.native-scenarios
status: active
type: audit
sources:
  - app2/examples/capture_window.rs
  - app2/examples/capture_window/settings.rs
  - app2/examples/capture_window/player.rs
  - app2/examples/capture_window/liked.rs
  - app2/examples/capture_window/liked/mass.rs
  - app2/examples/capture_window/liked/selection.rs
  - app2/examples/capture_window/studio.rs
  - app2/examples/capture_window/studio/contrast.rs
  - app2/examples/capture_window/studio/native_fullscreen.rs
  - app2/examples/capture_window/studio/smart_selection.rs
  - app2/examples/capture_window/studio/details/album/atmosphere.rs
  - app2/src/ui/playlist/loading/tests/paging.rs
  - app2/src/ui/music/collections/acceptance.rs
  - app2/src/ui/player/acceptance.rs
  - app2/scripts/check-native-e2e.ps1
  - app2/scripts/check-window.ps1
  - app2/scripts/check-player.ps1
  - app2/scripts/check-playlist-window.ps1
  - app2/scripts/check-soloist-window.ps1
  - app2/scripts/check-sonora-controls.ps1
  - app2/scripts/measure-build.ps1
  - v2-docs/WORK-STATUS.md
  - v2-docs/quality/visual-matrix.md
  - v2-docs/quality/performance-baseline.md
  - v2-docs/quality/testing-strategy.md
depends_on:
  - quality.visual-matrix
  - quality.testing-strategy
  - quality.performance-baseline
  - quality.quality-gates
related:
  - quality.artifact-provenance
used_by: []
---

# Остаточные нативные сценарии

## Назначение

Инвентаризация нативных сценариев, которые не закрываются обычными
библиотечными тестами. Таблица фиксирует точную команду, ожидаемое
доказательство и статус на базе `main` `eb3cfe4f` и ветке
`task/TIM-27-31-32-stabilization`. Прогоны в этой ветке не выполнялись:
все строки без отдельной отметки имеют статус NOT VERIFIED, даже если
исторический PASS существует в матрице или `PROGRESS.md`.

## Правила запуска

- Выполнять из `app2/` с отдельным `CARGO_TARGET_DIR` этого worktree.
- Перед запуском положить `libmpv-2.dll` рядом с тестируемым EXE.
- Использовать одноразовый `MEDIADEKA_PROFILE_DIR`; реальные профили и
  credential-хранилище не подключать.
- Для звука выбирать изолированный выход, а не устройство пользователя.
- Сохранять кадры, деревья доступности, JSON-отчёты, SHA-256 бинаря и
  `git status --porcelain` в каталоге доказательств вне Git.

## Инвентаризация

Нативный тест `native_jellyfin_playlist_shows_received_rows` использует
Jellyfin на loopback и звук через `ao=null`. Стенд привязывает решение о
второй странице к этапу сценария. Повтор HTTP-запроса на том же этапе получает
то же решение. После переподключения тест допускает повторное чтение с
диска после проверки новой привязки и заранее разрешает сетевой ответ
на случай промаха. Это проверяет переход от частичной
выдачи к полной и сохранение полного снимка при 503. При повторном
открытии и после отзыва подключения тест дожидается завершения чтения и
проверяет все запросы состава и заголовка плейлиста.
Дочерний процесс запускается с `MEDIADEKA_NATIVE_E2E=1`, чтобы сетевое чтение
шло в фоновых исполнителях приложения. Отложенный ответ следующей страницы
оставляет поток GPUI свободным для проверки кадра и запуска воспроизведения.

| ID | Сценарий | Команда | Доказательство / требование | Статус / источник |
| --- | --- | --- | --- | --- |
| N01 | Сохранение настроек: успех, отказ хранилища, повтор | `& "$env:CARGO_TARGET_DIR\debug\examples\capture-window.exe" --settings-save <каталог-доказательств>` | Триггеры SQLite для `interface_language` и `listening_preferences`; общий повтор, независимые ошибки валидации и хранения, проверка последнего записанного ID. PNG и A11y `settings-save-failed`, `settings-save-both-failed`, `settings-save-saving` (ID уже записан, язык ещё ждёт), `settings-save-partial`, `settings-save-saved` и `reopened/settings-save-reopened` (в новом процессе). | NOT VERIFIED: требуется нативный прогон дополненного сценария TIM-27 |
| N02 | Настройки: минимум 800×400 и 150 % DPI | `.\target\debug\examples\capture-window.exe --settings target\acceptance\matrix-settings` на 800×400 и 800×400@150 % | `fix67-appearance/{800x400,800x400-150pct}/settings-appearance-*.png` + JSON; 800×400 при 96 и 144 DPI | NOT VERIFIED на `eb3cfe4f`; исторический PASS `fix67-appearance` (E18), не переснято после изменения цвета активной подписи |
| N03 | Настройки: клавиатурное меню оформления и возврат фокуса | `.\target\debug\examples\capture-window.exe --settings target\acceptance\matrix-settings` | `fix67-appearance/1920x1080/editorial-menu-open.png` + A11y | NOT VERIFIED на `eb3cfe4f`; исторический PASS `fix67-appearance` (E19), на текущей ревизии не переснято |
| N04 | Язык: смена на играющем треке и повторный запуск | `.\target\debug\examples\capture-window.exe --localization target\acceptance\localization`; `--localization-desktop`; `--localization-150` | Кадры и A11y до и после перезапуска на том же профиле | NOT VERIFIED: сценарий существует, прогон не выполнялся |
| N05 | Контраст атмосферы альбома | `.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-details --details`; `--details --high-contrast` | `palette-geometry.json`: покадровый `secondary_contrast`, `minimum_secondary_contrast_at_title >= 4.5`, `text_pixels_in_sampled_rows = 0` | NOT VERIFIED: проба `HERO_PROBE` из `stash@{2}` не перенесена, текущая функция не исключает текст и кромку |
| N06 | Альбом: ошибка загрузки объекта | `.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-details --details`; отдельный сценарий отказа БД отсутствует | PNG + A11y ошибки | OPEN (C08/S4): старый кадр `gate-details2` до 5774bd83 |
| N07 | Мини-плеер: три режима, загрузка, пустой трек, фокус | `.\target\debug\examples\capture-window.exe --player target\acceptance\matrix-player` | `mini-{wide,compact,minimal}.png`, `mini-modes.json`, A11y | OPEN (C12/S1,S2,S3,S6,S7): кадры до 929680c3 |
| N08 | Win32 Fullscreen на 801×401 и 1279×719 (TIM-143) | `.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-fullscreen --native-fullscreen` | Парные PNG + A11y, `native-fullscreen.json`: прокрутка GPUI до строки, физический размер клиента HWND и DPI, геометрия окна и списка, позиция libmpv (`ao=null`). Отдельный цикл начинает и заканчивает с фокусом виртуализированной строки. | На `f6a04a32` компактная фикстура остановилась до входа. На `8222de7e` доказан сброс 48→0 DIP при выходе. Повторный прогон дельты с отложенным восстановлением прошёл оба размера. |
| N09 | Перенос окна между мониторами с разным DPI | Ручной сценарий: перетащить окно 800×400 между мониторами 100 % и 150 %, затем открыть настройки и плеер | Кадры до/после, отчёт DPI и геометрии | NOT VERIFIED: автоматического сценария нет |
| N10 | Полный PowerShell UI Automation | [Матрица четырёх сценариев TIM-144](#tim-144-проверка-стенда-powershell-uia) | Отдельный каталог на запуск: UIA, доступные кадры, команды, коды выхода и хеши двух EXE | NOT VERIFIED: после аудита стенда нативного прогона нет |
| N11 | Smoke окна и закрытие процесса | `pwsh -File scripts/check-window.ps1` | `window-uia.json`, код выхода процесса | NOT VERIFIED в этой ветке |
| N12 | Нативный E2E восстановления подключения и исполнителей | `pwsh -File scripts/check-native-e2e.ps1 -Scenario Executors` | Логи `target/acceptance/native-e2e/` | NOT VERIFIED в этой ветке |
| N13 | Видео: локальный файл без звука | `cargo test --locked --features capture --lib ui::video::tests::visual::native_silent_local_video_visual -- --exact --ignored --nocapture` | Кадры и отчёт нативного видеоплеера | NOT VERIFIED: требует рабочий стол Windows, libmpv и ffprobe |
| N14 | Физический D3D11 device loss и TDR | Отдельный стенд с управляемым reset и фиксацией `DeviceRemovedReason` | Журнал драйвера, `DeviceRemovedReason`, кадр после восстановления | NOT VERIFIED: синтетический fallback не является доказательством |
| N15 | 10 000 локальных треков в UI | `cargo test --locked --features capture --lib local_library_ten_thousand_tracks -- --ignored --nocapture` | Отчёт времени и памяти, кадры прокрутки | NOT VERIFIED в этой ветке |
| N16 | Монитор локальных папок и импорт | `.\target\debug\examples\capture-window.exe --library-stage4 target\acceptance\matrix-library wide` | Кадры, A11y, журнал наблюдателя | NOT VERIFIED в этой ветке |
| N17 | Шапка и множественный выбор умного плейлиста на 801×401 и 1279×719 (TIM-143) | `.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-smart-selection --smart-selection` | PNG + A11y `smart-selection-*` и `smart-selection.json`: две строки по Tab/Space, одно меню по Enter, прежняя геометрия столбцов и первой строки после открытия, закрытия и Escape. | PASS на `47b93c18` в обоих размерах; дельта ожидает интеграции. |
| N18 | Выделение отфильтрованных треков и повтор записи в Jellyfin (TIM-28) | `& "$env:CARGO_TARGET_DIR\debug\examples\capture-window.exe" --library-stage4 <каталог-доказательств> selection-retry` | PNG, A11y и JSON в `filtered-selection/` и `mass-remote/` для обычного и компактного окон. Критерии приведены ниже. | Доказательства фиксируются для SHA фактически запущенного EXE. |
| N19 | Клавиатурный предпросмотр массового добавления в плейлист (TIM-28) | `capture-window --library-stage4 <каталог-доказательств> selection-preview` | PNG, A11y и `mass-preview/preview.json` в обычном и компактном окнах при 96 и 144 DPI. Enter открывает предпросмотр двух записей с фокусом на отмене. Tab/Shift+Tab проверяют обе кнопки. Отмена возвращает фокус площадочному назначению и сохраняет выбор и состояние плеера. Стенд Jellyfin подтверждает отсутствие запросов записи. | Доказательства фиксируются для SHA фактически запущенного EXE. |

## TIM-28. Выделение и частичная запись

`--library-stage4` без аргумента профиля использует временную базу, тишину
через `ao=null` на Windows и отдельный Jellyfin на loopback для каждого из
окон 1500×850 и 800×400. После сверки журнала стендовое подключение закрывается,
чтобы следующее окно создало собственную привязку провайдера во временном
профиле. Ввод доставляется в окно через GPUI.
Аргумент `selection-retry` выполняет эти проверки без остальной матрицы
медиатеки и сам запускает локальную запись перед проверкой паузы. Запись
длится 90 секунд, чтобы пауза и переход к текущему треку успели провериться
даже при медленном сохранении кадров. Если проверка выделения выдаёт ошибку,
стенд снимает выделение, сбрасывает поиск и продолжает проверку Jellyfin.
Код выхода сохраняет итоговый сбой выделения.

- `filtered-selection/` показывает Ctrl+Click, диапазон Shift+Click и
  Ctrl+A после фильтрации по названию. Проекция содержит строки за пределами
  окна. На двух фиксированных размерах геометрия кадра сверяется с ожидаемыми
  рангами 0–9 и 0–1 соответственно. В компактном окне короткая прокрутка
  частично открывает содержимое третьей строки, после чего Ctrl+A выбирает
  ранги 0–2. Пустой край строки до прокрутки в выделение не попадает.
  Проверяются `selected` у доступных строк, счётчик в кадре и дереве доступности,
  снятие выделения по Escape. Во время ввода сохраняются
  счётчик вызовов команд плеера, поколение воспроизведения, ревизия очереди,
  текущая запись и позиция на паузе.
- `mass-remote/` проверяет выбор назначения и подтверждение через элементы
  интерфейса. Перед активацией элемента стенд начинает обход Tab с основного
  окна, поэтому этот шаг покрывает операцию записи, а передачу фокуса между
  состояниями панели следует проверять отдельно. После отмены предпросмотра
  стенд не получает записи. При сбое второго запроса отчёт и доступное
  уведомление показывают 1 из 2.
  Порядок запросов и итоговый плейлист совпадают с порядком строк при
  обратном порядке кликов. Повтор отправляет только недостающую запись и
  получает 2 из 2. После следующего подтверждения проверка дожидается снятия
  нового выделения и сверяет прежний журнал запросов и состав плейлиста.

## TIM-144: проверка стенда PowerShell UIA

Аудит исходников на `534ac2ec314e96cd76be088608f081507b5a501b`. На этой
ревизии ни один из нижеперечисленных сценариев не запускался в Windows.
Исторический результат `check-sonora-controls.ps1` в
[журнале работ](../PROGRESS.md) и нативные GPUI capture-тесты Windows Preview
не подтверждают текущую матрицу PowerShell UIA.

| Сценарий из `app2/` | Фикстура и доказательство | Статус |
| --- | --- | --- |
| `pwsh -File scripts/check-player.ps1 -Executable <app.exe> -CaptureExecutable <capture.exe> -Evidence <new-dir>` | Одноразовый локальный профиль и штатная тишина; при `-Media` используется свой разрешённый WAV с именем `Awake*`, соответствующим ожиданию UIA. Проверить транспорт, очередь, историю, закреплённое и клавиатурный ввод. Сохранить `player-uia.json`. | NOT VERIFIED: нужен разрешённый Windows-сеанс с Win32 UIA, libmpv и изолированным звуковым выходом |
| `pwsh -File scripts/check-playlist-window.ps1 -Executable <app.exe> -Capture <capture.exe> -Evidence <new-dir>` | Локальный плейлист с 1000 строк, виртуализация, прокрутка, очередь, меню, переименование. Сохранить `uia-report.json` и деревья. `-SpotifyDatabase` не передавать для локальной части. | NOT VERIFIED: тот же Windows-стенд. Для необязательного Spotify-этапа — отдельный разрешённый снимок и доступ к контрольному плейлисту |
| `pwsh -File scripts/check-sonora-controls.ps1 -Executable <app.exe> -Capture <capture.exe> -Evidence <new-dir>` | Синтетический плейлист и тестовая галерея GPUI: меню сортировки, роли, возврат фокуса, недоступное действие без UIA Invoke. Сохранить `uia-report.json`, `uia-sort-open.json` и `uia-gallery.json`. | NOT VERIFIED: нужен Windows-сеанс; аккаунт не требуется |
| `pwsh -File scripts/check-soloist-window.ps1 -Executable <app.exe> -Capture <capture.exe> -SpotifyDatabase <approved-snapshot.sqlite3> -Evidence <new-dir>` | Явный SQLite-снимок изолированного тестового аккаунта Spotify с наполненным `SET::0.1`, разрешённый доступ к Soloist и отдельный Windows-профиль. Сохранить UIA, `uia-report.json` и `frames/`. Сценарий проверяет установку, локальную попытку связывания, отмену и повторный запуск; Spotify-устройство не выбирает. | WAITING_FOR_ACCESS: одобренный стенд, тестовый аккаунт/плейлист и доступ к Soloist не подтверждены; скрипт не запускался |

Soloist-скрипт больше не использует БД обычного профиля автоматически. Он
отклоняет отсутствие параметра, отсутствующий файл, стандартный файл профиля
и прямую ссылку до загрузки UIA и до копирования. Использовать только
подготовленный согласованный снимок отдельного аккаунта, не живую базу,
не копировать токены и не подменять согласие проверкой имени файла.
Перед запуском сверить ожидаемые SHA-256 обоих EXE по сборке того же дерева
через [проверку происхождения](artifact-provenance.md), записать source SHA,
features, команду, код выхода и ссылки на артефакты каждого сценария отдельно.

Проверка предзапуска выполнена на PowerShell 7.6.10 под Linux: 7/7 случаев
на синтетических файлах (не задано, пробелы, отсутствует, каталог,
стандартный путь, симлинк, явный обычный файл). В исходной версии вызов без
параметра доходил до загрузки UIA даже при наличии стандартного файла;
после правки только явный обычный файл достиг подставленного вызова UIA.
Приложение и Windows UIA не запускались. Отсутствие свежих UIA и PNG
оставляет TIM-144 открытой; одного вывода `success` недостаточно.

## Границы

- `--fluid-glass <каталог> --high-contrast` проверяет 1920 × 1080 и
  800 × 400 при 96 DPI. В `high-contrast.json` прямоугольники фона
  измеряют сплошную заливку на участках без строк и контролов.
  Пробы текста приходятся на нужные подписи, а пробы рамок на
  прямые участки контура. Пороги остаются 7:1 для текста, 3:1 для
  контура и 4,5:1 для видимого фокуса результата поиска.
- Исторический PASS не заменяет прогон на текущем SHA.
- `--settings` фиксирует только штатные состояния; для N01 нужен отдельный
  управляемый отказ SQLite или триггер, как в `ui::appearance::tests`.
- N08 проверяет скрытое окно с `WS_EX_NOACTIVATE`. Получение foreground —
  ошибка прогона; отчёт блокировки фиксирует состояние после восстановления и
  скрытия своего окна. Это не заменяет ручную проверку переноса между
  мониторами (N09).
- На Win32 выход из fullscreen меняет размер асинхронно. Снимок прокрутки
  медиатеки применяется после возврата оконного viewport, если выбор маршрута
  и фильтры не изменились; просроченный снимок не используется.
- N14 нельзя закрыть программной подменой renderer или успешным
  `--d3d11-fallback`.
- Пути `target/acceptance/` не входят в Git; строки таблицы описывают
  локальные доказательства приёмочной машины.

## Связи

- [Матрица нативных экранов](visual-matrix.md)
- [Стратегия тестирования](testing-strategy.md)
- [Базовые показатели производительности](performance-baseline.md)
- [Происхождение артефактов](artifact-provenance.md)
