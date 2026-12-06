---
id: quality.work-status
status: active
type: handoff
sources:
  - AGENTS.md
  - v2-docs/LEAD-PROTOCOL.md
---

# Состояние работы

Передача контекста по активным направлениям. Актуальные задачи, приоритеты и
зависимости выбираются в Linear. При возобновлении сверь записи с Git и
связанными карточками, PR и CI.

## TIM-51 — изоляция worktree, target и provenance

- Дата 2026-12-06. База `1276123f22e48bb101a27d1e1ef4d2c2e212ff1b`,
  затем `origin/main` `842d9c52` слит в ветку. Ветка `infra/TIM-51-provenance`,
  worktree `C:\git\wt-TIM-51`, target `C:\git\wt-TIM-51\app2\target`.
  [PR #77](https://github.com/starsinc1708/mediadeka/pull/77). Linear: назначена,
  In Review. `blockedBy` нет; карточка блокирует TIM-65, TIM-63, TIM-64,
  TIM-107, TIM-125.
- Добавлены воспроизводимый сценарий `scripts/Get-BinaryProvenance.ps1` и
  контракт `v2-docs/quality/artifact-provenance.md`; ссылки в INDEX, GRAPH и
  AGENTS, `quality.agent-orchestration` зависит от нового документа.
- Проверки на коммите `5116d5c2`: `cargo xtask quality --docs` — 51 документ,
  граф согласован; `--comments` — новых комментариев нет; `cargo clean -p
  xtask` и повторная сборка прошли. После слияния `842d9c52` — 52 документа,
  граф согласован, `--comments` пройден.
- Факты provenance: бинарь `app2\target\debug\xtask.exe`, 1 931 776 байт,
  записан `2026-12-06T13:28:13.4411289Z`, SHA-256
  `7020C39DAB6AF2CABFB15570472722529D3FF78E8E51CE5F1FA83617EF5932C7`, дерево
  чистое. JSON: `app2\target\acceptance\artifact-provenance.json`.
- Пересборка из того же исходника дала другой SHA-256: бинарь не
  бит-воспроизводим между сборками. Значение идентифицирует файл, а не
  повторяемую сборку.
- Остаток: независимое ревью финальной ревизии, статус CI, интеграция PR #77,
  затем перевод в Done и разблокировка TIM-65. Следующий шаг — вердикт
  ревьюера и merge.

## TIM-65 — регламент и проверка очереди Linear

- Дата 2026-12-06. База `8e9b9851677932a83ddedb8a36714867f01e8092`.
- Ветка `docs/TIM-65-linear-workflow`, worktree
  `C:\git\wt-TIM-65-linear-workflow`, текущий SHA — `git rev-parse HEAD`
  в этой ветке. Target проверок — `app2/target` этого worktree.
- Изучены AGENTS, прежний регламент из базы, INDEX, GRAPH, DIRECTIVE,
  SPEC, Quality Gates и проектные Skills. Перенесены правила координации
  и сохранён узел `quality.agent-orchestration`. Приложение не собирается
  для этой правки. Флаги и бинарь пользовательской приёмки неприменимы.
- На подготовленном diff прошли `cargo xtask quality --docs` (50 документов)
  и `cargo xtask quality --comments`. Проверки выполнены в target этого worktree.
- Harness подтвердил workspace, 11 проектов, 147 карточек, статусы и метки.
  У 21 свободной карточки `Todo` с `ready-for-agent` прочитаны роли,
  этапы и связи. У TIM-65 сохраняется зависимость от TIM-51.
- Для проверки распределения выбраны два независимых исследования без
  `blockedBy`. TIM-40 — Technology Researcher по навигации и возможностям
  музыкальных источников, результат — матрица провайдеров и решение о
  переиспользовании. TIM-47 — отдельный Technology Researcher по видеокаталогу,
  источникам и границе с аудио-видеотрактом, результат — матрица и модели
  каталога. Для обоих применим mediadeka-docs-sync. При назначении выдать
  каждому свой worktree от подтверждённого `main`, ограничить запись
  спецификациями его подсистемы и передать выводы независимому ревьюеру.
  Это проверка выбора и планирования. Карточки не назначались.
- [PR #76](https://github.com/starsinc1708/mediadeka/pull/76) появился в
  связанных ресурсах TIM-65. Статус Backlog сохранился после создания PR.
  Прямой GraphQL из локального Harness и проверка переходов на готовой задаче
  указаны в [USER-ACTIONS](USER-ACTIONS.md#локальный-доступ-агентов-к-linear).
- Для возобновления сверь SHA ветки или PR по TIM-65, результаты docs/comments,
  независимое ревью и CI. После интеграции сверь ссылки на регламент в трёх
  управляющих документах Linear и затронутых карточках, затем проверь
  фактическое состояние `origin/main`.

## Параллельные работы на момент снимка

- [GitHub #64](https://github.com/starsinc1708/mediadeka/issues/64) — открытый
  [PR #73](https://github.com/starsinc1708/mediadeka/pull/73), ветка для PR
  `feat/64-accept-final`. Остаток внешней приёмки в [USER-ACTIONS](USER-ACTIONS.md).
- [PR #72](https://github.com/starsinc1708/mediadeka/pull/72) — визуальная
  матрица для #27/#28. Замеры сборки #31 интегрированы через
  [PR #71](https://github.com/starsinc1708/mediadeka/pull/71). Перед
  возобновлением сверить оставшиеся критерии #30/#31 по их карточкам.

## Приёмка #68 — массовое добавление в площадочный плейлист

Исправление интегрировано через [PR #70](https://github.com/starsinc1708/mediadeka/pull/70), `adb53237`. GitHub #68 закрыт.

Первопричина: `providers/playlist_edit.rs::append` для Jellyfin вызывал `transport::request`, который при `http_status_as_error(false)` возвращает `Ok` и на `500`. Статус не проверялся, поэтому отказ считался успехом.

Правило учёта: успех — только HTTP 2xx подтверждённой записи. `append_selected` считает подтверждённые записи и продолжает после отказа. Перед записью читается текущий состав плейлиста, уже присутствующие треки пропускаются, поэтому повтор не создаёт дублей.

Проверки:

- [x] `cargo test --locked --features capture --lib jellyfin_append_reports_a_server_error` — `500` на append даёт `Err`.
- [x] `cargo xtask quality --docs`, `--comments`.
- [x] Стенд `--library-stage4 ... wide`, сцена 1920×1080: «1 из 2 · ошибка: Jellyfin вернул HTTP 500», два разных append, статус плеера совпал с сообщением.
- [x] Повтор добавляет только недостающую запись; полный повтор не отправляет запросов; в плейлисте две записи без дублей.

Свидетельство: `C:\git\wt-64-accept\app2\target\acceptance\issue68-mass-remote-final\1920x1080\mass-remote\mass-remote.json`; коммит `36332fca`, бинарь `417F4562…B37CB`, дерево чистое.

Известное ограничение: сцена 800×400 завершается ошибкой `filters::check` на шаге записи в локальный плейлист («Не загрузился локальный файл…», `tracks=3`). Причина относится к активации фильтра источника в компактной шапке, а не к #68; это остаток приёмки #64. Сцена 1920×1080 доходит до `mass-remote` и проходит все проверки.

## Артефакты прогона #68

- Приёмка #64: `C:\git\wt-64-accept` (`feat/64-accept`, `36332fca`), стенд `app2/examples/capture_window/stand.rs`.
- Главное дерево: `C:\git\mediadeka-open`, target `app2/target`.
- Сборки worktrees: `C:\git\wt-29\app2\target`, `C:\git\wt-64-accept\app2\target`, `C:\git\wt-65\app2\target`, `C:\git\wt-66\app2\target`.
- Бинарь приёмки #68: `C:\git\wt-64-accept\app2\target\debug\examples\capture-window.exe`, SHA-256 `417F4562539101026C65B4C88FBF4787586CB33522CE1832FB7604C2A26B37CB`.
- Runtime-зависимость: `libmpv-2.dll` скопирован в `target\debug\examples` этого worktree; без него локальное воспроизведение в сценарии не стартует.

## Не подтверждено

- Перенос окна между мониторами с разным DPI.
- `--native-fullscreen` на 801×401.
- Полные PowerShell-сценарии UI Automation.
- Живые операции с площадочными аккаунтами.
- Физический D3D11 device loss.

Эти пункты не закрывать без отдельного прогона или явной передачи в связанную задачу.
