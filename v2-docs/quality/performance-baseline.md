---
id: quality.performance-baseline
status: implemented
type: architecture
sources:
  - app2/scripts/measure-build.ps1
  - .github/workflows/windows.yml
  - docs/QUALITY.md
  - app2/xtask/src/main.rs
  - app2/examples/capture_window/startup_timing.rs
  - app2/examples/capture_window/studio/visibility_power.rs
  - app2/examples/capture_window/studio/visibility_power/soak.rs
  - app2/examples/capture_window/studio/quality.rs
  - app2/examples/capture_window/studio/entity_navigation.rs
  - app2/examples/capture_window/studio/player_layout.rs
  - app2/src/ui/workspace/startup.rs
  - app2/src/ui/diagnostics/frames.rs
  - app2/src/music/library/index.rs
  - app2/src/storage/query_plan_tests.rs
  - app2/src/ui/assets/tests/native.rs
  - app2/src/ui/assets/tests/native/dxgi.rs
depends_on:
  - quality.testing-strategy
  - runtime.executors
  - cache.architecture
  - persistence.database
  - media.local-library
  - gui.interaction
used_by:
  - quality.quality-gates
related:
  - quality.engineering-directive
---

# Базовые показатели производительности

## Responsibility

Задаёт воспроизводимые сценарии измерения времени сборки и проверок для
Issue #31 и показ кадров, память и ресурсы D3D11 для Issue #30. Документ
фиксирует команды, поля evidence, границы доказательств и текущий статус
проверок. Числа публикуются только после фактического прогона на указанном
окружении.

Открытая панель диагностики повторно использует временные массивы длительностей
CPU Draw и интервалов между кадрами. Размер выборки ограничен 1024 кадрами
и одной секундой; массивы освобождаются при закрытии панели. Сбор кадров
в обычном UI этим изменением не включается.

## Measurement Environment

Каждый прогон обязан зафиксировать следующие поля. Скрипт
[measure-build.ps1](../../app2/scripts/measure-build.ps1) записывает их в
`build-measurement.json`.

| Поле | Источник | Обязательность |
| --- | --- | --- |
| ОС, версия и build | `Win32_OperatingSystem` | build и runtime |
| Архитектура, CPU, logical processors | `Win32_Processor`, `Environment.ProcessorCount` | build и runtime |
| Физическая память | `Win32_OperatingSystem.TotalVisibleMemorySize` | build и runtime |
| Rust toolchain и cargo | `rustc --version --verbose`, `cargo --version` | build |
| Активный rustup toolchain | `rustup show active-toolchain` | build |
| `CARGO_BUILD_JOBS`, профиль, feature set | параметры запуска | build |
| `CARGO_TARGET_DIR`, `CARGO_INCREMENTAL`, `RUSTC_WRAPPER`, sccache | process environment и `sccache --version` | build |
| Git commit, branch, `git status --porcelain` | Git | build и runtime |
| Каталог запуска и рабочий каталог cargo | `caller_directory` и `app_root` в manifest | build |
| Target | явный `-TargetDir` внутри этого worktree; ambient `CARGO_TARGET_DIR` игнорируется | build |
| Видеоадаптер и версия драйвера | `Win32_VideoController` и `window.gpu_specs()` | runtime |
| Разрешение клиентской области, DPI, размер окна | сценарий и `quality-profile.json` | runtime |
| Частота обновления дисплея | `Win32_VideoController.CurrentRefreshRate` и PresentMon | runtime |
| Схема питания Windows | `powercfg /getactivescheme` | runtime |

### Конфигурации 60 и 120 Гц

Частота обновления задаётся явно в параметрах дисплея Windows и проверяется
до прогона. Это две отдельные конфигурации, а не предположение о мониторе.

| Конфигурация | Бюджет кадра | Проверка |
| --- | ---: | --- |
| 60 Hz | 16.67 ms | `CurrentRefreshRate = 60` и `SyncInterval = 1` в PresentMon |
| 120 Hz | 8.33 ms | `CurrentRefreshRate = 120` и `SyncInterval = 1` в PresentMon |

На 2026-12-05 конфигурации 60 и 120 Гц не измерялись, фактическое
предъявление кадров на дисплее — NOT VERIFIED.

## Evidence Layers

Разные счётчики доказывают разные свойства и не заменяют друг друга.

| Слой | Источник | Доказывает | Не доказывает |
| --- | --- | --- | --- |
| CPU Draw | `FrameEvent::Draw.draw_duration()` в `visibility-power.json`, поле `draw_cpu_percentiles_ms` | время построения сцены на CPU для события GPUI | время GPU, предъявление дисплеем |
| GPU execution | PIX GPU capture или WPA GPU timeline | длительность стадий GPU и GPU timestamps | время ожидания композитора и дисплея |
| Offscreen wall time | `--performance [--extended]`, `forced_offscreen_frame_wall_ms` | принудительный offscreen draw, растеризацию и readback в память процесса | GPU timestamps, Present и дисплей |
| Present cadence | интервалы `FrameEvent::Present.present_end` в `present_interval_percentiles_ms` | темп вызова Present из GPUI | фактическое предъявление дисплеем |
| Display presentation | PresentMon `msUntilDisplayed`, `msBetweenDisplayed`, `Dropped` | фактическое предъявление и пропуски кадров | длительность шейдеров |
| Hidden/minimized | `FrameEvent::Draw` и `FrameEvent::Present` счётчики фазы | отсутствие новых Draw/Present при скрытом или свёрнутом окне | отсутствие работы GPU по другим причинам |

Одинаковые соседние PNG не являются доказательством отсутствия перерисовки:
кадр может быть повторно нарисован и предъявлен с тем же содержимым. Для
скрытого и свёрнутого окна доказательством служат нулевые счётчики
`draws` и `presents` в `visibility-power.json`, а не сравнение изображений.

`quality-performance-extended.json` содержит wall-clock время серии
принудительных offscreen кадров с readback. Это не GPU timestamp и не
Present cadence. Для GPU timestamps нужен отдельный PIX или WPA прогон.

## Build and Check Budget (#31)

### Скрипт

`app2/scripts/measure-build.ps1` измеряет только время сборки, компиляции
тестов и Quality Gates. Он не запускает приложение, не измеряет GPU и не
удаляет target-каталоги. Перед реальным прогоном скрипт отказывается
работать, если найден активный процесс `cargo`, `rustc`, `cargo-clippy`,
`clippy-driver` или `rustdoc`.

Из `app2/`:

```powershell
pwsh -File scripts/measure-build.ps1 -Plan
pwsh -File scripts/measure-build.ps1 -WhatIf
pwsh -File scripts/measure-build.ps1 -OutputDir target/acceptance/build-measurement/run-01
pwsh -File scripts/measure-build.ps1 -Cold -ColdTargetDir C:\mediadeka-cold\target-01 -OutputDir target/acceptance/build-measurement/cold-01
pwsh -File scripts/measure-build.ps1 -IncludeFastGate -IncludeIntegration -IncludeFullGate -IncludeE2E -OutputDir target/acceptance/build-measurement/full-01
```

`-Plan` и `-WhatIf` печатают команды и не создают файлов. Команды cargo
выполняются в `app2/` независимо от каталога запуска. Относительный
`-OutputDir`, относительный `-TargetDir` и относительный `-ColdTargetDir`
разрешаются от каталога, из которого запущен скрипт. По умолчанию target —
`app2/target`.
Ambient `CARGO_TARGET_DIR` не используется: явный `-TargetDir` обязан
находиться внутри этого worktree, иначе скрипт завершается ошибкой.
Холодная сборка включается только флагом `-Cold` вместе с явным
`-ColdTargetDir`; каталог должен отсутствовать или быть пустым. Скрипт
никогда не удаляет target-каталог.

### Сценарии и команды

Скрипт выполняет cargo из `app2/` с `CARGO_INCREMENTAL=0` и явным `-j`.

| Сценарий | Команда скрипта | Роль |
| --- | --- | --- |
| Холодная сборка | `cargo build --locked --features embedded-dxbc -j N` с пустым `CARGO_TARGET_DIR` | `cold-build` |
| Прогрев инкрементального target | та же команда | `warmup-build` |
| No-op инкрементальная сборка | та же команда сразу после прогрева | `noop-incremental-build` |
| Сборка после touch файла | та же команда после изменения только `LastWriteTimeUtc` у `src/lib.rs`; SHA-256 до и после совпадает | `touched-file-incremental-build` |
| Компиляция тестового EXE | `cargo test --no-run --locked --features capture,embedded-dxbc --lib -j N` | `test-binary-compile` |
| Исполнение библиотечных тестов | `cargo test --locked --features capture,embedded-dxbc --lib -j N` | `library-tests` |
| Гейт документации и комментариев | `cargo xtask quality --docs --comments` | `docs-comments-gate` |
| Быстрый гейт | `cargo xtask quality --fast` | `fast-quality-gate` |
| Интеграционный гейт | `cargo xtask quality --integration` | `integration-quality-gate` |
| Полный гейт | `cargo xtask quality` | `full-quality-gate` |
| Компактный E2E | `cargo xtask quality --e2e` | `compact-native-e2e` |

`cargo xtask quality --full` и `cargo xtask quality` без флагов выполняют
статические гейты, `fmt`, Clippy, библиотечные тесты и тесты xtask. Флаг
`MEDIADEKA_SKIP_SLOW=1` оставляет только статические проверки и не должен
сравниваться с полным прогоном как эквивалент.

### Бюджеты

Ориентиры взяты из Issue #31. Это целевые значения для прогретого окружения,
а не результаты измерений.

| Проверка | Ориентир |
| --- | ---: |
| Быстрый гейт | до 30 s |
| Интеграционный набор | 60–90 s |
| Компактный E2E | 2–3 min |
| Полный прогон без внешних сервисов | до 5 min по возможности |
| Холодная и инкрементальная сборка | публикуются как есть; жёсткий бюджет не задан |

Для холодной и инкрементальной сборки обязательны одинаковые toolchain,
платформа, профиль, feature set и число потоков. Сравнение публикует
`before`, `after`, `delta_seconds = after - before` и
`delta_percent = 100 * (after - before) / before`. Для no-op и touch-сборки
используется медиана не менее трёх прогонов с минимумом и максимумом. Для
холодной сборки каждый прогон получает новый пустой каталог, поскольку
скрипт не очищает target.

### TIM-29 · Windows, 15 декабря 2026

Последовательные прогоны на Ryzen 7 9700X, Windows 26200, Rust/Cargo
1.100.0 MSVC x64. У каждой ревизии собственные чистые рабочая копия,
target на E:, профиль и TEMP. Dev/test debug=0, incremental=0, jobs=6.
Значение RUSTC_WRAPPER не записано. Команда `cargo build --locked --offline -j 6` запускалась
с пустым target, затем трижды без изменений и после касания исходника.
Для тестов использована `cargo test --locked --offline -j 6 --features capture --lib`
с `--no-run` и без него. Для `cargo xtask quality` отдельно замерены
`--fast`, `--integration` и запуск без аргументов. Нативный набор
`check-native-e2e.ps1 -Scenario Navigation,Prefetch,Lifecycle` исключает
физическое воспроизведение. На первой ревизии этих команд ещё нет.

Время в секундах. В скобках отклонение от первого доступного столбца
строки, в квадратных скобках диапазон трёх измерений вокруг медианы.
FAIL показывает время до завершения с ошибкой. Для таких строк соблюдение
бюджета не подтверждено.

|seconds|767446eb|e8d3a2fd|f2b10146|
|---|---|---|---|
|cold|121.81|113.63 (-8.19 s, -6.7%)|114.90 (-6.91 s, -5.7%)|
|noop|0.97 [0.79–1.19]|0.86 [0.80–1.08] (-0.11 s, -11.1%)|0.80 [0.77–0.85] (-0.17 s, -17.2%)|
|touch|20.86 [20.37–21.93]|22.70 [21.47–23.77] (1.84 s, 8.8%)|44.34 [43.31–46.00] (23.48 s, 112.6%)|
|test-compile|48.09|57.77 (9.68 s, 20.1%)|86.29 (38.20 s, 79.4%)|
|suite|FAIL 26.96|FAIL 30.82 (3.85 s, 14.3%)|FAIL 84.03 (57.06 s, 211.6%)|
|gate-fast-first|—|113.86|88.63 (-25.23 s, -22.2%)|
|gate-fast-warm|—|8.38|14.82 (6.44 s, 76.8%)|
|gate-integration|—|FAIL 69.77|FAIL 150.28 (80.50 s, 115.4%)|
|gate-full-first|—|FAIL 155.58|FAIL 134.48 (-21.11 s, -13.6%)|
|gate-full-warm|—|FAIL 42.28|FAIL 101.07 (58.80 s, 139.1%)|
|native-no-playback|—|FAIL 89.12|FAIL 126.37 (37.25 s, 41.8%)|

Прогретая быстрая проверка укладывается в 30 с. Первые запуски измерены
отдельно без такого бюджета. На f2b10146 интеграционный запуск превысил 90 с.
В наборе библиотеки 1492 успешных проверки, 68 ошибок и 211 пропусков.
Повторяется ошибка ресурсов Windows 8, в том числе при сохранении
тестовых учётных данных. В нативном наборе отдельно сработал запрет SQLite
на потоке GPUI в history-tab. Первый полный запуск e8d3a2fd включает
принудительное завершение зависшего дочернего теста обновления Spotify.
Увеличение времени touch при выключенной инкрементальной компиляции
не позволяет оценить выигрыш от смены кэша компилятора.

Журналы, команды, SHA, хеши EXE и точные дельты по каждой ревизии
сохранены в `config.txt`, `metrics.jsonl`, `sha.json`, `test-sha.json`,
`comparison.json` в подкаталогах base, stable, beta каталога
`E:/mediadeka-build/TIM-29-rc2/aaa6b0bf1c134089b49e0a05ffc6814d`.

### Manifest

`build-measurement.json` содержит:

- `git` — commit, branch, subject, dirty и `status_porcelain`;
- `environment` — OS, CPU, память, видеоадаптеры, rustc, cargo, rustup и sccache;
- `configuration` — профиль, jobs, feature set, target, ambient
  `CARGO_TARGET_DIR`, touch file и команды;
- `scenarios[]` — имя, роль, команда, рабочий каталог, target, environment,
  start, duration, exit code, outcome, лог, метрики и SHA-256 артефактов;
- `summary` — длительности по сценариям и признак отказа;
- `policy` — запрет удаления target, игнорирование ambient target и границы
  измерений.

## Runtime Scenarios (#30)

Все команды выполняются из `app2/` на Windows с аппаратным D3D11. Для
сравнения используется один адаптер, драйвер, DPI и размер клиентской области.

### Запуск и первый кадр

```powershell
cargo build --locked --features capture --example capture-window
.\target\debug\examples\capture-window.exe --startup-timing target\acceptance\startup-cold
.\target\debug\examples\capture-window.exe --startup-timing target\acceptance\startup-warm
```

Новый каталог создаёт новый `startup-profile`; повторный запуск использует
его. Evidence: `startup-<pid>.json` с `first_gpui_present_ms`,
`local_data_ready_ms` и `first_local_screen_present_ms`. Поля описывают кадры
GPUI до композитора Windows и не являются фактическим временем дисплея.

### Idle, hidden, minimized и resize

```powershell
.\target\debug\examples\capture-window.exe --visibility-power target\acceptance\visibility-idle
```

Фазы `active`, `hidden`, `restored`, `minimized`, `restored-final` длятся по
пять секунд. Evidence: `visibility-power.json`, PNG границ фаз,
`active-begin.png` и `restored.png`. Активная фаза требует `draws > 2` и
`presents > 2`; скрытая и свёрнутая — `draws == 0` и `presents == 0` при
продолжающемся воспроизведении WAV.

Смешанная нагрузка с resize, прокруткой 512 записей и историей:

```powershell
$env:MEDIADEKA_VISIBILITY_SOAK_SECONDS = '300'
.\target\debug\examples\capture-window.exe --visibility-power target\acceptance\visibility-soak
Remove-Item Env:MEDIADEKA_VISIBILITY_SOAK_SECONDS
```

Evidence: `soak.json` и `soak-samples.jsonl`. `soak.json` содержит
`cycles`, `draws`, `presents`, `draw_cpu_percentiles_ms` и позиции WAV.
Сценарий проверяет завершение цикла, продвижение звука и отсутствие движения
позиции назад. Допустимая длительность — от 1 до 3600 секунд.

### Открытие страницы cold и warm

```powershell
$env:MEDIADEKA_ENTITY_SOAK_SECONDS = '60'
.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\entity-navigation --entity-navigation
Remove-Item Env:MEDIADEKA_ENTITY_SOAK_SECONDS
```

Evidence: `entity-navigation.json`, поля
`first_offline_open_ms_including_a11y_sampling`,
`warm_open_ms_including_a11y_sampling` и `soak`. Время включает выборку
дерева доступности; это не чистое время кадра. `soak` содержит число циклов
перехода к исполнителю и назад за заданный интервал.

### Большая библиотека, массовый выбор и фоновая синхронизация

Отдельный SQL-сценарий на 10 000 локальных треках:

```powershell
cargo test --locked --features capture --lib local_library_ten_thousand_tracks -- --ignored --nocapture
```

Evidence: stdout с построением списка и поиском по двум словам. Числа для
этой проверки в рамках подготовки 2026-12-05 не снимались.

#### Подготовка медиатеки в Product Polish 3

На Windows 11 26200, Ryzen 7 9700X, Rust 1.100.0 и SQLite 3.54.1
сопоставлены функции фонового пути открытия «Треков» на базе `84864ac4`
и после переноса подготовки текста глобального поиска из конструктора строки
в сопоставление с запросом. Изолированный профиль содержит 10 000 или
50 000 локальных записей с недоступными файлами и синтетическую подборку
Spotify размером 10% от локальной медиатеки. SQLite профиля использует WAL
и внешние ключи. Для каждой комбинации отброшен первый прогон, затем собраны
16 проб на одном потоке в профиле Cargo `test` с
`capture,embedded-dxbc`. P50 и P95 рассчитаны линейной интерполяцией
по отсортированным пробам.

| Треки | Фильтр и порядок | P50 до → после, мс | P95 до → после, мс |
| --- | --- | ---: | ---: |
| 10 000 | Все, недавние | 324,43 → 258,50 | 340,99 → 272,46 |
| 10 000 | Локальные, по названию | 328,28 → 255,80 | 353,33 → 286,49 |
| 10 000 | Все, запрос «вечер 99», по исполнителю | 300,29 → 228,74 | 325,23 → 236,01 |
| 50 000 | Все, недавние | 1 620,18 → 1 353,72 | 1 735,40 → 1 442,19 |
| 50 000 | Локальные, по названию | 1 643,29 → 1 348,82 | 1 721,26 → 1 421,49 |
| 50 000 | Все, запрос «вечер 99», по исполнителю | 1 451,07 → 1 204,81 | 1 563,87 → 1 416,77 |

Время суммирует чтение и подготовку локальных записей, построение индекса,
заполнение и ранжирование SQLite-проекции, чтение первых 128 позиций.
В «Все, недавние» медиана локальной стадии составила 220,99 → 161,56 мс
для 10 000 и 1 086,30 → 812,52 мс для 50 000 записей. План ранжирования,
число результатов и размер первой порции совпали. Тесты SQL-проекции
проверяют порядок и поиск якоря. Тест глобального поиска находит сохранённый
лайк с транслитерацией названия и альбома.

Артефакты лежат в `app2/target/acceptance/polish-3-projection` в рабочей
копии `C:\git\mediadeka-polish-api`: `baseline.txt`, `candidate.txt`,
`summary.json`, `environment.json` и записи происхождения обоих EXE.
Временно добавленный тест сохранён как `benchmark.patch`. После применения
над каждой ревизией его запускает команда ниже. Серия baseline прошла
первой. Очередь фонового исполнителя, время до отображения окна и Release
в этом замере не измерялись.

```powershell
cargo test --locked --features capture,embedded-dxbc --lib projection_timing -- --ignored --nocapture --test-threads=1
```

UI-сценарий на 10 000 строк, массовый выбор, фоновая синхронизация и
пользовательский сценарий кэша изображений не имеют отдельного hook.
Статус — NOT INSTRUMENTED. Для них обязательны счётчики `FrameEvent::Draw`,
`FrameEvent::Present`, размер рабочего набора, private bytes, dedicated GPU
bytes и число дескрипторов до и после операции. Без такого hook результаты
не считаются подтверждёнными.

### Длительная нагрузка и медиа

`MEDIADEKA_VISIBILITY_SOAK_SECONDS` покрывает длительное воспроизведение
локального WAV, resize, прокрутку и историю в одном процессе. Для длительного
видео, сетевого потока и смены медиа используется отдельный прогон
соответствующего сценария; на 2026-12-05 он NOT VERIFIED.

### Ресурсы

| Показатель | Источник |
| --- | --- |
| Working set, private bytes, dedicated GPU bytes | `soak-samples.jsonl`, `visibility-power.json`, `quality-profile.json` |
| Число дескрипторов | `soak-samples.jsonl`, поле `handle_count` |
| DXGI local/non-local память | `gpu_resources_retire_across_hidden_windows` |
| Размер SQLite, WAL и SHM | файлы профиля `mediadeka.sqlite3`, `-wal`, `-shm` |
| Занятость CPU и GPU | `Get-Counter '\Process(mediadeka)\% Processor Time'`, `'\GPU Engine(*)\Utilization Percentage'` |
| Dedicated/shared GPU memory | `'\GPU Adapter Memory(*)\Dedicated Usage'`, `'\GPU Adapter Memory(*)\Shared Usage'` |

Снимки берутся до и после каждой фазы и на протяжении всего прогона по
`soak-samples.jsonl`.
Тренд считается по первому и последнему отсчёту одинаковой длительности и
одинаковой фикстуры. Счётчики аллокатора, очередей задач и внутренних кэшей
приложения не экспортируются; они помечаются NOT INSTRUMENTED, а не нулём.

### Фактическое предъявление кадров

Метод: запустить измеряемый процесс, снять PresentMon и сопоставить его
интервалы с `FrameEvent::Present` того же процесса.

```powershell
PresentMon.exe -process_name mediadeka.exe -output_file target\acceptance\display\presentmon-60hz.csv -stop_existing_session -terminate_on_proc_exit
```

Для PresentMon 2.x используются длинные опции установленной версии; версия
PresentMon записывается в отчёт. Обязательные поля: `msBetweenPresents`,
`msInPresentAPI`, `msUntilDisplayed`, `msBetweenDisplayed`, `PresentMode`,
`SyncInterval` и `Dropped`.

- `msUntilDisplayed` и `msBetweenDisplayed` доказывают фактическое
  предъявление дисплеем.
- `msBetweenPresents` сопоставляется с `present_interval_percentiles_ms` из
  `visibility-power.json`.
- Пропуск кадра для 60 Гц — `msBetweenDisplayed > 25 ms`, для 120 Гц —
  `msBetweenDisplayed > 12.5 ms`; порог 1.5 бюджета фиксируется в отчёте.
- `SyncInterval` и `CurrentRefreshRate` подтверждают конфигурацию 60 или
  120 Гц.

GPU timestamps снимаются отдельно в PIX или WPA. Запуск без PIX/WPA не
доказывает длительность GPU-стадий. `quality-performance-extended.json`
остаётся wall-clock измерением offscreen draw и readback.

## Fluid Glass: поверхность нулевого размера

Путь приложения не отправляет шейдер или raster filter, если размер
фактической области фонового canvas равен нулю хотя бы по одной оси.
Это устраняет попытку графической работы без области вывода. При
положительном размере ветка остаётся неизменной, в том числе bounding
маски оптического прохода, профиль качества, DPR и параметры шейдера.
Ресурсами атласа, промежуточными render targets и pipeline state по-прежнему
владеет закреплённый renderer GPUI. Размер выделений и время кадров для
этого изменения не измерялись.

## D3D11 Device Loss

Физический device loss, TDR и восстановление после
`DXGI_ERROR_DEVICE_REMOVED` на 2026-12-05 NOT VERIFIED. Синтетическая замена
renderer, fallback на штатную компиляцию шейдера и успешный `--d3d11-fallback`
не являются доказательством физического reset.

Проверка допустима только на согласованном стенде с известным механизмом
сброса, контролем пользовательской сессии и фиксацией `DeviceRemovedReason`.
До такого прогона в отчётах указывается NOT VERIFIED, а не PASS.

## Status Summary

| Направление | Статус |
| --- | --- |
| Скрипт измерения сборки и Quality Gates | реализован, синтаксис проверен; реальные сборки в рамках подготовки 2026-12-05 не запускались |
| Базовый ряд #31 | TIM-29, три ревизии. Измерены сборки и попытки проверок. Есть ошибки тестов. |
| Startup, idle, hidden, minimized, resize, navigation, long playback hooks | доступны; прогоны в рамках подготовки 2026-12-05 не выполнялись |
| 10k UI, массовый выбор, фоновая синхронизация, UI image cache | NOT INSTRUMENTED |
| GPU timestamps | требуют PIX или WPA; NOT VERIFIED |
| Фактическое предъявление 60/120 Гц | NOT VERIFIED |
| Физический D3D11 device loss | NOT VERIFIED |

## Dependencies

- [Стратегия тестирования](testing-strategy.md)
- [Runtime executors](../runtime/executors.md)
- [Кэши](../cache/architecture.md)
- [База данных](../persistence/database.md)
- [Локальная медиатека](../media/local-library.md)
- [Взаимодействие](../gui/interaction.md)

## Consumers

- [Quality Gates](quality-gates.md)

## Implementation

- `app2/scripts/measure-build.ps1`
- `app2/examples/capture_window/startup_timing.rs`
- `app2/examples/capture_window/studio/visibility_power.rs`
- `app2/examples/capture_window/studio/visibility_power/soak.rs`
- `app2/examples/capture_window/studio/quality.rs`
- `app2/examples/capture_window/studio/entity_navigation.rs`
- `app2/src/storage/query_plan_tests.rs`
- `app2/src/ui/assets/tests/native.rs`
- `docs/QUALITY.md`
