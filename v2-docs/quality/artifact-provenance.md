---
id: quality.artifact-provenance
status: implemented
type: policy
sources:
  - scripts/Get-BinaryProvenance.ps1
  - AGENTS.md
  - v2-docs/LEAD-PROTOCOL.md
  - v2-docs/WORK-STATUS.md
depends_on:
  - quality.engineering-directive
  - quality.quality-gates
used_by:
  - quality.agent-orchestration
related:
  - quality.work-status
---

# Происхождение бинаря и передача контекста

## Responsibility

Задаёт воспроизводимый способ подтвердить, из какого worktree, target и ревизии
получен исполняемый файл, и минимальный контракт handoff, по которому следующий
агент продолжает работу без истории предыдущего чата.

## Contracts

Каждый прогон, на который ссылается приёмка, фиксирует:

| Поле | Источник | Смысл |
| --- | --- | --- |
| `worktree` | расположение скрипта | корень изолированной копии репозитория |
| `targetDir` | `-TargetDir` или `CARGO_TARGET_DIR` | каталог сборки именно этого worktree |
| `git.revision` | `git rev-parse HEAD` | коммит, на который ссылается результат |
| `git.branch` | `git rev-parse --abbrev-ref HEAD` | ветка задачи |
| `git.dirtyCount`, `git.dirtyEntries` | `git status --porcelain=v1` | незакоммиченные правки на момент записи |
| `build.features`, `build.cargoProfile` | параметры запуска | включённые feature flags и профиль |
| `binary.path` | явный путь | проверяемый исполняемый файл |
| `binary.length`, `binary.lastWriteTimeUtc` | файловая система | размер и время записи |
| `binary.sha256` | `Get-FileHash` | содержимое файла |
| `checks.binaryInsideTarget` | сравнение путей | бинарь лежит в target этого worktree |
| `checks.targetInsideWorktree` | сравнение путей | target не общий с другой копией |
| `checks.sha256MatchesRecorded` | сравнение с эталоном | содержимое совпало с записанным ранее |
| `checks.binaryNotOlderThanCommit` | время файла и коммита | бинарь записан не раньше проверяемого коммита |
| `checks.cleanTree` | `git status --porcelain=v1` | дерево было чистым при записи |

Инварианты:

- `CARGO_TARGET_DIR` каждого worktree находится внутри этого worktree.
- Исполняемый файл берётся только из target этого worktree.
- Сообщение Cargo `Fresh` не подтверждает актуальность бинаря; подтверждают
  SHA-256, время записи и зафиксированная ревизия.
- Прогон незакоммиченного дерева помечается как таковой и не выдаётся за
  приёмку закоммиченной ревизии.
- `binaryNotOlderThanCommit = false` требует объяснения: бинарь мог быть собран
  до коммита документации или Cargo переиспользовал `Fresh` артефакт. Такой
  результат не подтверждает включение изменений коммита без пересборки.

## Reproducible Scenario

Скрипт [Get-BinaryProvenance.ps1](../../scripts/Get-BinaryProvenance.ps1) не
собирает проект и не меняет дерево. Он только читает Git, файловую систему и
SHA-256.

```powershell
$worktree = 'C:\git\wt-TIM-51'
$env:CARGO_TARGET_DIR = Join-Path $worktree 'app2\target'
Set-Location (Join-Path $worktree 'app2')
cargo xtask quality --docs

$binary = Join-Path $env:CARGO_TARGET_DIR 'debug\xtask.exe'
& (Join-Path $worktree 'scripts\Get-BinaryProvenance.ps1') `
    -Binary $binary `
    -Features '' `
    -CargoProfile 'dev' `
    -OutputFile (Join-Path $env:CARGO_TARGET_DIR 'acceptance\artifact-provenance.json')
```

Проверка воспроизводима в смысле повторного чтения: повторный запуск скрипта
на том же неизменённом файле даёт тот же `binary.sha256`. Пересборка создаёт
новый артефакт и может дать другой SHA-256: значение идентифицирует конкретный
файл, а не воспроизводимую сборку. Поэтому `-ExpectedSha256` сравнивает с
ранее записанным файлом, а не с результатом будущей пересборки. Для пересборки
заведомо после коммита очистите артефакт (`cargo clean -p xtask`) или измените
исходник пакета, а не полагайтесь на `Fresh`.

## Handoff Contract

`v2-docs/WORK-STATUS.md` для каждого активного направления хранит:

1. Linear ID, связанный GitHub Issue, роль и владельца.
2. Базу и текущий SHA, ветку, worktree и target.
3. Выполненные шаги и фактически запущенные проверки с результатами.
4. Пути к артефактам и SHA-256 проверяемого бинаря.
5. Открытые критерии, блокеры и следующий шаг.

Продолжение без истории чата:

1. Прочитать `AGENTS.md`, `LEAD-PROTOCOL.md`, `DIRECTIVE.md` и запись
   `WORK-STATUS.md` своего направления.
2. Сверить `git status --porcelain`, `git log --oneline`, ветку и worktree с
   записью; не повторять завершённые шаги.
3. Проверить существование артефактов и SHA-256 по записи.
4. Продолжить с указанного следующего шага; расхождения записать в
   `WORK-STATUS.md` и Linear.

## Evidence

Фактический прогон 2026-12-06 в `C:\git\wt-TIM-51`:

- Коммит: `5116d5c209dfb6a98d0e64897d2a61ead21416c6`, дерево чистое.
- Target: `C:\git\wt-TIM-51\app2\target`.
- Бинарь: `app2\target\debug\xtask.exe`, 1 931 776 байт,
  записан `2026-12-06T13:28:13.4411289Z`.
- SHA-256: `7020C39DAB6AF2CABFB15570472722529D3FF78E8E51CE5F1FA83617EF5932C7`.
- JSON: `app2\target\acceptance\artifact-provenance.json`.
- Пересборка после `cargo clean -p xtask` из того же исходника дала другой
  SHA-256, чем предыдущая сборка (`F6F0D722…E2615D`): содержимое бинаря не
  бит-воспроизводимо между сборками.

SHA и время записи также продублированы в [WORK-STATUS](../WORK-STATUS.md)
вместе со ссылкой на коммит и путём к JSON. Документ не дублирует изменяемые
числа для других прогонов.

## Constraints

- Не хранить общий target между одновременно изменяемыми worktrees.
- Не считать `SKIP`, `BLOCKED` и `NOT VERIFIED` подтверждением.
- Не переносить бинарь из другого worktree в приёмку без пересборки.
- Секреты и пользовательские данные в provenance JSON не попадают.
