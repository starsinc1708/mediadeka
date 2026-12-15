---
id: integrations.release-updates
status: implemented
type: architecture
sources:
  - app2/src/updates.rs
  - app2/src/ui/settings.rs
  - app2/src/ui/settings/updates.rs
  - scripts/Build-Release.ps1
  - scripts/Windows-Beta-Setup.iss
  - scripts/Check-Windows-Beta.py
  - scripts/Get-Windows-MediaSources.ps1
  - native/torrent-worker/verify_worker.py
  - app2/scripts/check-window.ps1
  - scripts/Build-Desktop-Release.sh
depends_on:
  - integrations.http-transport
  - runtime.executors
used_by:
  - quality.testing-strategy
  - quality.user-actions
---

# Настольные обновления

## Версии и заметки

Раздел «Обновления» показывает версию текущей сборки из Cargo. Кнопка
«Проверить обновления» запрашивает список выпусков и показывает последний
поддерживаемый тег, его отношение к установленной версии и заметки.
Во время запроса кнопка проверки недоступна. Состояния проверки,
отсутствия подходящего выпуска и ошибки отображаются отдельно.

Запрос идёт с сетевого исполнителя на публичный API GitHub Releases по
закреплённому идентификатору репозитория `1474746614`. Используется HTTPS
без перенаправлений и токена пользователя. Соединение ограничено тремя
секундами, весь запрос — восемью. Ответ должен быть HTTP 200, без ссылки
на продолжение списка и размером не более 1 МиБ. HTTP 429 означает ограничение
запросов; HTTP 403 обозначается как ограничение только при
`x-ratelimit-remaining: 0` или корректном `Retry-After`. При прочих 403 раздел
сообщает об отказе в доступе, не делая выводов о наличии обновления.
[Лимиты GitHub REST API](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api).

Список принимает только опубликованные теги формата `vX.Y.Z` или
`vX.Y.Z-preview`. Сравниваются числовые компоненты. Стабильный тег выше
Preview при выборе между одинаковыми числами. Для текущей сборки, у которой
Cargo не указывает суффикс, Preview с теми же числами считается этой же
версией. Заметки показываются простым текстом до 12 000 символов и 160
строк. Управляющие и двунаправленные символы удаляются. Ссылка открытия
строится из закреплённого адреса релизов и проверенного тега.

## Установка и граница доверия

Приложение сообщает, что подтверждённый установщик недоступен. Проверка
обновлений читает только метаданные публикации. GitHub-публикация Preview
содержит ZIP и отдельный DEB с контрольными суммами. Возможность запуска
установщика требует опубликованного артефакта с доказательством подлинности.
[Условия внешней приёмки](../USER-ACTIONS.md#подлинность-установщика-настольного-обновления).

В Linux x64 приложение предлагает скопировать команду
`sudo apt install ./Mediadeka-<версия>-linux-x64.deb` для ручной установки
уже скачанного пакета на Ubuntu 24.04. Команда доступна для выпуска той же
или более новой версии, если GitHub подтверждает существование загруженного
файла ненулевого размера с точным именем и каноническим адресом. Команда
помещается только в буфер обмена. Для обновления из репозитория APT нужен
опубликованный канал.

## Установщик 0.4.0 Beta для Windows x64

Локальная сборка Beta выпускает `Mediadeka-0.4.0-beta-windows-x64-setup.exe`,
ZIP с тем же payload и `SHA256SUMS-windows-x64-beta.txt`. Установщик работает
без повышения прав и добавляет пункт «Mediadeka Beta» в меню «Пуск». По
умолчанию файлы попадают в `%LOCALAPPDATA%\Programs\Mediadeka Beta`.
Установщик и деинсталлятор управляют файлами приложения. Профиль хранится
по обычному пути `%LOCALAPPDATA%\Mediadeka\app2` и открывается приложением
при запуске. Минимальная версия установщика соответствует клиентскому стенду
TIM-180, Windows 11 25H2 x64 (сборка 26200).

В комплект входят штатный Release EXE, `libmpv-2.dll`, `vulkan-1.dll`,
`vcruntime140.dll`, `vcruntime140_1.dll` и статически собранный воркер
libtorrent 2.0.11. Сборка приложения закрепляет SHA-256 соседнего воркера.
`build-info.json` фиксирует версию, SHA коммита, флаги, target, хеши DLL и
обоих EXE. Хеш установщика хранится во внешнем файле контрольных сумм.
В `licenses/` входят upstream-тексты libmpv и FFmpeg. Соседний каталог
`Mediadeka-0.4.0-beta-windows-x64-media-sources` содержит закреплённые
архивы исходников и рецептов, перечисленные в том же файле контрольных
сумм. Сведения о происхождении FFmpeg и границы комплекта приведены
в [аудите компонентов](../quality/license-audit.md#ffmpeg-и-libmpv-подтверждённые-технические-факты).
Пакет предназначен для ручной установки. Выпуск, подпись и доверие
автообновления проходят отдельную приёмку.

### Повторная сборка и проверка

В чистом worktree нужной ревизии запустите PowerShell 7.2+ из x64-среды
Visual Studio с CMake, Ninja, Python 3.11+, Rust 1.100.0,
Inno Setup 6.7.3 (`ISCC.exe`) и vcpkg на ревизии `builtin-baseline` из
`native/torrent-worker/vcpkg.json`. Для libtorrent 2.0.11 нужен объект
дерева порта `f442bff5e6f8cc0a4a7b1226db0b7d8069b68b4c`.
Используйте checkout vcpkg с историей. Для shallow checkout догрузите
коммит порта `a11353c6c816809f7bcfb5b3cacc8be9c4bb6b62`, оставив
`HEAD` на закреплённой ревизии vcpkg. Установщик компилятора Inno 6.7.3
имеет SHA-256 `9c73c3bae7ed48d44112a0f48e66742c00090bdb5bef71d9d3c056c66e97b732`
и поддерживает `/PORTABLE=1 /DIR=<каталог>`.
[Inno Setup 6.7.3](https://github.com/jrsoftware/issrc/releases/tag/is-6_7_3).

```powershell
$env:CARGO_TARGET_DIR = 'D:/mediadeka-build/beta-rebuild'
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_INCREMENTAL = '0'
$env:RUSTUP_TOOLCHAIN = '1.100.0'
$env:CMAKE_BUILD_PARALLEL_LEVEL = '1'
$env:VCPKG_MAX_CONCURRENCY = '1'
$env:VCPKG_DEFAULT_BINARY_CACHE = Join-Path $env:CARGO_TARGET_DIR 'vcpkg-cache'
$env:TEMP = Join-Path $env:CARGO_TARGET_DIR 'temp'
$env:TMP = $env:TEMP
New-Item -ItemType Directory -Force $env:TEMP, $env:VCPKG_DEFAULT_BINARY_CACHE
./scripts/Build-Release.ps1 -RequireClean -WithTorrentWorker `
    -TorrentWorkerDependencyToolchain 'D:/toolchains/vcpkg/scripts/buildsystems/vcpkg.cmake' `
    -BetaInstallerCompiler 'D:/toolchains/inno/ISCC.exe' `
    -OutputDirectory (Join-Path $env:CARGO_TARGET_DIR 'dist')
```

Сначала проверьте дистрибутив на машине с Python 3.11+ и Git, где
доступен коммит сборки. Команда сверяет ZIP и setup с внешними контрольными
суммами, проверяет манифесты, исполняемые файлы внутри ZIP, четыре архива
исходников и семь upstream-уведомлений по байтам. Она читает дистрибутив
без установки и выводит JSON с SHA сборки, суммами и манифестом. После
сценария установки повторите команду с `--installed <acceptance>/install`.
Она сверит состав и SHA-256 всех установленных файлов с ZIP.

```powershell
python ./scripts/Check-Windows-Beta.py verify-dist <dist> <полный-SHA> > windows-dist.json
```

Для проверки запуска нужны интерактивный рабочий стол Windows, Windows
PowerShell 5.1 и ZIP
`Mediadeka-0.3.2-preview-windows-x64-paired-validation.zip` из опубликованного
Preview. Скрипт проверяет закреплённый хеш ZIP, сверяет пакет Beta с текущим
чистым checkout и требует новый каталог доказательств вне `LOCALAPPDATA`.
Передайте SHA-256 setup из файла контрольных сумм.
[Preview 0.3.2](https://github.com/starsinc1708/mediadeka/releases/tag/v0.3.2).

```powershell
$dist = Join-Path $env:CARGO_TARGET_DIR 'dist'
$setup = Join-Path $dist 'Mediadeka-0.4.0-beta-windows-x64-setup.exe'
$setupHash = ((Get-Content (Join-Path $dist 'SHA256SUMS-windows-x64-beta.txt') |
    Where-Object { $_ -like '*-setup.exe' }) -split ' ')[0]
python ./scripts/Check-Windows-Beta.py $setup $setupHash `
    'D:/fixtures/Mediadeka-0.3.2-preview-windows-x64-paired-validation.zip' `
    (Join-Path $env:CARGO_TARGET_DIR 'acceptance')
```

Проверка запускает тот же setup в режиме `/ISOLATED=1 /DIR=…`
без пунктов меню и регистрации деинсталляции. На чистом профиле скрипт
дважды открывает видимое окно без клика по экрану входа и проверяет список
«Треки» через Windows UI Automation и тот же маршрут в профиле. Два запуска
обновлённого профиля и один запуск отката подтверждают видимый экран
истории. Проверка установленной копии включает режим `-Interactive` у
`check-window.ps1`. Фоновый smoke использует прежний режим. Затем Preview
создаёт схему 71, в которую сценарий помещает локальный плейлист с
собственным FLAC, умный плейлист, избранное, историю и настройки.
Beta открывает копию этого профиля. Миграция 72 переносит правило умного
плейлиста. Миграция 73 добавляет поле обложки, которое у старой дорожки
остаётся пустым. Для миграции 74 проверяются пять столбцов `profile_preferences`
и значения по умолчанию до и после повторного запуска. Это пустое имя,
включённое автообновление папок, каталог загрузок по умолчанию, скорость
без ограничения и размер интерфейса 100 %. Сверяются исходные поля записей,
маршрут, счётчик ID правила, целостность SQLite и отсутствие аккаунтов.
В чистом профиле счётчик может отсутствовать или быть равен нулю.
Для старого профиля сценарий устанавливает значение 77 и проверяет его до
и после обновления и отката. Резервную копию схемы 71 сверяют до и после
этих запусков. Воркер из установленного пакета
получает выбранный FLAC по loopback и отклоняет неверную контрольную сумму.
Проверка Beta выделяет до 45 секунд на запуск передачи в загруженной
Windows-среде. Сценарий не включает аудиовыход.
Флаг `--headless` проверяет установку, повторное открытие профилей и
откат через существующую команду резервного копирования. В отчёте будет
ноль запусков GUI. Флаг `--legacy-welcome` нужен для проверки отдельной
ветки упаковки до интеграции TIM-182/TIM-188. Он выполняет старый гостевой
вход. Если отдельная ветка упаковки имеет схему 72, добавьте
`--expected-schema 72`. На общей ревизии Beta используйте значения
по умолчанию.

Для TIM-180 используйте отдельную чистую клиентскую Windows 11 25H2 x64
сборки 26200 без Visual C++ Redistributable и добавьте
`--require-no-vc-runtime`. Зафиксируйте происхождение стенда и снимок до
прогона. Portable Python запускайте по абсолютному пути без добавления
его каталога в `PATH`. Перед запуском setup и после отката сценарий проверяет записи
Visual C++ v14 для x64 и x86 в реестре и обе DLL в каталогах Windows и
`PATH`. При обнаружении runtime в начале setup не запускается. При первом
видимом запуске окно должно загрузить обе DLL из каталога установленного
EXE. В доказательства входят `windows-runtime-before.json`,
`windows-runtime-after.json`, `clean-start/window-uia.json` и `result.json`.
Сверьте `result.json` с `windows-dist.json` по хешу setup, ревизии и
`build-info.json`. Отдельно на восстановленном снимке подтвердите
обычную установку с пунктом в меню «Пуск». Проверка изолированного профиля
на рабочем компьютере или на CI не подтверждает чистоту клиентской ОС.

Перед запуском Beta со своим профилем закройте приложение и сохраните
копию всего каталога профиля. Preview отклоняет базу после повышения
версии схемы. Для отката восстановите копию, сделанную до обновления, в
отдельный каталог и проверьте запуск Preview с `MEDIADEKA_PROFILE_DIR`,
указывающей на этот каталог. Изменения, сделанные в Beta после обновления,
в такой копии отсутствуют. Локальная проверка использует собственные
данные, установленное приложение и профиль пользователя в ней не участвуют.
