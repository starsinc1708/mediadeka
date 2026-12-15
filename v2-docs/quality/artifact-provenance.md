---
id: quality.artifact-provenance
status: implemented
type: policy
sources:
  - scripts/Get-BinaryProvenance.ps1
  - scripts/Test-BinaryProvenance.ps1
  - app2/scripts/check-window.ps1
  - app2/scripts/test-check-window.ps1
  - scripts/Check-Windows-Beta.py
  - scripts/Build-Desktop-Release.sh
  - scripts/Check-Desktop-Release.sh
  - scripts/Linux-Torrent-Worker-Release.sh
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
| `binary.expectedSha256` | параметр `-ExpectedSha256` | эталон для сравнения; `null`, если не задан |
| `binary.length`, `binary.lastWriteTimeUtc` | файловая система | размер и время записи |
| `binary.sha256` | `Get-FileHash` | содержимое файла |
| `checks.targetExists` | файловая система | каталог target существует |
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
pwsh -NoProfile -File (Join-Path $worktree 'scripts\Get-BinaryProvenance.ps1') `
    -Binary $binary `
    -TargetDir $env:CARGO_TARGET_DIR `
    -Features '' `
    -CargoProfile 'dev' `
    -ExpectedSha256 '<ранее записанный SHA-256>' `
    -OutputFile (Join-Path $env:CARGO_TARGET_DIR 'acceptance\artifact-provenance.json')
```

Скрипт совместим с PowerShell 7 (`pwsh`) и Windows PowerShell 5.1; сообщения
скрипта ASCII, вывод — UTF-8 без BOM. Переданный `-ExpectedSha256` сохраняется
в `binary.expectedSha256`, поэтому JSON объясняет результат
`checks.sha256MatchesRecorded` без внешнего контекста. Без параметра поле
равно `null`.

По умолчанию это диагностический отчёт: несовпадение хеша записывается как
`false`, а не прерывает прогон. Для допуска бинаря в нативную проверку
`Get-BinaryProvenance.ps1 -VerifyArtifact -ExpectedSha256 <SHA-256>`
требует записанного эталона и существующий файл строго внутри target текущего
worktree. Файл в соседнем каталоге, переход через symlink/junction в пути от
worktree, неверный или отсутствующий эталон исключают допуск. Сравнение путей
на Unix учитывает регистр. При отказе новый отчёт допуска не создаётся.

`app2/scripts/check-window.ps1 -Executable <EXE> -ExpectedSha256 <SHA-256>
-Evidence <новый каталог>` применяет этот режим до запуска приложения.
Target берётся из Cargo metadata. Успешная сверка оставляет
`window-binary.json` рядом с результатом smoke. Сверка хеша отключена только
при отсутствии и `-ExpectedSha256`, и `MEDIADEKA_SMOKE_SHA256`.
Эталон получают из независимо
проверенного результата сборки, не хешируют сам кандидат для его же допуска.
Проверка удостоверяет совпадение байтов и местоположение, а не соответствие
features или исходному SHA без внешней записи сборки. Изолированная регрессия
для PowerShell: `pwsh -NoProfile -File scripts/Test-BinaryProvenance.ps1`.

Для того же допуска через `cargo xtask quality --smoke` передайте проверенный
SHA-256 через `MEDIADEKA_SMOKE_SHA256` в окружении запуска. В этом режиме
штатная сборка использует набор возможностей `default`. При явном пути
укажите фактические флаги сборки в `-Features`. Запись фиксирует переданные
флаги, текущую ревизию и изменения рабочего дерева, а не извлекает их из EXE.

Проверка окна по умолчанию требует чистого старта. Явный
`MEDIADEKA_PROFILE_DIR` должен быть абсолютным путём к новой или пустой
папке. При наличии файлов проверка прекращается до запуска процесса.
Для повторного открытия существующей изолированной копии нужен
`-ReuseProfile`. Проверка установщика указывает этот режим при перезапуске,
обновлении и откате. Режим отражён в `window-uia.json`.
Проверка изоляции запускается командой
`pwsh -NoProfile -File app2/scripts/test-check-window.ps1`.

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

Две сборки одного и того же исходника в `C:\git\wt-TIM-51`:

| Сборка | Артефакт | SHA-256 | Записан |
| --- | --- | --- | --- |
| A | `app2\target\acceptance\xtask-build-a.exe` | `7020C39DAB6AF2CABFB15570472722529D3FF78E8E51CE5F1FA83617EF5932C7` | `2026-12-06T13:28:13.4411289Z` |
| B | `app2\target\acceptance\xtask-build-b.exe` | `BF6BF309C291E2D3F0A25B54B109C451E48D2CE585349854A4FF816CD70AB601` | `2026-12-06T14:07:32Z` |

- JSON: `app2\target\acceptance\artifact-provenance-a.json` и
  `artifact-provenance-b.json`. Оба записаны на чистом дереве ревизии
  `de08cdf2c2ee1de7858cb0d15e85bd370b13cde1`; в обоих
  `binary.expectedSha256` совпадает с `binary.sha256`,
  `checks.sha256MatchesRecorded = true`, `checks.cleanTree = true`.
- Сборка B выполнена после `cargo clean -p xtask` из той же ревизии, что и A.
  Полные SHA-256 различаются: содержимое бинаря не бит-воспроизводимо между
  сборками. Значение идентифицирует конкретный файл, а не повторяемую сборку.
- Копии бинарей сохранены рядом с JSON, поэтому оба хеша проверяемы после
  пересборки. Каталог `app2\target` не входит в Git.
- Обе сборки записаны раньше коммита `de08cdf2`, поэтому для обеих
  `checks.binaryNotOlderThanCommit = false`. Это ожидаемо: запись handoff
  позже артефактов и не подтверждает включение более поздних изменений.

SHA, время записи и статус CI также продублированы в
[WORK-STATUS](../WORK-STATUS.md) вместе со ссылкой на коммит и путями к JSON.

## Constraints

- Не хранить общий target между одновременно изменяемыми worktrees.
- Не считать `SKIP`, `BLOCKED` и `NOT VERIFIED` подтверждением.
- Не переносить бинарь из другого worktree в приёмку без пересборки.
- Секреты и пользовательские данные в provenance JSON не попадают.


## Комплектный Torrent Worker: Debian 13 amd64

Штатная упаковка Ubuntu и macOS остаётся прежней и не включает worker.
`bash scripts/Build-Desktop-Release.sh <runtime> <output> --with-torrent-worker`
явно выбирает Debian 13 (trixie) amd64, выпускает
`Mediadeka-<version>-preview-linux-x64-debian13.deb` с отдельной контрольной
суммой. Сборочная машина использует установленные из подписанного Debian APT
[пакеты libtorrent](https://packages.debian.org/trixie/libtorrent-rasterbar-dev)
версий строго `libtorrent-rasterbar-dev=2.0.11-1` и
`libtorrent-rasterbar2.0t64=2.0.11-1`, а также CMake, C++20 и `libssl-dev`.
Пакет требует тот же точный runtime libtorrent и системный ABI OpenSSL 3;
ревизия OpenSSL сборки отражается в JSON, обновление OpenSSL через Debian
не запрещено. Не поставляются копии libtorrent и OpenSSL, не используются
`RPATH`, `RUNPATH` или каталоги рабочего стола для разрешения этих библиотек.

`build-info.json` фиксирует Git SHA, хеш приложения, хеш worker, Rust target,
версию движка и версии системных пакетов сборки. Ожидаемый хеш worker также
вшит в Rust-исполняемый файл. Это связывание бинарей, не подпись архива и не
изоляция от субъекта с правом записи в установленный пакет или системный
loader. Использовать доверенный способ получения всего архива.

- `bash scripts/Check-Desktop-Release.sh <deb> --verify-worker-only` проверяет
  структуру архива, владельца/режимы в архиве, хеши, вшитый pin, ELF amd64,
  интерпретатор и точный Debian runtime в чистом окружении. Запускает только
  worker с пустым вводом, он должен отказаться до старта сетевой сессии.
  Это проверка распакованного архива, а не установка или GUI-приёмка.
- `bash scripts/Check-Desktop-Release.sh <deb> --verify-installed-worker`
  дополнительно требует уже выполненной доверенной установки через APT/dpkg
  и проверяет версию, фактические хеши/байты, владельца и режимы установки,
  системные библиотеки и отказ на пустом запросе. Проверка ничего не
  устанавливает. Для полной приёмки нужны GUI, сквозной импорт и офлайн-плеер.
- На macOS сохраняется явный запрет opt-in. Linux launcher использует
  защищённый запуск через `/proc/self/fd` и `PR_SET_PDEATHSIG`, которые
  нельзя перенести как есть. Минимальный следующий gate: на macOS 15 arm64
  собрать worker из закреплённого upstream, зафиксировать разрешённые
  зависимости, проверить загрузку и EOF без сети; до подписанного native
  handoff, остановки worker при аварии и проверки на чистой системе сборку
  worker не вкладывать в GUI-пакет.

### Проверка установленного приложения на Debian

Отдельный job `debian-torrent-worker` в
[Linux/macOS CI](../../.github/workflows/linux-macos.yml) собирает реальный
релизный пакет, сверяет контрольную сумму, устанавливает пакет через APT
в одноразовом Debian 13 контейнере и проверяет совпадение установленных
файлов. [Тест установленного приложения](../../scripts/Check-Installed-Debian-Torrent.sh)
стартует `/usr/bin/mediadeka` от непривилегированного пользователя в
отдельном X11/DBus-сеансе, без override для libmpv и worker.

Штатный допуск записывает два явно согласованных трека авторской
loopback-раздачи в чистый профиль. Тест удерживает lease при постановке,
освобождает его до старта приложения, затем читает журнал без повторного
запуска загрузки из тестового процесса. В приложении должны открыться
видимое окно, два соединения libtorrent к одному локальному сиду, появиться
две байт-в-байт проверенные FLAC-записи в одной локальной коллекции. До
согласия или до запуска приложения соединений нет. Логи содержат исходный
Git SHA/дерево и хеши установленного приложения, worker, libmpv и теста.

Проверка не нажимает кнопки Downloads и не измеряет аудиовывод из окна.
Её результат засчитывается только при фактическом успешном запуске этого
job. Ранее выполненные ELF-проверки, распаковка архива и отдельный
Cargo-прогон не заменяют установку и запуск.
