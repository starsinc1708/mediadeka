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

## Текущее направление TIM-67

- Ветка `feat/TIM-67-space-state`, worktree `C:\git\wt-TIM-67`, база
  `ba0c31f3`. Реализованы `SpaceSupport`, `SpaceCapabilities`,
  `ActiveSession::scope`/`space_capabilities`, ключ `SpaceKind`/`SpaceKey`,
  таблица `space_view` (миграция 63), `LocalChange::SpaceView`, сохранение и
  восстановление вида медиатеки по источнику и вкладке, отбрасывание
  устаревшего асинхронного ответа.
- Проверки: `cargo fmt --all -- --check`, clippy с
  `capture,embedded-dxbc`, `cargo test --locked --features
  capture,embedded-dxbc --lib` (919 passed, 164 ignored), `cargo test
  --locked -p xtask` (4 passed), `cargo xtask quality --docs --comments`,
  `git diff --check`.
- Остаток: нативная приёмка переключения пространства в окне, очистка
  `space_view` при отключении профиля, фильтр журнала по пространству и
  восстановление последнего выбранного источника после перезапуска.
- Target `D:\wt-TIM-67-target`; основное дерево `C:\git\mediadeka-open` не
  изменялось.

## Текущее состояние репозитория

- `main` совпадает с `origin/main` (`ba0c31f3`); рабочее дерево чистое.
- Постоянный target — `app2/target`. Для активных направлений используются
  отдельные worktrees и `CARGO_TARGET_DIR` по правилам изоляции.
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

- TIM-67 «MusicScope и независимое состояние пространства». База `ba0c31f3`,
  ветка `feat/TIM-67-space-state`, worktree `C:\git\wt-TIM-67`, target
  `D:\wt-TIM-67-target`. Контракт — [musicscope](media/musicscope.md) и
  [ADR-013](decisions/ADR-013-musicscope-scope.md). Результат и остаток
  фиксируются после проверки.
- Стабилизация транспорта: GitHub #93, PR #94, ветка
  `fix/transient-network-retry`. Повтор транзиентных сетевых ошибок для
  идемпотентных запросов; запись обнаружена при аудите stash@{3}.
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

По графу Linear после TIM-51 разблокированы TIM-63, TIM-64, TIM-107, TIM-125;
TIM-56 — после TIM-44. Перед стартом сверить статусы, зависимости и критерии в
Linear. Открытые направления #30/#31/#27/#28 сверять по их карточкам и не
закрывать по факту очистки репозитория.
