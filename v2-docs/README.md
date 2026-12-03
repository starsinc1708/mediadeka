# Mediadeka v2 — документация

Текущий код включает **Fluid Glass 5.0** для Windows x64. Нативное приложение на GPUI объединяет локальные файлы, Яндекс Музыку, YouTube Music, SoundCloud, Spotify и Jellyfin в общем поиске, медиатеке, очереди и истории. Fluid Glass 5.0 связывает оформление со звуком процесса и добавляет пространственные переходы между музыкальными страницами, очередью и полноэкранным плеером.

## Оглавление

- [INDEX.md](INDEX.md) — точка входа в техническую документацию и граф архитектуры.
- [GRAPH.md](GRAPH.md) — карта зависимостей подсистем.
- [PROGRESS.md](PROGRESS.md) — текущий статус, выполненные проверки и известные ограничения.
- [SPEC.md](SPEC.md) — спецификация, сценарии и критерии приёмки.
- [DIRECTIVE.md](DIRECTIVE.md) — правила работы: чистый код и граф архитектурной документации.
- [release/README.md](../release/README.md) — готовая релизная папка, запуск и проверка.
- [app2/](../app2/) — исходники приложения.

## Сборка и запуск

Из `app2/`:

```powershell
cargo build --locked
cargo run --locked
```

Для сборки нужны Windows x64, Rust с целью `x86_64-pc-windows-msvc`, MSVC Build Tools и Windows SDK. Для нативных прогонов `libmpv-2.dll` кладётся рядом с исполняемым файлом; в `release/` он уже есть.

## Проверки

```powershell
cargo fmt --all -- --check
cargo clippy --locked --features capture --all-targets -- -D warnings
cargo test --locked --features capture --lib
cargo build --locked --features capture --example capture-window
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-visual --visual
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-controls --controls
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-player-layout --player-layout
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-hero --details
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-collapsing-hero --collapsing-hero
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-spatial --spatial-motion
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-fullscreen --native-fullscreen
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-listening-tabs --listening-tabs
& .\target\debug\examples\capture-window.exe --home target/acceptance/run-shelf-motion shelf-motion
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-queue --queue-motion
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-track --track-motion
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-audio --audio
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/run-entity-navigation --entity-navigation
& .\target\debug\examples\capture-window.exe --diagnostics target/acceptance/run-diagnostics
```

`--visual` сохраняет матрицу «палитра × паттерн», сравнения A/B и диагностические слои стыков. `--controls` проверяет управление и воспроизведение. `--player-layout` сверяет три зоны плеера, границы под рабочей областью, квадратную обложку, позицию после перемотки, фокус и данные звука на 1920 × 1080, 1100 × 700, 800 × 400 и 800 × 400 при 150% DPI с локальным WAV. `--details` и `--spatial-motion` охватывают Hero, переходы и раскрытие правой панели. `--native-fullscreen` задаёт размер скрытого окна через Win32 `WM_DPICHANGED` без активации. Сценарий проверяет отсутствие foreground у окна с DWM cloak, границы окна и монитора, фокус и позицию воспроизведения и сохраняет полноэкранные кадры вкладок «Обложка» и «Текст». `--queue-motion` и `--track-motion` записывают промежуточные кадры очереди и смены трека. Для `--audio` нужен выход Windows с доступным звуковым сигналом процесса.

`--collapsing-hero` проверяет сворачивание и обратное раскрытие на альбомах, плейлистах, артистах и локальных коллекциях. Сценарий сохраняет нативные кадры, геометрию обложки, доступную группу второстепенных действий и дерево доступности. Передайте `--high-contrast` для прогона с повышенной контрастностью.

`--listening-tabs` проверяет пиксели акцентной черты, локальную подсветку наведения, выбор «Обложка» и «Текст», фокус и сохранение локального воспроизведения на трёх размерах окна. Для проверки повышенного контраста добавьте `--high-contrast`.

`--home <каталог> shelf-motion` проверяет перелистывание полки, разворот на ходу, повторное нажатие, неизменную позицию стрелок и доступность карточек. Сценарий сохраняет нативные кадры и машинный отчёт. Для проверки повышенного контраста добавьте `--high-contrast`.

`--player-layout` также записывает `timing` в `player-layout.json`: отдельно `window.draw` и полный `window.draw + render_to_image` с чтением D3D11. Итоговые кадры, числа и ограничения лежат в `app2/target/acceptance/glint-inspired/`.

`--lyrics-stage6 --local-versions <каталог кадров> <MP3 от 8 секунд>` меняет файлы текста рядом с копией аудио во время воспроизведения. Сценарий проверяет построчный TTML, переход на пословный LRC и доступность отдельного TXT через меню источника.

`--entity-navigation` проверяет ссылки на трек, артистов и альбом, возврат клавиатурного фокуса, инспектор, явный просмотр текста и непрерывность воспроизведения. Для длительного прогона установите `MEDIADEKA_STUDIO_SCENE=1920x1080` и `MEDIADEKA_ENTITY_SOAK_SECONDS=180`.

`--music-pages <каталог кадров> <изолированный профиль> mixed-catalog` по очереди открывает публичный альбом Яндекс Музыки и трек YouTube Music. Для чистого замера создайте пустой файл `mediadeka.sqlite3` в отдельном каталоге профиля. При `MEDIADEKA_ENTITY_SOAK_SECONDS=180` сценарий повторяет открытия три минуты и сохраняет `mixed-catalog.json` с временем первого полезного кадра каждого открытия.

## Релиз

Пакеты содержат тексты `LICENSE` и `NOTICE` закреплённого форка GPUI
`af0cc28193ba62dc5377a6e95d04f7a47634e7bc`. В Windows ZIP они лежат в `licenses/`,
в Linux DEB — в `/usr/share/doc/mediadeka/`, в macOS app — в `Contents/Resources/`.
Файлы лицензии и уведомления используют LF при checkout на каждой платформе.
Windows ZIP включает `embedded-dxbc`. Флаг записывается в `build-info.json`.
Скрипт [Build-Release.ps1](../scripts/Build-Release.ps1) использует этот же флаг при сборке.
[Закреплённый снимок GPUI](https://github.com/starsinc1708/mediadeka/tree/af0cc28193ba62dc5377a6e95d04f7a47634e7bc)

[release/](../release/) — готовая сборка: `mediadeka.exe` и `libmpv-2.dll` лежат рядом.

SHA-256 файлов — в [release/SHA256SUMS.txt](../release/SHA256SUMS.txt).

Принятые материалы приёмки:

- `../app2/target/acceptance/visual-final/` — 81 кадр матрицы «палитра × паттерн», дробное масштабирование, детерминизм и производительность.
- `../app2/target/acceptance/controls-final4/` — шов, совпадение оптической кромки, изменение размера.
- `../app2/target/acceptance/hero-stage/after/` — страницы альбома, исполнителя и плейлиста на 1920 × 1080, 800 × 400, 150% DPI и в повышенной контрастности.
- `../app2/target/acceptance/glint-inspired/` — мягкий транспорт, локальное стекло, группы действий и фазы «Сейчас играет»: исходные и итоговые кадры, `glass-comparison.json`, `summary.json` и команды повтора.
