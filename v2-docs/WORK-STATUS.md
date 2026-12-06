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

- Дата 2026-12-06. Владелец — LEAD (Timofey Vasiliev), роль Lead. Linear
  [TIM-51](https://linear.app/timofey-argus/issue/TIM-51/standartizirovat-izolyaciyu-worktree-target-i-peredachu-konteksta),
  отдельного GitHub Issue нет, технический результат —
  [PR #77](https://github.com/starsinc1708/mediadeka/pull/77). Статус In Review;
  `blockedBy` нет; карточка блокирует TIM-65, TIM-63, TIM-64, TIM-107, TIM-125.
- База `1276123f22e48bb101a27d1e1ef4d2c2e212ff1b`, затем `origin/main`
  `842d9c52` слит в ветку. Ветка `infra/TIM-51-provenance`, worktree
  `C:\git\wt-TIM-51`, target `C:\git\wt-TIM-51\app2\target`, профиль `dev`,
  feature flags не задавались.
- Текущий SHA — HEAD ветки PR #77. Ревизия исправлений второго ревью —
  `3e9a37e20f59e294cbf687c050057d631c7d26e8`; предыдущие проверяемые ревизии —
  `daa8710c6233f203fb075e7359d4e725bb9c7ab0` (скрипт и документ) и
  `de08cdf2c2ee1de7858cb0d15e85bd370b13cde1` (handoff). Ревью
  `CHANGES_REQUESTED` относилось к `6d48d3438ea6d0a205e926bdf872c5a6e6c96162`.
- Добавлены `scripts/Get-BinaryProvenance.ps1` и
  `v2-docs/quality/artifact-provenance.md`; ссылки в INDEX, GRAPH и AGENTS,
  `quality.agent-orchestration` зависит от нового документа. Применимые Skills:
  mediadeka-issue-workflow, mediadeka-docs-sync, mediadeka-quality-review.
- Проверки на `daa8710c`: `cargo xtask quality --docs` — 52 документа, граф
  согласован; `--comments` — новых комментариев нет. CI на `6d48d343`:
  `check`, `linux-x64`, `macos-arm64` — pass; после исправлений перепроверить.
- Provenance, две сборки одного исходника:
  A — `app2\target\acceptance\xtask-build-a.exe`, 1 931 776 байт,
  `2026-12-06T13:28:13.4411289Z`, SHA-256
  `7020C39DAB6AF2CABFB15570472722529D3FF78E8E51CE5F1FA83617EF5932C7`;
  B после `cargo clean -p xtask` — `xtask-build-b.exe`,
  `2026-12-06T14:07:32Z`, SHA-256
  `BF6BF309C291E2D3F0A25B54B109C451E48D2CE585349854A4FF816CD70AB601`.
  JSON: `artifact-provenance-a.json` и `artifact-provenance-b.json`, записаны на
  чистом дереве `de08cdf2`, в обоих `sha256MatchesRecorded = true` и
  `cleanTree = true`. Полные SHA различаются: бинарь не бит-воспроизводим
  между сборками.
- Независимое ревью `6d48d343`: `CHANGES_REQUESTED` (handoff не содержал
  текущий SHA/владельца/CI; JSON не объяснял `sha256MatchesRecorded`; сборка
  `F6F0…` не имела артефакта; скрипт падал в Windows PowerShell 5.1).
  Исправлено в `daa8710c`: поля `expectedSha256` и `targetExists`, ASCII-сообщение,
  две сохранённые сборки A/B, контракт handoff дополнен.
- Повторное ревью `de08cdf2`: `CHANGES_REQUESTED` (Evidence неверно описывал
  `binaryNotOlderThanCommit` для B; в таблице Contracts не было новых полей;
  JSON записаны на дереве с одним изменённым файлом). Исправлено в `3e9a37e2`:
  JSON перегенерированы на чистом `de08cdf2`, таблица дополнена, формулировка
  Evidence уточнена.
- Остаток: повторное независимое ревью `daa8710c`/HEAD, интеграция PR #77,
  перевод в Done и разблокировка TIM-65. Следующий шаг — новый вердикт
  ревьюера и merge.

## Расширение библиотеки Agent Skills

- Дата 2026-12-06. База `a35f5f5b0dc6f0305bed950b025ad8c82f74312e` (`origin/main`).
  Ветка `docs/agent-skills`, worktree `C:\git\wt-agent-skills`, target проверок
  `C:\git\wt-agent-skills\app2\target`. Изменение docs-only: бинарь и
  feature flags неприменимы, SHA-256 бинаря N/A. Проверенный ревью SHA —
  `70cce8986a4422684629cac16ac73a78fe3c86ef`; коммит содержательных
  исправлений — `1904a5b1d2872ad058842e231e8d7ce036f0d5dc`. Итоговый HEAD
  ветки после слияния `main` — `git rev-parse HEAD`.
- Изучены 13 внешних репозиториев на закреплённых ревизиях через независимые
  исследовательские контексты: `obra/superpowers`, Zed, `longbridge/gpui-kit`,
  `mattpocock/skills`, Trail of Bits, `rust-skills`, `win-dev-skills`,
  `winappCli`, `impeccable`, `awesome-copilot`, `android/skills`,
  `huggingface/skills`, `openai/plugins`. Проверены фактические `SKILL.md`,
  references, scripts, hooks, лицензии и внешние зависимости. Материалы с
  GPL/ShareAlike/без лицензии не копировались.
- Сохранены `mediadeka-issue-workflow`, `mediadeka-docs-sync`,
  `mediadeka-quality-review`. Добавлены `mediadeka-technology-research`,
  `mediadeka-gpui`, `mediadeka-rust`, `mediadeka-defect-diagnosis`,
  `mediadeka-architecture-review`, `mediadeka-profiling`,
  `mediadeka-visual-acceptance` и каталог
  [agent-skills](quality/agent-skills.md). Нет обязательных MCP, платных API,
  hooks и исполняемых скриптов.
- Карточка Linear для этой работы в предоставленном контексте не указана.
  Практическая применимость сверена с существующими направлениями TIM-40,
  TIM-47, #30, #31, #27, #28, #64, #74 и #75; альтернативный трекер не
  создавался.
- Независимое ревью `bdec70e7` — `CHANGES_REQUESTED`: provenance по каждому
  навыку, handoff, Android scope, `P0–P3`, circular source и формулировки
  лицензии. Исправления внесены в `1904a5b1`; требуется повторное ревью
  итогового HEAD.
- На `1904a5b1` пройдены `cargo xtask quality --docs` (59 документов) и
  `--comments`. Живая проверка
  `codex exec -C C:\git\wt-agent-skills -s read-only` на Codex CLI 0.167.0
  вернула все 10 навыков `mediadeka-*`; список совпал с каталогом.
  Относительные ссылки навыков разрешаются, `git diff --check` чист. Рабочее
  дерево на проверяемом коммите чистое.
- Остаток: повторное независимое ревью итогового HEAD, push ветки, PR,
  проверка CI и синхронизация результата. После интеграции обновить этот
  раздел и сверить `origin/main`.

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
