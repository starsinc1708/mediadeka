# Матрица измерений Mediadeka

Команды выполняются из `app2/` и используют target текущего worktree. Точные
поля и границы доказательств — в
[performance-baseline.md](../../../../v2-docs/quality/performance-baseline.md).

| Вопрос | Команда или сценарий | Что доказывает | Что не доказывает |
| --- | --- | --- | --- |
| Время сборки и проверок | `pwsh -File scripts/measure-build.ps1 -OutputDir target/acceptance/build-measurement/run-01` | холодную, no-op и touch-сборку, компиляцию тестов и гейты | GPU, Present, дисплей |
| CPU Draw и Present | `cargo run --locked --features capture --example capture-window -- --visibility-power target/acceptance/visibility-power` | время Draw на CPU и интервалы Present | время GPU и предъявление дисплеем |
| Старт приложения | `... --startup-timing target/acceptance/startup` | первый Present и готовность данных | причину задержки без отдельного профиля |
| Offscreen render + readback | `... --fluid-glass target/acceptance/fluid-glass --performance --extended` | wall-clock принудительного кадра и память процесса | GPU timestamps, Present, дисплей |
| D3D11-профиль | `cargo xtask quality --performance` | кадры, readback, память и PNG High 1920 × 1080 | длительность стадий GPU без PIX/WPA |
| Память при resize/вытеснении | `cargo test --locked --features capture,embedded-dxbc --lib gpu_resources_retire_across_hidden_windows -- --ignored --nocapture` | память DXGI по сегментам и восстановление после вытеснения | отсутствие утечки драйвера навсегда |
| План SQLite | `cargo test --locked --lib storage::query_plan_tests` | выбранный план горячих запросов, WAL и foreign keys | фактическую скорость на всех профилях |
| Большая медиатека | `cargo test --locked --features capture --lib local_library_ten_thousand_tracks -- --ignored --nocapture` | поведение на 10 000 локальных треках | продакшн-нагрузку всех провайдеров |
| Фактическое предъявление | PresentMon `msUntilDisplayed`, `msBetweenDisplayed`, `Dropped` | предъявление и пропуски кадров | длительность шейдеров |
| GPU-стадии | PIX GPU capture или WPA GPU timeline | длительность стадий и timestamps | ожидание композитора и дисплея |

## Обязательные поля прогона

- ОС, build, CPU, память, Rust и cargo, commit, ветка, `git status`.
- `CARGO_TARGET_DIR`, `CARGO_INCREMENTAL`, `RUSTC_WRAPPER`, feature set.
- Адаптер, драйвер, DPI, размер клиентской области, refresh rate, схема питания.
- Путь к сырому артефакту, SHA-256 бинаря и кадров, время прогона.

## Ограничения

- Не сравнивать прогоны с разным адаптером, DPI, окном или профилем.
- Не считать `SKIP`, `BLOCKED` и отсутствующий счётчик успешной проверкой.
- Не запускать тяжёлые сценарии одновременно с другими сборками.
