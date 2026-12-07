---
id: quality.work-status
status: active
type: handoff
sources:
  - AGENTS.md
  - v2-docs/LEAD-PROTOCOL.md
---

# Состояние работы

Актуальная ветка — `main`. Перед возобновлением сверь `git log -1`,
`git status --porcelain` и карточки Linear. История прошлых волн остаётся в Git,
PR и GitHub Issues и здесь не дублируется.

## Завершённые направления

- Контракты, исследования и инфраструктура: TIM-40–TIM-43, TIM-51,
  TIM-53–TIM-55, TIM-65, TIM-132, TIM-173. PR #76–#85, #88, #90.
- Визуальная матрица #27/#28 — PR #72. Бюджеты сборки и производительности
  #30/#31 — PR #71.
- #68: подтверждённый append и частичный успех площадочного плейлиста — PR #70;
  GitHub #68 закрыт.
- TIM-26 / GitHub #75: изоляция локального состояния между сценами
  `--library-stage4` — PR #87.
- #64: полезные изменения PR #73 интегрированы через PR #91
  (merge `ecc3a1c9cee1e9180c7a0dfcd09e19e82fa8480e`). Вошли нативная приёмка,
  массовые лайки и частичный успех, три режима мини-плеера, закрепление и
  восстановление геометрии, индикатор синхронизации и исправление ложного
  подтверждения лайка. GitHub #64 остаётся открытым до внешней приёмки площадок.
- Устаревшие локальные и удалённые ветки завершённых работ удалены после
  проверки эквивалентности. PR #73 закрыт как заменённый PR #91.
- TIM-50: UX-контракт MusicScope и умной главной — PR #97, документ
  `v2-docs/gui/musicscope-ux.md` в `main`. Статус `proposed`; профильное
  визуальное ревью и скриншоты остаются открытыми.

## Текущее состояние репозитория

- `main` на базе `eb3cfe4f`; ветка TIM-73 `task/TIM-73-canonical-identity`
  создана от этого SHA. Рабочее дерево содержит изменения TIM-73.
- Постоянный target — `app2/target`. Временные worktrees и target-каталоги
  завершённых направлений удалены; зарегистрирован только основной worktree.
- Приёмка #64 на итоговом `main`: `app2/target/acceptance/final-main-library-stage4`,
  `final-main-sync` и `final-main-player`. `capture-window.exe` собран из
  `ecc3a1c9`, SHA-256
  `1522487D3A750B58E5D64DAA45A9036C3CF9390C3BBF5E86521C78092109F3D9`.
  `--library-stage4 wide` проходит обе сцены, включая 800×400; `--player`
  подтверждает три режима, 100/150 % DPI, закрепление и перезапуск.
- `cargo fmt --check`, clippy, lib-тесты, `xtask`-тесты и полный
  `cargo xtask quality` проходят; CI Windows, Linux и macOS зелёный на
  интеграционной ревизии.

## Активные направления

- TIM-67 «MusicScope и независимое состояние пространства» — PR #96 слит
  (`4b3c50b2`), независимое ревью APPROVED. Реализованы `SpaceSupport`,
  `SpaceCapabilities`, `ActiveSession::scope`/`space_capabilities`,
  `SpaceKind`/`SpaceKey`, таблица `space_view` (миграция 63),
  `LocalChange::SpaceView`, сохранение и восстановление вида медиатеки по
  источнику и вкладке, отбрасывание устаревшего ответа, readiness в истории и
  очистка при отключении профиля. Текущий трек, очередь и закрепления не
  сбрасываются. Контракт — [musicscope](media/musicscope.md) и
  [ADR-013](decisions/ADR-013-musicscope-scope.md). Проверки: fmt, clippy,
  lib-тесты (924 passed, 164 ignored), xtask tests, docs/comments (66
  документов), `git diff --check`, нативный `--library-stage4 wide` (обе
  сцены). Карточка в `In Review`: остаются оконная приёмка переключения
  пространства, фильтр журнала по пространству и восстановление последнего
  выбранного источника после перезапуска.
- TIM-73 «Каноническая идентичность MBID/ISRC» — ветка
  `task/TIM-73-canonical-identity`, worktree
  `C:\Users\starsinc\.local\share\opencode\worktree\b9e958\wave-musicbrainz`,
  база `eb3cfe4f`. Аудит подтвердил: `CatalogId`/`catalog_binding`/
  `catalog_entity` — действующая каноническая модель; `identity_*` таблиц нет,
  `MIGRATIONS` содержит 63 записи. Локально без сети реализованы
  `app2/src/music/identity.rs` (claims/provenance/confidence/state,
  `RecordingIdentity`, `ReleaseIdentity`, нормализация MBID/ISRC/UPC поверх
  `valid_mbid`/`isrc`/`barcode`, маркеры версий, матчер, извлечение claims из
  `MusicPage`/`PlaylistTrack`), 18 fixture-пар и unit-тесты. Миграции 64–66
  зафиксированы как proposal в ADR-014 и `database.md`, в `storage.rs` не
  добавлены. Живые запросы MusicBrainz — NOT VERIFIED, действие владельца в
  [USER-ACTIONS](USER-ACTIONS.md#живая-проверка-musicbrainz). Проверки:
  targeted `cargo test --lib --features capture,embedded-dxbc music::identity`
  (8 passed), `cargo fmt --all -- --check`, `cargo xtask quality
  --docs --comments`; полный CI и независимое ревью не выполнялись.
- Стабилизация транспорта: GitHub #93 и PR #94 слиты (`277f599b`). Повтор
  транзиентных сетевых ошибок для идемпотентных запросов; запись обнаружена
  при аудите stash@{3}.
- Linear доступен: workspace `timofey-argus`, 11 проектов Mediadeka; TIM-28
  обновлён результатами PR #91 без закрытия внешних критериев.

## Резервные данные

Аудит девяти stash-записей и `wip/backup-2026-12-04` выполнен без применения,
восстановления и удаления: [аудит](quality/backup-audit-2026-12-07.md).
Защищённая ветка и stash-записи сохраняются до решения владельца.

## Остаточные критерии и блокеры

- #64: живые операции Spotify/Yandex/YouTube (append и лайки) не подтверждены;
  автоматизированный стенд покрывает Jellyfin. См. [USER-ACTIONS](USER-ACTIONS.md).
- Не подтверждено: перенос окна между мониторами с разным DPI,
  `--native-fullscreen` на 801×401, полные PowerShell-сценарии UI Automation,
  физический D3D11 device loss.
- `wip/backup-2026-12-04` — единственная защищённая резервная ветка с локальной
  аудио/UI-работой; удаление только по решению владельца.
- Stash-записи от 2026-12-02…04 сохранены. Аудит и классификация:
  [quality/backup-audit-2026-12-07.md](quality/backup-audit-2026-12-07.md).

## Следующие задачи

Приоритетные продуктовые направления: TIM-71/TIM-72 ListenBrainz,
TIM-73 MusicBrainz, TIM-83 Taste Profile, TIM-142 рекомендации,
TIM-44/TIM-133 аудиоанализ. Параллельно доступны TIM-45, TIM-46, TIM-47,
TIM-48, TIM-49 и стабилизация TIM-29/TIM-30/TIM-31/TIM-32.
По графу Linear после TIM-51 разблокированы TIM-63, TIM-64, TIM-107, TIM-125;
TIM-56 — после TIM-44. Перед стартом сверить статусы, зависимости и критерии в
Linear. Открытые направления #30/#31/#27/#28 сверять по их карточкам и не
закрывать по факту очистки репозитория.
