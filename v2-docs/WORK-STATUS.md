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
  [PR #77](https://github.com/starsinc1708/mediadeka/pull/77). Статус Done;
  merge `16ca94da40555bc7148ff7cea01dd093e862fe1c`. `blockedBy` нет; после
  Done разблокированы TIM-65, TIM-63, TIM-64, TIM-107, TIM-125.
- База `1276123f22e48bb101a27d1e1ef4d2c2e212ff1b`, затем `origin/main`
  `842d9c52` слит в ветку. Ветка `infra/TIM-51-provenance`, worktree
  `C:\git\wt-TIM-51`, target `C:\git\wt-TIM-51\app2\target`, профиль `dev`,
  feature flags не задавались.
- Итоговая ревизия перед merge — `6328581459d30d203ba9f7f12de27147905101d2`.
  Ревизия исправлений второго ревью — `3e9a37e2`; предыдущие проверяемые
  ревизии — `daa8710c` (скрипт и документ) и `de08cdf2` (handoff). Ревью
  `CHANGES_REQUESTED` относилось к `6d48d343`.
- Добавлены `scripts/Get-BinaryProvenance.ps1` и
  `v2-docs/quality/artifact-provenance.md`; ссылки в INDEX, GRAPH и AGENTS,
  `quality.agent-orchestration` зависит от нового документа. Применимые Skills:
  mediadeka-issue-workflow, mediadeka-docs-sync, mediadeka-quality-review.
- Проверки: `cargo xtask quality --docs` — 52 документа на ветке и 56 после
  слияния main; `--comments` — без новых комментариев. CI на `63285814`:
  `check`, `linux-x64`, `macos-arm64` — pass.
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
- Финальное ревью `63285814`: `APPROVED`; два предыдущих раунда
  `CHANGES_REQUESTED` закрыты. PR #77 слит, карточка переведена в Done.
- Следующий шаг — TIM-65: зафиксировать workflow и снять блокер USER-ACTIONS.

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
- На итоговом HEAD после слияния `main` пройдены
  `cargo xtask quality --docs` (60 документов) и `--comments`. Живая проверка
  `codex exec -C C:\git\wt-agent-skills -s read-only` на Codex CLI 0.167.0
  вернула все 10 навыков `mediadeka-*`; список совпал с каталогом.
  Относительные ссылки навыков разрешаются, `git diff --check` чист. Рабочее
  дерево на проверяемом коммите чистое.
- Остаток: повторное независимое ревью итогового HEAD, push ветки, PR,
  проверка CI и синхронизация результата. После интеграции обновить этот
  раздел и сверить `origin/main`.

## TIM-65 — регламент и проверка очереди Linear

- Дата 2026-12-06. Регламент интегрирован ранее коммитом
  `1276123f` ([PR #76](https://github.com/starsinc1708/mediadeka/pull/76)).
  Текущая проверка workflow — ветка `docs/TIM-65-workflow-evidence`, worktree
  `C:\git\wt-TIM-65-workflow`, target `app2\target` этого worktree. База —
  `a35f5f5b` (после TIM-51 и TIM-55).
- Локальный GraphQL подтверждён: workspace `timofey-argus`, команда `my-projs`
  (`TIM`), 11 проектов Mediadeka, чтение задач, зависимостей, меток, статусов и
  обновление разрешённых карточек. Ключ хранится в Windows Credential Manager
  (`Mediadeka.Linear`); в Git, Linear и чат не передаётся. Блокер в
  [USER-ACTIONS](USER-ACTIONS.md#локальный-доступ-агентов-к-linear) переведён в
  `RESOLVED`.
- Полный цикл проверен на TIM-51: назначение и `In Progress`, изолированный
  worktree/target, handoff, `In Review`, два раунда `CHANGES_REQUESTED` с
  исправлениями, `APPROVED`, зелёный CI, merge `16ca94da`, `Done`.
  [PR #77](https://github.com/starsinc1708/mediadeka/pull/77) автоматически
  привязался к карточке (`linkKind=links`, `hasConflicts=false`); карточка не
  закрывалась до ревью.
- Параллельные исследования завершены и интегрированы: TIM-40, TIM-41, TIM-42,
  TIM-43 — независимое ревью `APPROVED`, PR #78–#81, карточки в `Done`.
  TIM-132 (аудит лицензий) — PR #82, `APPROVED`, merge `fcc9901a`, `Done`.
- Архитектурная волна: TIM-53, TIM-54, TIM-55 — контракты и ADR, PR #83–#85,
  все `Done`. TIM-55 merge `a35f5f5b`, TIM-54 merge `af5ad5b3`, TIM-53 merge
  `15ed52ba`. Введён единый реестр миграций (63 madok-wave, 64–66 identity,
  67 personalization, 68 musicscope). Номера зарезервированы документами, но
  не применены; статус в реестре — `proposed`.
- Дефект стенда TIM-26 изолирован: PR #87, merge `208edfd4`, `Done`.
  Обе сцены `--library-stage4` проходят на коммите; GitHub #75 закрыт.
- Проверки на `15ed52ba`: `cargo xtask quality --docs` — 64 документа, граф
  согласован; `--comments` — новых комментариев нет.
- Следующие разблокированные направления: TIM-63, TIM-64, TIM-107, TIM-125
  (после TIM-51) и TIM-56 (после TIM-44). TIM-65 закрывает текущую волну.
- Остаток: только действия владельца — при необходимости ограничить GitHub
  integration репозиторием `starsinc1708/mediadeka`, отдельная команда/Initiative
  и нативные views. Текущий workflow работает без них. Проверка не переводит
  чужие задачи и не меняет общекомандные настройки.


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
