---
id: quality.quality-gates
status: implemented
type: architecture
sources:
  - app2/xtask/src/main.rs
  - app2/scripts/check-native-e2e.ps1
  - app2/examples/capture_window/studio/visibility_power.rs
  - app2/examples/capture_window/startup_timing.rs
  - app2/examples/capture_window/d3d11_fallback.rs
  - app2/examples/capture_window/release_a11y.rs
  - app2/examples/capture_window/studio.rs
  - app2/examples/capture_window/studio/quality.rs
  - app2/examples/capture_window/studio/visual.rs
  - app2/src/ui/workspace/startup.rs
  - app2/examples/capture_window/studio/visibility_power/soak.rs
  - app2/src/ui/fluid_glass/graphics.rs
  - app2/src/ui/fluid_glass/graphics/d3d11/fluid-glass.hlsl
  - app2/scripts/compile-fluid-glass-dxbc.ps1
  - scripts/Build-Release.ps1
  - docs/QUALITY.md
depends_on:
  - quality.testing-strategy
  - quality.performance-baseline
  - gui.interaction
used_by: []
---

# Quality Gates

## Responsibility

Единая точка проверок в `app2/xtask`; быстрые статические гейты падают до
дорогой компиляции.

## Contracts

```text
cargo xtask quality
cargo xtask quality --full
cargo xtask quality --fast
cargo xtask quality --integration
cargo xtask quality --e2e
cargo xtask quality --smoke
cargo xtask quality --performance
cargo xtask quality --legacy
cargo xtask quality --architecture
cargo xtask quality --security
cargo xtask quality --gui
cargo xtask quality --integrations
cargo xtask quality --docs
cargo xtask quality --comments
cargo xtask quality --fmt
cargo xtask quality --clippy
cargo xtask quality --test
```

## Modes

| Режим | Состав |
| --- | --- |
| `--fast` | Статические гейты, тесты xtask, fmt check, `cargo check --all-targets` |
| `--integration` | Библиотечный набор с локальными интеграционными сценариями |
| `--e2e` | Навигация, Tab в виртуальной истории, libmpv/WASAPI, восстановление очереди, prefetch на Windows |
| `--smoke` | Сборка и нативное открытие и закрытие окна на Windows |
| `--performance` | D3D11 capture High, кадры и JSON-профиль 1920 × 1080 |
| `--full` или без флагов | Статические гейты, fmt, Clippy, библиотечный набор и тесты xtask |

Windows CI кэширует cargo registry, git-зависимости и `app2/target` по хэшу
`Cargo.lock`, затем выполняет fmt, clippy, библиотечные тесты, статические
гейты (включая `--docs` и `--comments`) и сборку приложения.

Для профилирования видимого окна `capture-window --visibility-power <каталог>`
записывает пять фаз по пять секунд. JSON содержит число отсчётов, P50/P95/P99
для времени GPUI Draw на CPU и интервалов между окончаниями Present.
Интервалы Present отражают темп предъявления кадров, а не время работы GPU.
Скрытая и свёрнутая фазы проверяют отсутствие Draw/Present при продолжающемся
воспроизведении. Полное время offscreen рендера с readback измеряет
отдельный режим `--performance`.

`capture-window --fluid-glass <каталог> --performance --extended` добавляет
120 последовательных замеров после стандартного прогона High 1920 × 1080
при 96 DPI. Оба режима используют скрытое окно с локальной фикстурой без
воспроизведения. Стандартные PNG и `quality-profile.json` сохраняют прежний
формат, включая восемь отсчётов времени в JSON. В `quality-performance-extended.json`
сохраняются исходные времена в порядке замера и P50/P95/P99 по ближайшему
рангу `ceil(N × p / 100)`. Шаг фазы шейдера 40 мс задаёт последовательность
кадров независимо от времени работы GPU.

Каждый замер включает принудительную отрисовку GPUI, растеризацию на GPU и
чтение пикселей обратно в память процесса. Кодирование PNG и экранный Present
в этот интервал не входят. Сразу до и после серии записываются рабочий набор,
private bytes и выделенная GPU-память текущего процесса по Windows PDH.
Недоступный счётчик представлен `null`. Каждый отсчёт памяти описывает
процесс в момент чтения счётчиков.

Для проверки освобождения ресурсов нескольких окон используйте отдельный
[сценарий памяти GPU](testing-strategy.md#память-gpu-при-вытеснении-и-resize).
Он снимает фактическую память по сегментам DXGI во время вытеснения,
resize и закрытия окон.

На Windows тот же режим принимает `MEDIADEKA_VISIBILITY_SOAK_SECONDS` от 1 до
3600 секунд. Для пятиминутного прогона из `app2/`:

```powershell
$env:MEDIADEKA_VISIBILITY_SOAK_SECONDS = '300'
cargo run --locked --features capture --example capture-window -- --visibility-power target/acceptance/visibility-soak
Remove-Item Env:MEDIADEKA_VISIBILITY_SOAK_SECONDS
```

Этот прогон использует один процесс, отдельный временный профиль, локальный
PCM WAV и действующий выход WASAPI. Окно само активируется. Во время измерения
оно должно оставаться активным, пользовательский ввод не нужен. Между
обычными фазами «активное окно без ввода» и «скрытое окно» примерно раз в
секунду меняется размер области окна между 800 × 400 и 1100 × 700, колесо
прокручивает локальный плейлист из 512 записей, после чего открывается история.
Прогон проверяет завершение цикла, поток WASAPI и продвижение позиции WAV.
Для смешанного прогона отсчёты на границе активной фазы могут ждать свежий
сигнал WASAPI до 12 секунд. Время Draw и Present по-прежнему измеряется в
пятисекундном окне. Активная фаза также требует свежий ненулевой сигнал
внутри этого окна после первой секунды. В `visibility-power.json` поле
`audio_observation` содержит начало и конец принятого чтения и обе его
границы в микросекундах от начала фазы.

`soak-samples.jsonl` содержит отсчёты процесса по циклам и на границах фаз:
время от начала записи в миллисекундах, рабочий набор, private bytes,
выделенную видеопамять процесса из Windows PDH в байтах, число дескрипторов
и состояние воспроизведения. Недоступные системные счётчики записываются
как `null`. `soak.json` содержит длительность смешанной фазы, число циклов,
Draw и Present, процентили времени Draw на CPU и начальную и конечную
позиции WAV в секундах. Эти отсчёты позволяют сравнивать повторные прогоны
на одном устройстве. Draw и Present не измеряют частоту физического дисплея
или длительность выполнения шейдеров на GPU.

`capture-window --startup-timing <каталог>` открывает видимое окно. JSON
содержит первый GPUI Present, момент готовности локальных данных и первый
Present экрана Welcome или рабочей области после готовности данных и
заставки. Отсчёт начинается перед инициализацией приложения внутри
процесса. Первый запуск создаёт профиль в `<каталог>/startup-profile`,
повторные используют этот же профиль. Метрики относятся к кадрам GPUI до
вывода композитором Windows.

Windows-пакет собирается с `embedded-dxbc`. Встроенные стадии Fluid Glass
для Direct3D 11 проверяются по полному переведённому HLSL и именам точек
входа. При расхождении или отказе устройства GPUI компилирует WGSL
штатным путём. Для Linux и macOS используется обычная регистрация шейдера.
Байткод входит в исполняемый файл и не зависит от профиля.

Для генерации парных артефактов из `app2/` запустить
`cargo test --release --locked --features capture --lib fluid_glass_translates_to_direct3d`.
Этот тест сохраняет HLSL из текущего WGSL в
`app2/target/acceptance/fluid-glass.hlsl`. Скрипту
`scripts/compile-fluid-glass-dxbc.ps1`
передать путь к этому HLSL и к `fxc.exe` Windows SDK 10.0.26100.0.
Сборка использует `vs_5_0` и `ps_5_0` с `/O3`. Проверка
`fluid_glass_embedded_dxbc_matches_current_hlsl` подтверждает соответствие
актуальному переводчику с включённым `embedded-dxbc`. Для A/B тот же
capture-бинарник с переменной `MEDIADEKA_CAPTURE_RUNTIME_DXBC` использует
штатный путь компиляции.

Полный `--fluid-glass <каталог> --visual` для 1920 × 1080 сравнивает два
кадра Gem Smoke с одинаковыми seed и временем. Статический режим завершает
переход паттерна. Перед снимками тест ждёт завершения морфа иконки очереди
и затухания реальной полосы прокрутки. Оптические проверки, повторный кадр
и матрица из 81 сочетания используют полноразмерные снимки окна.

Одинаковые WGSL и комплект байткода используют один зарегистрированный
шейдер. Комплекты с отличающимися стадиями, а также регистрация без
встроенного байткода получают отдельные ID и записи кэша renderer.

На Windows capture-сборка с `capture,embedded-dxbc` принимает
`capture-window --d3d11-fallback <каталог>`. Два скрытых окна рисуют один
фиксированный предпросмотр Fluid Glass без профиля, плеера или аудио.
Во втором окне HLSL и точки входа совпадают, а фрагментная стадия намеренно
обрезана, чтобы Direct3D проверил и отклонил байткод. После штатной
компиляции RGBA совпадает с эталонным встроенным вариантом. Для нативной
проверки `GPUI_TRACE_D3D11_CUSTOM_SHADER=1` должна показать
`embedded`, `rejected-embedded` и `compiled` для Fluid Glass.

Windows release-сборка `capture-window` с `capture` поддерживает
`--release-a11y-provenance <каталог>`. В отдельном окне проверяются два
разных `element_id` кнопок с одинаковой меткой и отсутствие отладочных
`view` и `source_location` в дереве UIA. Сценарий не открывает профиль
или плеер.

## Волновой CI

Полный кроссплатформенный прогон выполняется один раз на волну: PR ветки
волны в `main` или явный `workflow_dispatch`. Задачные ветки, коммиты и PR в
ветку волны полный CI не запускают; там выполняются локальные целевые
проверки, независимое ревью и приёмка. Пост-merge `Main merge verification`
сверяет дерево `main` с проверенной головой PR и требует success у
обязательных check-runs; это детектор, не блокирующий гейт. Триггеры, владение
и порядок интеграции описаны в [CI волны](ci-wave.md).

## Invariants

- `--legacy` запрещает маркеры удалённой Classic-оболочки.
- `--architecture` запрещает импорт GPUI во всех модулях, кроме `ui`, ограничивает
  прямые зависимости `providers` списком `localization`, `model`, `profile`, `telemetry` и
  запрещает `music → ui/visual`. Проверка работает и на реальном дереве
  (`repository_layers_match_the_declared_boundaries`).
- `--security` ищет `.env`, ключи и запускает `cargo audit`, если он установлен.
- `--gui` требует непустые WGSL-модули.
- `--docs` проверяет уникальность id, существование зависимостей, ссылок и
  путей `sources`.
- `--comments` проверяет добавленные строки изменённых исходников; строковые
  литералы, URL и обязательные лицензионные заголовки не считаются
  комментариями.
- `MEDIADEKA_SKIP_SLOW=1` оставляет статические проверки.

## Implementation

- `app2/xtask/src/main.rs`
- `docs/QUALITY.md`
- [Базовые показатели производительности](performance-baseline.md)

## RustSec

Аудит `Cargo.lock` от 2026-12-02 учитывает обновления `cookie` до 0.18.3 и
`url` до 2.5.9. Снимок `librespot-core` использует `quick-xml` 0.41 и
сохраняет прежнюю XML 1.1 нормализацию. Проверка подписи Spotify AP
через `ring` использует прежний публичный ключ и параметры PKCS#1 v1.5 с
SHA-1. Отдельная операция HMAC протокола сохранена. Старые `quick-xml`
0.38.4 и `rsa` 0.9.10 удалены из lockfile.

`core`, `protocol` и транзитивный `oauth` разрешаются из одного публичного
Git-коммита. Ветка `codex/librespot-c3bbdf7-security` удерживает объект
`24495faf2d056b6eceb2949dcb98904c353d94cf` и не содержит workflow. При
обновлении зависимости сверить исходный diff, тест подписи, полный audit и
проверки Spotify и пакетов на поддерживаемых платформах.

[Закреплённый снимок librespot](https://github.com/starsinc1708/mediadeka/tree/24495faf2d056b6eceb2949dcb98904c353d94cf)
[RUSTSEC-2026-0194](https://rustsec.org/advisories/RUSTSEC-2026-0194)
[RUSTSEC-2026-0195](https://rustsec.org/advisories/RUSTSEC-2026-0195)
[RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071)

## Constraints

- Не добавлять второй framework проверок.
- SKIP и BLOCKED не считать PASS.
