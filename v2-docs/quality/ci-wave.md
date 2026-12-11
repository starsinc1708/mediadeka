---
id: quality.ci-wave
status: active
type: policy
sources:
  - .github/workflows/windows.yml
  - .github/workflows/linux-macos.yml
  - .github/workflows/main-verify.yml
  - docs/QUALITY.md
  - app2/xtask/src/main.rs
  - AGENTS.md
  - v2-docs/LEAD-PROTOCOL.md
  - .agents/skills/mediadeka-issue-workflow/SKILL.md
depends_on:
  - quality.quality-gates
  - quality.agent-orchestration
  - quality.artifact-provenance
related:
  - quality.work-status
  - quality.agent-skills
  - quality.testing-strategy
---

# CI волны разработки

## Назначение

Один полный кроссплатформенный цикл CI на согласованную волну вместо прогона
на каждую задачу, промежуточный коммит, черновой PR и исправление замечаний.
Политика не ослабляет обязательные проверки защиты ветки: итоговый PR волны в
`main` проходит те же проверки, что и раньше.

## Триггеры

| Событие | Что запускается | Назначение |
| --- | --- | --- |
| PR в `main` | Windows `check`; Linux x64 и macOS arm64 сборка, тесты и smoke | Обязательные проверки; срабатывает на любой PR в `main` |
| `workflow_dispatch` без специального режима | Те же проверки; Windows `candidate` при `full=true` | Управляемый прогон, релиз-кандидат, повтор после инфраструктурного сбоя |
| Linux/macOS `workflow_dispatch` с `paired_debian_worker=true` в `implementation/linear-github-issues` или `feature/torrent-acquisition` | Только `debian-torrent-worker` | Адресная сборка и проверка установленного Debian 13 amd64 с комплектным worker |
| Windows `workflow_dispatch` с `paired=true` в `feature/torrent-acquisition` | Только Windows `torrent-worker-candidate` | Адресная упаковка и облачная приёмка одного SHA |
| Push в `feature/torrent-acquisition` с `[windows-package]` в сообщении HEAD | Только Windows `torrent-worker-candidate` | Комплектный предпросмотр каталога и загрузок на финальном SHA без общего CI |
| Push в `feature/torrent-acquisition` с `[windows-diagnose-preview]` | Только Windows `torrent-worker-candidate` с `reuse_run=48650419626` | Повтор диагностики опубликованного ZIP без пересборки; проверка происхождения и совпадения продуктовых файлов сохраняется |
| Прочие push в задачную ветку | Нет исполняемых jobs | Локальные проверки исполнителя |
| PR задачной ветки в ветку волны | Ничего | Ревью и локальная приёмка |
| Push в `main` после merge | `Main merge verification` | Детектор: дерево merge-коммита равно дереву головы PR, обязательные check-runs успешны; merge не блокирует |

`workflow_dispatch` доступен для любой ветки через выбор ref. Windows `full`
по умолчанию `false`; включайте его только для релизного кандидата. Пакеты
Linux/macOS собираются на PR и обычном dispatch для smoke; релизными считаются
только артефакты dispatch на `main`. Один полный прогон на волну — это процесс,
а не техническое ограничение: workflow срабатывает на любой PR в `main`.

Для отдельно разрешённой проверки комплекта Debian укажите
`gh workflow run linux-macos.yml --ref implementation/linear-github-issues -f paired_debian_worker=true`
или выберите ветку `feature/torrent-acquisition`. Job переиспользует сборку,
установку и закрытый сценарий на авторских FLAC. При этом обычные Linux и
macOS jobs не запускаются, обязательные PR-проверки и прежние сценарии
старых веток не меняются. Запрос этого режима с другой ветки или тега
завершается ошибкой до checkout, установки зависимостей, сборки и публикации
артефакта. [Сравнение строк в выражениях GitHub Actions не учитывает регистр](https://docs.github.com/en/actions/reference/workflows-and-actions/expressions#operators),
поэтому первым шагом opt-in job дополнительно сравнивается полный `GITHUB_REF`
буквально: только `refs/heads/implementation/linear-github-issues` или
`refs/heads/feature/torrent-acquisition` с точным регистром. Другой регистр,
тег с тем же коротким именем и пустой ref не допускаются. Это проверка
Debian-комплекта, а не поддержка worker на macOS.

[Для ручного запуска GitHub требует workflow в ветке по умолчанию](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow).
Выбор другой ветки не отменяет это условие. В текущем `main`
workflow уже зарегистрирован, но новое поле в его схеме ещё отсутствует.
Доступность поля в форме GitHub и приём запроса с ним на выбранном ref
не проверялись. Если GitHub не принимает новый параметр, обычный dispatch
не заменяет адресную проверку: дождитесь штатного обновления workflow.

При открытом PR для адресной упаковки используйте коммит с `[skip ci]` и
`gh workflow run windows.yml --ref feature/torrent-acquisition -f paired=true`.
Такой dispatch запускает одну Windows-сборку. Push с `[windows-package]`
также запускает адресную упаковку, но открытый PR может параллельно запустить
обычный CI. Один статический worker привязывается к
приложению по SHA-256. Проверки берут файлы из **распакованного ZIP**:
сверяют ревизию, хеши, PE x64, DLL и файлы уведомлений, а затем запускают
упакованный EXE на отдельном пустом профиле. Уведомления GPUI, librespot,
GolosText и зависимостей воркера лежат в `licenses/`. На авторском FLAC
проверяются выбор качества, согласие гостя, автоматический импорт, остановка
процесса, отмена и восстановление. После проверки состава ZIP и SHA256SUMS
сохраняются в артефакте `mediadeka-windows-x64-paired-validation` на 7 дней.
Статус сценариев приёмки смотрите в шаге `Run paired Windows acceptance`.
Сохранённый ZIP можно использовать для проверки того же пакета при сбое сценария.
Для повтора укажите `-f paired=true -f reuse_run=<ID исходного прогона>`.
Раннер проверяет SHA исходного checkout и ZIP, сверяет изменения с деревом
сборки и запускает только приёмку. Допускаются изменения тестов, примеров,
workflow и документации.
Живой поиск и lookup iTunes, а на ручном dispatch также нативный `--catalog-ux`,
пишут отдельные результаты после загрузки артефакта. Физический аудиовыход и
живые карточки в окне приложения требуют отдельной приёмки.

Статический worker допускает только перечисленные импорты Windows. В список
входит системная [MSWSOCK.dll](https://learn.microsoft.com/en-us/windows/win32/api/mswsock/nf-mswsock-acceptex)
для функций Winsock. При повторном прогоне vcpkg может взять зависимости из
бинарного кэша, а приложение и worker собираются из checkout текущего SHA.
До сборки приложения проверяется тот же worker, чей SHA-256 затем записывается
в метаданные ZIP. Комплектный ZIP содержит `vcruntime140.dll` и
`vcruntime140_1.dll` из каталога x64 Redistributable выбранного MSVC,
а также `vulkan-1.dll` из закреплённого vcpkg для libmpv. Контрольные суммы
всех трёх DLL входят в `build-info.json`.

## Ветка волны

1. Ветка волны создаётся от актуального `main`, например
   `wave/TIM-67-musicscope`.
2. Исполнители работают в отдельных worktrees и ветках `task/<ID>-<тема>` и
   передают проверенный результат в ветку волны через merge или PR в неё.
   PR в ветку волны не запускает полный CI.
3. Перед приёмкой задачная ветка синхронизируется с веткой волны; конфликты
   общих контрактов разрешает владелец контракта, финальную сборку волны ведёт
   LEAD.
4. По завершении согласованного объёма создаётся один PR `wave/*` → `main`.
   Он запускает обязательные проверки; любой другой PR в `main` тоже запускает
   их, поэтому «один прогон на волну» — процесс, а не техническое ограничение.
5. После merge `Main merge verification` — детектор, а не блокирующий гейт:
   он сверяет дерево merge-коммита с головой PR и требует success у
   обязательных checks. Если `main` ушёл вперёд, дерево не совпадёт: нужен
   revert/re-merge после синхронизации и повторный CI. Пропуск workflow
   (`[skip ci]`, `[ci skip]`, `skip-checks`) не считается PASS. Полный CI на
   push в `main` не дублируется.

## Definition of Done

- Задача: локальные целевые проверки, применимые Quality Gates, независимое
  ревью конкретного SHA и merge в ветку волны. Кроссплатформенный CI задаче не
  принадлежит.
- Волна: итоговый PR в `main` прошёл Windows, Linux и macOS; `Main merge
  verification` зелёный; серверная защита `main` включена (required checks,
  up-to-date, без bypass); обновлены Linear, handoff и спецификации.
- `Done` задачи не означает, что волна принята; `Done` волны не означает, что
  незавершённые критерии задачи можно не проверять.

## Локальная приёмка задачи

До передачи в ветку волны исполнитель выполняет только необходимые проверки:

- `cargo fmt --all -- --check`;
- `cargo clippy` по затронутым целям или `cargo check --all-targets`;
- целевые `cargo test` затронутых модулей и сценариев;
- `cargo xtask quality --docs` и `--comments`;
- применимые интеграционные, нативные, визуальные и миграционные проверки;
- запись SHA, dirty state, target, флагов, команд и результатов.

Полный кроссплатформенный CI на этом шаге не запускается. Независимое ревью
проверяет конкретный SHA и критерии задачи. `Done` ставится только после
подтверждённой приёмки и интеграции, а не по факту локальной компиляции.

## Итоговый CI и защита ветки

- Обязательные checks: `check`, `linux-x64`, `macos-arm64`. `neutral`,
  `skipped`, `missing` или незавершённый check для них — не PASS. `candidate`
  не обязателен.
- Ветка волны перед PR синхронизируется с `main`, чтобы проверенное дерево
  совпадало с результатом merge. Для exact-tree проверки обязательна настройка
  «Require branches to be up to date before merging».
- `Main merge verification` — пост-фактум детектор, а не блокирующий гейт: он
  не может остановить уже выполненный merge и может быть пропущен маркерами
  `[skip ci]`/`skip-checks`. Пропуск workflow не считается PASS.
- Серверная защита ветки `main` (required checks `check`, `linux-x64`,
  `macos-arm64`, «Require status checks», «Require branches to be up to date»,
  запрет force push, deletions и bypass) — условие завершения волны, а не
  только действие владельца. Статус и точные настройки ведутся в
  [USER-ACTIONS](../USER-ACTIONS.md#защита-ветки-main). `Main merge verification`
  не является required pre-merge check и не заменяет protection.
- Если `main` ушёл вперёд после merge, exact-tree проверка падает: нужен
  revert/re-merge после синхронизации и повторный CI; сообщение «сначала
  синхронизировать» к уже выполненному merge неприменимо.
- При падении исправляется первопричина; повторяются только необходимые
  проверки. Повторный идентичный полный прогон без изменения проверяемого
  дерева не создаётся.
- `workflow_dispatch` используется для явного повтора, релиз-кандидата или
  проверки ветки без PR.

## Владение

Изменения `.github/workflows/`, общих правил Quality Gates, `AGENTS.md`,
`LEAD-PROTOCOL.md` и этой политики ведёт один назначенный владелец CI. Другие
исполнители не меняют эти файлы без согласования; они продолжают разработку в
своих worktrees. Изменение политики не блокирует уже назначенные задачи.

## Ограничения

- Не отключать обязательные проверки защиты ветки и не выдавать `SKIP`,
  `BLOCKED` или `NOT VERIFIED` за `PASS`.
- Не использовать `[skip ci]`, `[ci skip]`, `[no ci]`, `[skip actions]`,
  `[actions skip]` или `skip-checks` в заголовке волнового PR и merge-сообщении:
  пропущенный `Main merge verification` не считается PASS.
- Не считать `Main merge verification` блокирующим pre-merge гейтом; он
  остаётся детектором, а серверный гейт — branch protection.
- Не запускать конкурирующие тяжёлые сборки и нативные GUI-прогоны на одном
  рабочем столе.
- Не считать волну завершённой до успешного итогового CI и проверки удалённого
  `main`.
- Не удалять защищённую ветку, неподтверждённые stash и пользовательские данные.
