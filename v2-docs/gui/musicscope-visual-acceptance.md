---
id: gui.musicscope-visual-acceptance
status: proposed
type: acceptance-plan
sources:
  - v2-docs/gui/musicscope-ux.md
  - v2-docs/quality/visual-matrix.md
  - v2-docs/quality/artifact-provenance.md
  - app2/examples/capture_window.rs
  - app2/examples/capture_window/home.rs
  - app2/examples/capture_window/home/shelf_motion.rs
  - app2/examples/capture_window/shell.rs
  - app2/examples/capture_window/liked.rs
  - app2/examples/capture_window/music.rs
  - app2/src/ui/home/sources.rs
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
- Новый интерфейс `SpaceSwitcher` / `HomeMode` ещё не реализован. Для него
  сценарий `--musicscope-ux` **NOT IMPLEMENTED**, а все клетки — `NOT VERIFIED`.
- Существующие сценарии `--home`, `--shell`, `--library-stage4`,
  `--music-pages` подтверждают только текущую реализацию и опорную геометрию.
  Они не превращают предлагаемый макет в `PASS`.
- Каталог `app2/target/acceptance/` в Git не входит; пути ниже — локальные
  артефакты машины приёмки.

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
| B03 | Полка и клавиатура, 800 × 400 | `--home ... shelf-motion` | PASS | Текущие карточки, 5 колонок, клавиатурный переход, reduced motion. |
| B04 | Полка и клавиатура, 800 × 400 @ 150 % | `--home ... shelf-motion` | PASS | Физический кадр 1200 × 600, DIP-геометрия не дробится, текст не обрезан. |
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
- `guest-source-menu-a11y.json` фиксирует текущую семантику: триггер `Button`
  с `expanded`, панель `TabList`, строки `Tab` с `selected`. Новый переключатель
  должен переиспользовать эту семантику.

## Матрица приёмки нового UX

Каждая строка требует PNG и парный JSON из одного прогона. Пока сценарий
`--musicscope-ux` не реализован, все строки — `NOT VERIFIED`.

| ID | Сценарий | Окно / DPI | Обязательные файлы | Проверка |
| --- | --- | --- | --- | --- |
| A01 | All, `Обзор` | 1920×1080, 800×400, 800×400@150 | `all-overview-<size>.png` + `-a11y.json` | Заголовок, `Пространство · Все`, tabs, карточки, отсутствие My Wave |
| A02 | All, `Треки` / `Альбомы` | те же | `all-tracks-<size>.png`, `all-albums-<size>.png` + A11y | Сетка 8/4, строки 42/36, колонки не наложены |
| A03 | Spotify, `Обзор` | те же | `spotify-overview-<size>.png` + A11y | Знак, профиль в переключателе, счётчик, My Wave disabled/нет |
| A04 | Spotify, `Моя волна` | 1920, 800 | `spotify-wave-<size>.png` + A11y | Вкладка, кнопка запуска, отсутствие автозапуска |
| A05 | Яндекс Музыка, `Обзор` и `Моя волна` | те же | `yandex-overview-<size>.png`, `yandex-wave-<size>.png` + A11y | Профиль, волна, «Антислоп» не меняет чужие источники |
| A06 | Local, `Обзор` и `Треки` | те же | `local-overview-<size>.png`, `local-tracks-<size>.png` + A11y | Нет credentials/My Wave; локальные действия |
| A07 | Переключатель closed/open/focus | 1920, 800, 800@150 | `switcher-closed.png`, `switcher-open.png`, `switcher-focus.png` + A11y | Размеры 32/224/34, `expanded`, `selected`, фокус, возврат Esc |
| A08 | Переключатель disabled | 800, 800@150 | `switcher-disabled.png` + A11y | opacity, отсутствие Tab-остановки, причина в описании |
| A09 | Режим `Обзор` → `Главная сервиса` | 1920, 800 | `mode-overview.png`, `mode-service.png` + JSON | Смена контента, фокус на триггере, плеер не пересоздан |
| A10 | `Для вас` доступен / disabled | 1920, 800 | `mode-for-you.png`, `mode-for-you-disabled.png` + A11y | Персональные карточки, причина disabled, отсутствие ложного микса |
| A11 | Loading / Partial / Unavailable | 1920, 800 | `state-loading.png`, `state-partial.png`, `state-unavailable.png` + A11y | Тексты, действия, live-регион, loaded rows не исчезают |
| A12 | Empty / Error / Stale | 1920, 800 | `state-empty.png`, `state-error.png`, `state-stale.png` + A11y | Разные роли/иконки, Retry, время, отсутствие сдвига строк |
| A13 | 800 × 400 overflow | 800 | `compact-selection.png`, `compact-filters.png`, `compact-playlists.png` + JSON | Не более 2 строк действий, меню поверх, нет наложения на плеер |
| A14 | 150 % DPI | 800×400@150 | `compact-150.png`, `switcher-150.png` + A11y | DIP не дробятся, 36 DIP строки = 54 px, текст не обрезан |
| A15 | High contrast / reduced motion | 1920, 800@150 | `contrast.png`, `reduced.png` + A11y | Непрозрачные токены, статичный skeleton, фокус видим |

`800×400@150` означает окно 800 × 400 DIP с `dpi = 144`; физический кадр —
1200 × 600. Для 1920 × 1080 физический кадр совпадает с DIP при 96 DPI.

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
6. На 800 × 400 проверить отсутствие горизонтального скролла, наложения меню
   на плеер и скрытых действий; на 150 % — целостность DIB-текста.
7. Сохранить `report.json` с окном, DPI, геометрией шапки, меню и строк.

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
- В A11y есть ожидаемые роли, `expanded`, `selected`, фокус и live-регион.
- В отчёте нет пересечения панели действий с строками и плеером.
- На 800 × 400 нет горизонтального скролла и скрытых без замены команд.
- На 150 % DPI текст не обрезан, а размеры в DIP совпадают с 96 DPI.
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
