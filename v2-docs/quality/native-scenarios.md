---
id: quality.native-scenarios
status: active
type: audit
sources:
  - app2/examples/capture_window.rs
  - app2/examples/capture_window/settings.rs
  - app2/examples/capture_window/player.rs
  - app2/examples/capture_window/studio.rs
  - app2/examples/capture_window/studio/contrast.rs
  - app2/examples/capture_window/studio/native_fullscreen.rs
  - app2/examples/capture_window/studio/smart_selection.rs
  - app2/examples/capture_window/studio/details/album/atmosphere.rs
  - app2/scripts/check-native-e2e.ps1
  - app2/scripts/check-window.ps1
  - app2/scripts/check-playlist-window.ps1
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
| N10 | Полный PowerShell UI Automation | `pwsh -File scripts/check-playlist-window.ps1`; `pwsh -File scripts/check-sonora-controls.ps1` | `target/acceptance/playlist-page/`, `target/acceptance/sonora-controls/uia/` | NOT VERIFIED: сценарии не перезапускались на текущей ревизии |
| N11 | Smoke окна и закрытие процесса | `pwsh -File scripts/check-window.ps1` | `window-uia.json`, код выхода процесса | NOT VERIFIED в этой ветке |
| N12 | Нативный E2E восстановления подключения и исполнителей | `pwsh -File scripts/check-native-e2e.ps1 -Scenario Executors` | Логи `target/acceptance/native-e2e/` | NOT VERIFIED в этой ветке |
| N13 | Видео: локальный файл без звука | `cargo test --locked --features capture --lib ui::video::tests::visual::native_silent_local_video_visual -- --exact --ignored --nocapture` | Кадры и отчёт нативного видеоплеера | NOT VERIFIED: требует рабочий стол Windows, libmpv и ffprobe |
| N14 | Физический D3D11 device loss и TDR | Отдельный стенд с управляемым reset и фиксацией `DeviceRemovedReason` | Журнал драйвера, `DeviceRemovedReason`, кадр после восстановления | NOT VERIFIED: синтетический fallback не является доказательством |
| N15 | 10 000 локальных треков в UI | `cargo test --locked --features capture --lib local_library_ten_thousand_tracks -- --ignored --nocapture` | Отчёт времени и памяти, кадры прокрутки | NOT VERIFIED в этой ветке |
| N16 | Монитор локальных папок и импорт | `.\target\debug\examples\capture-window.exe --library-stage4 target\acceptance\matrix-library wide` | Кадры, A11y, журнал наблюдателя | NOT VERIFIED в этой ветке |
| N17 | Шапка и множественный выбор умного плейлиста на 801×401 и 1279×719 (TIM-143) | `.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-smart-selection --smart-selection` | PNG + A11y `smart-selection-*` и `smart-selection.json`: две строки по Tab/Space, одно меню по Enter, прежняя геометрия столбцов и первой строки после открытия, закрытия и Escape. | PASS на `47b93c18` в обоих размерах; дельта ожидает интеграции. |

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
