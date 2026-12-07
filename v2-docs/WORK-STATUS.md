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

- `main` совпадает с `origin/main` (`4b3c50b2`); рабочее дерево чистое.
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

- TIM-71/TIM-72 ListenBrainz — ветка `task/TIM-71-72-listenbrainz`, worktree
  `.../wave-listenbrainz`, база `eb3cfe4f`. Реализованы локально: общий
  `integrations::listenbrainz::Client` (auth, submit, import, latest-import,
  history lookup, playing-now, listen-count, stats, CF, lb-radio, feedback)
  с явным `User-Agent`, типизированными ошибками и loopback-тестами; контракт
  `media.personalization` и модель `Outbox` (dedupe, consent, backoff,
  blocked/unblock, лимит 10 000) в `integrations::personalization`; проект SQL
  миграции 67 проверен на in-memory SQLite. `Preferences` получил
  `lastfm`/`listenbrainz: Consent` с legacy-переносом только в `scrobble`.
  Изменены `app2/src/integrations.rs`,
  `app2/src/integrations/scrobble/listenbrainz.rs`, новые
  `app2/src/integrations/listenbrainz.rs` и `personalization.rs`, а также
  `v2-docs/integrations/listenbrainz.md`, `v2-docs/media/personalization.md`,
  `v2-docs/persistence/database.md`. Проверки: `cargo fmt --check`, целевые
  lib-тесты personalization (8), listenbrainz (10), scrobble (5),
  integrations (2, 1 ignored), `cargo xtask quality --docs --comments`.
  Открыто: миграция 67 в `storage.rs` и исполнитель очереди (нужно отдельное
  согласование с `media.personalization`), UI согласия, кэш/TTL, подключение
  чтений к рекомендациям и MusicScope, живой профиль ListenBrainz (внешний
  блокер). `TIM-71`/`TIM-72` не закрывать.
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
