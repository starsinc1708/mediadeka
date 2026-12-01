# Перенос системы контролов Sonora в Mediadeka

План реализации по разбору исходников от 27 ноября 2026 года.

## Цель и границы

Перенести проверяемые решения Sonora для кнопок, строк меню и иконок в существующий контракт Editorial Control System. Первая контрольная точка — нативная приёмка селектора «Сортировка» на странице плейлиста. Следующие этапы опираются на её результаты.

Перед реализацией прочитать [AGENTS.md](../AGENTS.md), [§4.13 и §5.10 SPEC.md](SPEC.md) и [PROGRESS.md](PROGRESS.md). Сценарии и критерии, которые меняют поведение, добавить в SPEC.md до правок кода. Подтверждённые результаты внести в PROGRESS.md после проверок. Переиспользовать текущие контракты Fluid Glass, GPUI и Guise. Сохранять штатные точки входа, команды, локализацию, фокус и границы между UI и воспроизведением.

## Источники

- **Приложение Sonora** — [v0.50.3](https://github.com/sonorahq/sonora/releases/tag/v0.50.3), коммит `1cb2c2c5044b38c9c99a04eaf91e4411801f71f9`, совпавший с публичным тегом, веткой `stable` и локальной копией. У проверенной второй локальной копии [`a781575`](https://github.com/sonorahq/sonora/compare/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9...a78157527c8fe68d4d6e1e8fb63fa400da2d1ce1) различаются кнопка и транспорт. Проверенная публичная [`main` на `ec2aba5`](https://github.com/sonorahq/sonora/blob/ec2aba5717fdfc58d640fb4f08d4aecfa8944d05/Cargo.toml) также меняет меню, метрики и ревизию GPUI. Ссылки в таблице закреплены за `v0.50.3`.
- **Движок** — `sonorahq/gpui`, ревизия `17c64aee9228a133d05914487a487676364b299e`, общая для Mediadeka и Sonora `v0.50.3`. Движок предоставляет базовые элементы и платформенный слой. Компоненты Sonora находятся в `crates/ui`, загрузка иконок — в `crates/icons`, штатные вызовы — в `crates/views`. [Манифест Mediadeka](../app2/Cargo.toml) · [Манифест Sonora](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/Cargo.toml#L12-L59) · [Дерево GPUI](https://github.com/sonorahq/gpui/tree/17c64aee9228a133d05914487a487676364b299e/crates)
- **Контекст Mediadeka** — во время разбора `HEAD` был `920df4757730bbe089422560fb687b5c07b6be5c` с рабочими правками в плеере, меню и `ActionIcon`. `design_system/controls.rs`, `design_system/icons/buttons.rs` и `components/overlay.rs` тогда ещё не отслеживались Git. Перед реализацией сверить их текущее состояние и строить базовую линию по файлам рабочего дерева. [История приёмки](PROGRESS.md)

## Sonora → Mediadeka

| Компонент | Подтверждённое поведение Sonora | Переиспользование и адаптация в Mediadeka |
| --- | --- | --- |
| **Кнопка с подписью** | `Button` объединяет Ghost, Secondary, Outline, Primary и Destructive. Базовые высоты 26, 32 и 36 DIP растут с размером текста. Обычный глиф — 16 DIP. `reserve` держит место для меняющейся подписи. [Button](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/ui/src/button.rs#L142-L298) · [Metrics](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/ui/src/metrics.rs#L57-L102) · [Экран Detail](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/views/src/screens/detail.rs#L622-L693) | Использовать Guise `Button`, `ControlVariant` и существующие действия Hero. Заимствовать идею резервирования ширины там, где подпись меняется и сдвигает соседние команды. Размеры, состояния и материалы брать из Fluid Glass. [Guise Button](../app2/vendor/guise/src/button.rs) · [ControlVariant](../app2/src/ui/design_system/controls.rs) · [Кнопки Hero](../app2/src/ui/design_system/icons/buttons.rs) |
| **Icon button и транспорт** | Нижний и полноэкранный плееры используют общий `transport`. Play/Pause меняет SVG под одним ID. Shuffle и Repeat отмечаются акцентом и точкой, Repeat One меняет глиф. Previous/Next учитывают очередь. Кнопка гасит hover и масштабируется при press. Имя берётся из `name`, подписи или локализованной подсказки. Базовый `Button` сам не назначает `FocusHandle` и порядок Tab. GPUI преобразует Enter/Space в click для сфокусированного элемента. [Транспорт](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/views/src/shared/transport.rs#L150-L275) · [Нижний плеер](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/views/src/chrome/player_bar.rs#L650-L686) · [Полноэкранный плеер](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/views/src/shells/fullscreen.rs#L879-L894) · [Имена и состояния](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/ui/src/button.rs#L761-L842) · [Клавиатурный click GPUI](https://github.com/sonorahq/gpui/blob/17c64aee9228a133d05914487a487676364b299e/crates/gpui/src/elements/div.rs#L3040-L3098) | Использовать Guise `ActionIcon`, текущий векторный глиф и обратную связь плеера. Сохранить постоянный hitbox, масштабирование только глифа, hover/press 140/80 мс, доступное имя, `AutomationId`, Tab и контур фокуса. Состояние получать от плеера. [Транспорт](../app2/src/ui/player/controls.rs) · [ActionIcon](../app2/vendor/guise/src/actionicon.rs) |
| **Строка меню и разделитель** | `MenuItem` различает `selected`, `checked`, подсветку клавиатурного курсора и `disabled`. Галочка отражает выбор, курсор перемещается отдельно. Разделитель рисуется отдельно. «Копировать ссылку» показывает причину недоступности. Обычный click подключается по наличию callback, поэтому флаг `disabled` сам по себе не гарантирует блокировку во всех сочетаниях API. [Рендер строк](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/ui/src/menu.rs#L885-L1048) · [Команда копирования](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/views/src/shared/menus/context.rs#L1474-L1489) | Использовать `MenuLayout::rule`, `menu_item`, `menu_value` и `ControlVariant::MenuItem`. Хранить выбор отдельно от курсора. Проверять доступность до запуска общей команды указателем, клавишей или средствами автоматизации. В проверенной ревизии GPUI явный `aria_disabled` не найден. Фактическое объявление недоступности подтвердить через Windows UI Automation. [Оверлей](../app2/src/ui/components/overlay.rs) · [Строки плейлиста](../app2/src/ui/playlist/popup.rs) |
| **Якорь, клавиши и возврат фокуса** | `Popup` привязывается к позиции указателя и укладывается в окно. `Picker` использует `Popover` с измеряемым триггером, например в выборе аудиоустройства. Стрелки, Tab/Shift+Tab и Enter подключаются через `MenuSearch` при его наличии. `MenuSearch` сохраняет и возвращает фокус. Escape закрывает открытое меню через наблюдатель клавиш. Универсальный возврат фокуса на триггер обычного `Popup` исходниками не подтверждается. [Popup](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/ui/src/popup.rs#L61-L100) · [Фокус и клавиши MenuSearch](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/ui/src/menu.rs#L263-L405) · [Привязки клавиш](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/input/src/lib.rs#L123-L127) · [Выбор аудиоустройства](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/views/src/chrome/output_picker.rs#L39-L111) | Использовать `TriggerBounds`, `MenuLayout::place` и подходящие части жизненного цикла `Select`. Согласовать обработку фокуса на двух реальных сценариях, прежде чем выделять общий код. Сохранить фокус диалога или экрана, открытого командой. [Select](../app2/src/ui/components/overlay.rs) · [Меню плейлиста](../app2/src/ui/playlist/popup.rs) · [Качество звука](../app2/src/ui/player/sound_details.rs) · [Аудиоустройства](../app2/src/ui/player/panels.rs) |
| **Иконки и анимации** | `icons::path` ищет встроенный SVG в активном пакете, затем в `common` и Lucide. Проверенные контурные Lucide используют 24×24, штрих 2 и `currentColor`. У проверенных Iconoir и Solar штрих 1,5. Remix Shuffle использует заливку. `Svg::text_color` задаёт цвет. Смена глифа, появление, наложение, вращение и сдвиг реализованы в виджете. [Реестр](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/icons/src/lib.rs#L54-L110) · [Lucide Shuffle](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/assets/icons/lucide/shuffle.svg) · [Рендер глифа](https://github.com/sonorahq/sonora/blob/1cb2c2c5044b38c9c99a04eaf91e4411801f71f9/crates/ui/src/button.rs#L1039-L1052) | Использовать `IconRenderer`, `IconName`, Lucide из Guise и `Glyph`/`AnimatedGlyph`. Сохранить общую сетку 24×24 и действующие морфы Play/Pause, More и стрелки селектора. При необходимости добавлять конкретный лицензированный SVG через существующий рендерер. Проверить цвет и оптический вес в используемых размерах 14–24 DIP. [Векторный рендерер](../app2/src/ui/design_system/icons.rs) · [Каталог глифов](../app2/src/ui/design_system/icons/catalogue.rs) |

## Порядок реализации

### 1. Снять базовую линию

1. Сверить рабочее дерево с `SPEC.md` и `PROGRESS.md`. Прочитать существующие реализации и приёмочные сценарии по таблице. Сохранить текущие рабочие правки.
2. Собрать стенд с `--locked` и снять нативные кадры и семантические снимки для плейлиста, галереи и транспорта. Записать команды, режимы, fixture и артефакты. Если уже воспроизводится сбой за пределами пилота, сохранить его как часть базовой линии.
3. Зафиксировать изменяемое поведение и критерии в `SPEC.md` до изменения кода.

### 2. Пилот на «Сортировке» плейлиста

1. Начать с `playlist-sort` в [playlist/table.rs](../app2/src/ui/playlist/table.rs), `MenuKind::Sort` и `Command::Sort` в [playlist/popup.rs](../app2/src/ui/playlist/popup.rs). Сопоставить работу с [overlay::Select](../app2/src/ui/components/overlay.rs) и использовать имеющиеся `SelectTrigger`, `MenuLayout` и `Glyph::ChevronDown`.
2. Согласовать открытие, клавиатурный курсор, выбор и восстановление фокуса. Удержать кнопку в доступной ширине при смене подписи. При изменении окна обеспечить корректное размещение панели и доступ ко всем строкам.
3. Обновить штатный сценарий [playlist review](../app2/examples/capture_window/playlist_review.rs) для сортировки. Проверить разделитель и недоступную строку через [галерею](../app2/examples/capture_window/studio/appearance.rs) без добавления этих строк в меню сортировки. Снять кадры и семантические снимки. Исправить отклонения до переноса следующих поверхностей.

### 3. Расширить проверенный контракт меню

1. Подключить меню действий Hero и трека, в том числе контекстный вызов от указателя. Затем проверить применимость общего кода к селекторам источников, сортировки и аудиоустройств.
2. Сохранить владельца каждой команды и порядок обработки Escape. Для команд, открывающих диалог или маршрут, передать фокус новой поверхности. Для исчезнувшего триггера выбрать ближайшую пригодную точку возврата по контракту экрана. В панель качества перенести только те части, которые применимы к её действиям.
3. Повторить приёмку на каждом переведённом маршруте. Проверить меню у границ окна, в прокручиваемом контейнере и при смене состояния команды во время открытия.

### 4. Расширить проверенные решения кнопок и иконок

1. Применить подтверждённые размеры, состояния и семантику к действиям Hero и инструментам с использованием текущих токенов Fluid Glass. Пройти Classic для общих музыкальных глифов и штатных команд.
2. Транспорт принимать отдельно по существующему [control-feedback](../app2/examples/capture_window/studio/control_feedback.rs). Сохранить размеры цели, отличимый фокус, действие указателя и клавиатуры, отсутствие активации при отпускании за пределами и обработку двух быстрых активаций. Проверить состояния Play/Pause, Previous/Next, Shuffle и Repeat, включая конечный кадр при reduced motion.
3. Добавлять ассет только под конкретный недостающий глиф. Для каждого изменённого глифа проверить вид в покое, активное состояние и цвет на обычном и контрастном фоне.

### 5. Закрыть приёмку

Сверить итоговый diff с задачей и исходным состоянием. Прогнать линты, тесты и нативные сценарии по затронутым точкам входа. В `PROGRESS.md` записать подтверждённые результаты, команды повторения, ссылки на кадры и отчёты и оставшиеся ограничения. Сборку с неподтверждёнными сценариями в `release/` не помещать.

## Критерии пилота

- **Ввод.** Tab доходит до `playlist-sort`. Enter и Space открывают меню с кнопки. Up/Down меняют курсор отдельно от выбранного значения. Enter применяет ровно одну сортировку. Escape и клик снаружи закрывают меню и восстанавливают фокус. Галерея подтверждает пропуск разделителя и недоступной строки, а также блокирование действия недоступной строки для указателя, клавиатуры и UI Automation.
- **Доступность.** Дерево содержит доступное имя и стабильный ID триггера, состояние раскрытия, роли меню и строк, текущий пункт под курсором и выбранное значение. При открытом меню подсказка триггера скрыта. Смена сортировки сохраняет текущий трек и ход воспроизведения.
- **Геометрия.** Меню полностью доступно на 1920×1080, 800×400 и 800×400 при 150% DPI. При ресайзе с открытым меню оно остаётся привязано к триггеру и укладывается в окно. Подпись, стрелка, галочка и контур фокуса читаемы. Геометрия клика сохраняется при hover и press.
- **Движение и контраст.** Снять начальный, промежуточный и конечный кадры. Reduced motion сразу применяет конечное состояние. Проверить компактный пилот и с обычным движением: текущие сцены стенда связывают часть компактных размеров с reduced motion. При высоком контрасте и выключенных эффектах сохраняются читаемые текст, отметка выбора и фокус.

## Команды проверки

Выполнять из `app2/`. Для нативной приёмки `libmpv-2.dll` должен лежать рядом с `capture-window.exe`. `--playlist … review` даёт основу для пилота. Проверка сортировки и высокий контраст требуют расширения существующего сценария. У текущего CLI плейлиста отдельного флага высокого контраста нет. Просмотреть фактические PNG и семантические снимки. [Сценарий плейлиста](../app2/examples/capture_window/playlist.rs) · [Сценарии Fluid Glass](../app2/examples/capture_window/studio.rs)

```powershell
cargo fmt --all -- --check
cargo clippy --locked --features capture --all-targets -- -D warnings
cargo test --locked --features capture --lib
cargo test --locked -p guise-ui --no-default-features --lib actionicon
cargo build --locked --features capture --example capture-window

& .\target\debug\examples\capture-window.exe --playlist target/acceptance/sonora-controls/playlist target/acceptance/playlist-page/fixtures/Awake.wav review
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/sonora-controls/appearance --appearance
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/sonora-controls/transport --controls
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/sonora-controls/hero-hc --collapsing-hero --high-contrast

$env:MEDIADEKA_GLASS_EFFECTS = 'off'
& .\target\debug\examples\capture-window.exe --fluid-glass target/acceptance/sonora-controls/appearance-effects-off --appearance
Remove-Item Env:MEDIADEKA_GLASS_EFFECTS
```

Артефакты пилота сохранять в `app2/target/acceptance/sonora-controls/`. На момент разбора сверены исходники, ревизии, рабочий diff и синтаксис команд. Сборка и нативные прогоны в рамках разбора не запускались.
