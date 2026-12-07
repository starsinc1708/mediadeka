---
id: quality.work-status
status: active
type: handoff
sources:
  - AGENTS.md
  - v2-docs/LEAD-PROTOCOL.md
---

# Состояние работы

`main` — `d45f7e1c` (merge PR #100, волна `wave/integration-2026-12-07b`).
Итоговый CI Windows/Linux/macOS — success, Main merge verification — success.
Локальная snapshot-сборка — `dist/snapshot-d45f7e1c`. Перед возобновлением
сверь `git log -1`, `git status --porcelain`, worktrees и карточки Linear.
История прошлых волн остаётся в Git, PR и GitHub Issues и здесь не дублируется.

## Распределение направлений

Разработка разделена на пять независимых чатов. Каждый владеет своими
worktree, target-каталогом и ветками; MAIN LEAD — единственный владелец
интеграционной ветки и итогового CI.

| Направление | Карточки | Границы |
| --- | --- | --- |
| MAIN LEAD | MusicScope, главная, ListenBrainz, MusicBrainz, рекомендации, аудиоанализ, Fluid Glass, нативная приёмка, Beta, архитектура, миграции, интеграция, CI | этот worktree и `wave/integration-*` |
| Search & Cache | TIM-57, TIM-92 и зависимости | поиск, FTS, кэш, политика инвалидации |
| Video Ecosystem | TIM-59 и зависимости | видео, TorrServer, видео-поверхности |
| Audio Engine | TIM-58 и зависимости | DSP, вывод, аудиотракт вне MusicScope-дескрипторов |
| Backup & Device Sync | TIM-107, TIM-61 и зависимости | резервное копирование, экспорт, синхронизация устройств |

Владельцы направлений не меняют `.github/workflows/`, общий реестр
`MIGRATIONS`, Cargo workspace-зависимости, `INDEX.md`, `GRAPH.md`, `SPEC.md`,
`WORK-STATUS.md` и общие контракты без согласования с LEAD. Изменение общего
контракта передаётся в связанную карточку Linear и в этот handoff.

Единственный владелец реестра миграций, Cargo-зависимостей и общих контрактов —
MAIN LEAD. Владельцы направлений присылают проверенные коммиты; LEAD принимает
их после независимого ревью, проверки зависимостей и совместимости.

Инцидент 2026-12-07: в этом worktree одновременно изменились
`v2-docs/SPEC.md`, `v2-docs/architecture/module-boundaries.md` и
`v2-docs/media/local-library.md` (направление Search & Cache, ссылка на
`local-search.md`). Изменения случайно попали в коммит `5edaf147`, затем
вынесены обратно коммитом `02950b6e`. Точное содержимое сохранено в ветке
`wip/search-docs-2026-12-07` на `5edaf147`; владелец Search & Cache должен
перенести его в свою ветку вместе с `local-search.md`. Этот worktree не
использовать для чужих правок.

## Границы волны

- Цель волны — работающий и визуально завершённый MusicScope в приложении.
- Приоритет: приёмка TIM-67/TIM-50, затем TIM-60, TIM-62, TIM-68, TIM-69,
  TIM-70, TIM-87 по зависимостям.
- Параллельно и без блокировки merge: TIM-142, TIM-84–86, TIM-56, TIM-74–76,
  TIM-133, TIM-71, TIM-73, TIM-27, TIM-31, TIM-143, TIM-176, TIM-180, TIM-64.
- Незавершённые критерии не переводятся в `Done` и не задерживают merge.
- Beta не публикуется без отдельного указания владельца.

## Принятые результаты

| Источник | Ревизия | Что принято | Граница |
| --- | --- | --- | --- |
| Предыдущая волна | `425141a2` | MusicScope 64/65, ListenBrainz, canonical identity, taste profile, стабилизация, research/UX-документы, Beta-аудит | нативная приёмка и визуальная приёмка оставались открытыми |
| TIM-62 (эта волна) | `d45f7e1c` (PR #100) | `SpaceSwitcher` в шапке медиатеки, `HomeSpace`/`HomeMode` на главной, ключи `space.*`, `HomeHeader`, обновлённые capture-сценарии, dependency fix; ревью `APPROVED`; merge выполнен | Pending, provider-агрегат, `--musicscope-ux` и полная матрица A01–A20 не закрыты |

## Реестр миграций

- `MIGRATIONS` в `app2/src/storage.rs` содержит **65** записей.
- Реализованы 63–65: `space_view`, `space_selection`, индекс журнала
  пространства (TIM-67).
- Зарезервированы и **не добавлены** в код: 66–68 — canonical identity,
  69 — personalization, 70 — audio analysis, 71 — search, 72 — video.
- Миграции этой волны не добавлялись: `HomeSpace`/`HomeMode` — сеансовое
  состояние UI, а `space_selection` и `space_view` уже покрывают ключ профиля.
- Любая новая миграция принимается только через LEAD; номера не переиспользуются,
  ранее применённые записи не изменяются.

## Статусы направлений

| Направление | Linear | Ветка / worktree | Состояние | Открытый остаток |
| --- | --- | --- | --- | --- |
| MusicScope UI | TIM-62, TIM-68 | `wave/integration-2026-12-07b` · этот worktree | Переключатель пространства в медиатеке и главной реализован; нативный capture PASS на 1920/800/800@150 | Полная матрица A01–A20, `--musicscope-ux`, Pending/static A11y, provider-агрегат |
| Главная | TIM-69/70, TIM-87 | там же | `HomeMode` Overview/Service/ForYou, сеансовое хранение, default по профилю | Интеллектуальная главная TIM-87 и полная приёмка режимов |
| MusicScope core | TIM-67 | там же | Код и миграции 64/65 влиты; переключение сохраняет очередь | Нативная приёмка переключения источника, рестарта и фильтра журнала |
| UX | TIM-50 | там же | Дизайн-контракт принят; ключи `space.*` введены | Финальная визуальная приёмка TIM-62 |
| Capabilities | TIM-60 | не начато | `SpaceCapabilities` уже вычисляется и используется в home-фильтре | Показ гейтов в меню/действиях, приёмка |
| Recommendations | TIM-142, TIM-84–86 | отдельные task-ветки | TIM-83 Done; TIM-142 In Review | Подключение к реальным подборкам и online recall |
| ListenBrainz | TIM-71 | отдельная task-ветка | In Review | Живой сервис, durable executor, UI согласия |
| MusicBrainz | TIM-73 | отдельная task-ветка | In Review; локальный слой влит | UI Ambiguous/Conflict, ReleaseTrackMbid, живой сервис |
| Audio | TIM-56, TIM-74–76, TIM-133 | отдельная task-ветка | TIM-44 Done как исследование | Benchmark на реальном корпусе, дескрипторы |
| Stabilization | TIM-27, TIM-31, TIM-143 | отдельная task-ветка | In Review | Нативные сценарии N01–N16 |
| Beta | TIM-176, TIM-180, TIM-64, TIM-52, TIM-66, TIM-126 | отдельная task-ветка | TIM-66 заблокирован TIM-176/180 | Упаковка, runtime, release notes, кандидат |

## Выполненные проверки

Ревизия — рабочее дерево от `425141a2`. `CARGO_TARGET_DIR` —
`C:\git\mediadeka-open\app2\target`, Rust 1.100.0, feature `capture`,
Windows x64.

| Проверка | Команда | Результат |
| --- | --- | --- |
| Форматирование | `cargo fmt --all --check` | pass |
| Clippy | `cargo clippy --all-targets --locked --features capture -- -D warnings` | pass |
| Home | `cargo test --locked --features capture --lib ui::home` | 8 passed |
| Collections | `cargo test --locked --features capture --lib ui::music::collections` | 33 passed, 1 ignored |
| Workspace | `cargo test --locked --features capture --lib ui::workspace` | 22 passed, 5 ignored |
| Библиотечные тесты | `cargo test --locked --features capture --lib` | **1009 passed, 164 ignored** |
| Xtask | `cargo test --locked -p xtask` | 4 passed |
| Capture-бинарник | `cargo build --locked --features capture --example capture-window` | pass |
| Нативный сценарий | `capture-window --home ... combined-1920` | PARTIAL: кадры 1920/800/800@150 и A11y; provenance `binaryNotOlderThanCommit=false` |
| Нативный сценарий | `capture-window --library-stage4 ... wide` | PASS: 1920×1080 и 800×400, 5 источников |
| Нативный сценарий | `capture-window --shell ... --guest-routes-only` | PASS: меню пространства закрывается Escape, 1920 и 800 |
| Полный CI | PR [#100](https://github.com/starsinc1708/mediadeka/pull/100) | success: Windows `check` 11m40s, Linux `linux-x64` 14m30s, macOS `macos-arm64` 22m46s (повтор после ETIMEDOUT на upload-artifact) |
| Main verify | `Main merge verification` `d45f7e1c` | success |
| Snapshot | `scripts/Build-Release.ps1 -RequireClean` | `dist/snapshot-d45f7e1c`, Windows x64 release |
| Docs/comments | `cargo xtask quality --docs --comments --architecture --legacy --gui --security` | pass |
| Diff hygiene | `git diff --check` | pass |

Коммиты волны: `e691713e` (переключатель и режимы), `cdd3d2a1` (тесты
режимов), `6b6ba27f` (serde_json), `3f4b50cf` (handoff), `5edaf147`
(исправления ревью), `f4d51e11` (provenance-запись). Независимое ревью
`e691713e` вернуло `CHANGES_REQUESTED`; исправления отправлены на повторное
ревью `5edaf147`. До нового вердикта критерии не объявляются принятыми.

Нативные кадры: `app2\target\acceptance\wave-2026-12-07b\combined\`. Сценарий
подтверждает закрытый и открытый переключатель, выбор профиля Jellyfin,
сохранение фокуса и возврат на `All`; полная матрица MusicScope остаётся
`NOT VERIFIED`.

## Замечания независимого ревью

Первое ревью `e691713e` — `CHANGES_REQUESTED` (B1–B6). Исправления в
`5edaf147`: активный профиль сохраняется, `All` считает общий итог, `Обзор` —
кнопка вне `TabList`, счётчик остаётся в доступном имени, namespace
`library-space-*`, скрипты и capture переведены на `home-space-*`.
Повторное ревью `5edaf147` потребовало закрыть меню Escape в `shell/guest.rs`;
исправление и финальное подтверждение — `bafc1333`, вердикт `APPROVED`.
PR — [#100](https://github.com/starsinc1708/mediadeka/pull/100). Известные
остатки:

- `Select` не поддерживает `Home`/`End`, `Alt+↓` и буквенный поиск из
  контракта TIM-62; Pending для синхронной смены пространства не реализован.
- Provider-агрегат остаётся видом и не имеет отдельного ключа; переключатель
  выбирает профиль, поэтому два профиля одной площадки различаются только в
  меню и неразличимы в строке трека.
- `space.scope`, `space.open-all`, `space.open-profile`, `space.add-folder`,
  `space.open-settings`, `space.empty.spotify`, `space.empty.yandex`,
  `space.unavailable.provider`, `space.service-unknown` добавлены, но ещё не
  используются в UI.
- `home-*` source chip ряд заменён dropdown; `check-welcome.ps1`,
  `shell/guest.rs`, `catalog_ux.rs` и `check-gui-audit-routes.ps1` переведены на
  `home-space-*`, но нативный прогон `check-welcome.ps1` с реальными аккаунтами
  не выполнялся — результат остаётся `NOT VERIFIED`.
- Единственный проверенный capture-сценарий — `--home combined` и
  `--library-stage4`; отдельный `--musicscope-ux` не создан.

## Linear

В окружении этой сессии нет доступного Linear MCP/CLI и `LINEAR_API_KEY`,
поэтому карточки не обновлялись автоматически. Ожидают синхронизации:

- TIM-62: `In Progress` → результат `SpaceSwitcher`/`HomeMode`/`space.*`,
  коммит и пакет capture-артефактов; остаток — Pending/static A11y и
  `--musicscope-ux`.
- TIM-68: переключатель пространства в шапке медиатеки; остаток — полная
  приёмка меню и нескольких профилей.
- TIM-69/70: режимы главной и сеансовое состояние; остаток — приёмка режимов и
  сервисной главной на реальном профиле.
- TIM-50: дизайн-контракт закрыт, финальная визуальная приёмка остаётся в
  TIM-62.
- TIM-67: нативная приёмка переключения источника и рестарта остаётся
  `NOT VERIFIED` до отдельного прогона.

## Search & Cache

| Поле | Значение |
| --- | --- |
| Linear | TIM-57, TIM-92; далее TIM-78, TIM-79, TIM-156, TIM-141 |
| Ветка | `task/TIM-57-92-search-cache` |
| Worktree | `C:\git\mediadeka-search` |
| База | `425141a2` |
| Спецификации | [поиск](media/local-search.md), [кэши](cache/architecture.md), [база](persistence/database.md) |
| Skills | `mediadeka-issue-workflow`, `mediadeka-docs-sync`, `mediadeka-rust`, `mediadeka-quality-review` |

Сделано: единый `SearchScope`/`SearchQuery` с NFKC, диакритикой,
`ё → е`, транслитерацией, префиксами и каноническим ключом кэша; локальный
поиск использует варианты запроса, подготовленный FTS5 и ограниченный
fuzzy-fallback; поиск каталога получил негативный кэш; `storage::cache`
считает категории диска и различает оригинал, загрузку, аудиокэш и метаданные.

Миграция 71 подготовлена в `storage/local_search.rs`, но **не добавлена** в
`MIGRATIONS`: сначала 66–70 должны занять свои позиции append-only массива.
После их появления достаточно добавить одну запись в конец. Основной LEAD
должен подтвердить владельца 71 (`media.local-search`) и порядок 66–70.

Коммиты: `7745db80` (контракт, код, документы), `daf89b7d` (fuzzy-тест и
замер 100 000 путей), `449b28aa` (исправления ревью). Проверки:
`cargo fmt --all --check`, clippy
`--all-targets --features capture -D warnings`, `cargo xtask quality --docs
--comments` (87 документов), целевые тесты `model::search`,
`storage::local_search`, `storage::cache`, `music::search_cache`,
`music::library`, `storage::playlists`. Полный `--lib`: 1013 passed,
165 ignored. Синтетическая медиатека 100 000 путей в debug: листинг 305 мс,
поиск двух слов через `instr` 902 мс; release/FTS5 — NOT VERIFIED.
Независимое ревью: `7745db80` — CHANGES_REQUESTED, `449b28aa` — APPROVED;
последующие неблокирующие уточнения внесены отдельным коммитом.

Linear синхронизирован: TIM-57 и TIM-92 переведены в `In Review`, назначены
Timofey Vasiliev, комментарии содержат коммиты, проверки, ревью и блокер
миграции 71. TIM-78, TIM-79, TIM-156 и TIM-141 получили контекст о готовом
контракте, storage-API и baseline 100 000 путей.

Остаток: живой поиск площадок, замер 100 000 путей, `Ctrl+K` (TIM-79),
экран хранения и офлайн-фильтр (TIM-156), benchmark TIM-141.

## Следующие задачи

1. Создать `--musicscope-ux` и закрыть матрицу A01–A20.
2. Довести Pending/static/keyboard-контракт `SpaceSwitcher`.
3. TIM-60: показать `SpaceCapabilities` в меню и действиях.
4. TIM-87 после TIM-84–86; затем TIM-56/TIM-74–76.
5. Принять коммиты Search & Cache, Video, Audio Engine, Backup & Sync после
   независимого ревью.
6. Итоговый Windows/Linux/macOS CI — один раз после консолидации объёма.
7. После merge — локальная Windows x64 Release Snapshot-сборка с runtime-
   библиотеками, без публикации GitHub Release.

## Release Snapshot

Локальная сборка: `dist/snapshot-d45f7e1c`.

| Файл | SHA-256 |
| --- | --- |
| `Mediadeka-0.2.1-preview-windows-x64.zip` | `24d1d1d35dc10d4d5bb0c35e679cf37986bb2ba3fdfce5666100866f77446d88` |
| `.../mediadeka.exe` | `eb9be5ce4917dbd442c333e561036d09308d26701347b03a6370199acc9c62f5` |
| `.../vcruntime140.dll` | `d1f4225df2cd877dbf130d5668a021dce3f94118455ff5ec952061c30afc9ce7` |
| `.../vcruntime140_1.dll` | `a7146c08f89fe5b04541ab507cdb59ff7b44534d4ba3c668a426c6450a03434e` |

В ZIP входят `mediadeka.exe`, `libmpv-2.dll`, `vcruntime140.dll`,
`vcruntime140_1.dll`, лицензии и `build-info.json`. GitHub Release не
создавался, Beta не публиковалась.

## Backup & Sync (TIM-107, TIM-61)

- Ветка `task/TIM-107-profile-backup`, worktree `C:\git\mediadeka-tim107`,
  база `425141a2`, итоговый SHA после исправлений ревью — коммит с этой
  записью; кодовые коммиты `91a45812`, `28f90b14`, `ddfadced`, ADR —
  `829bc19c`.
- TIM-107: `app2/src/storage/backup.rs`, спецификация
  `persistence/profile-backup.md`; экспорт, preview, merge/replace,
  переназначение id плейлистов в закреплениях/истории/маршруте, typed
  validation, безопасные пути, canonical digest, атомарная запись, CLI.
- TIM-61/140: `decisions/ADR-017-device-sync.md` (proposed); нужны
  подтверждение MAIN LEAD, диапазон миграций 73–79 и решения по target/LAN.
- Проверки: `cargo test --features capture --lib` — 1020 passed, 164 ignored;
  `cargo clippy --all-targets --locked --features capture -- -D warnings`;
  `cargo xtask quality --docs --comments --architecture`; CLI E2E merge на
  изолированных профилях (pins/history/route переназначены).
- Остаток: GUI-страница настроек поверх готового API; независимое ревью
  исправленного diff; TIM-102/103/123/163 не начаты до подтверждения ADR.

## Очистка после merge

`wave/integration-2026-12-07b` слита в `main` и может быть удалена.
`wip/search-docs-2026-12-07` сохраняется для владельца Search & Cache.
Сохранять `wip/backup-2026-12-04`, stash-записи, `refs/backup/stash-0…8`,
`flac/` и пользовательские данные. Beta автоматически не публиковать.
