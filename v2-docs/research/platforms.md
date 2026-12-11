---
id: research.platforms
status: proposed
type: research
sources:
  - app2/Cargo.toml
  - app2/src/playlist/library/folders.rs
  - app2/src/ui/fluid_glass/audio.rs
  - app2/src/ui/fluid_glass/audio/loopback.rs
  - app2/src/media_session.rs
  - app2/src/storage/vault.rs
  - .github/workflows/windows.yml
  - .github/workflows/linux-macos.yml
  - scripts/Select-Desktop-Source.sh
  - scripts/Build-Desktop-Release.sh
  - scripts/Check-Desktop-Release.sh
  - scripts/Check-Installed-Debian-Torrent.sh
  - android/app/build.gradle.kts
  - android/tv/build.gradle.kts
  - android/settings.gradle.kts
  - android/app/src/main/AndroidManifest.xml
  - android/tv/src/main/AndroidManifest.xml
  - android/app/src/main/java/io/github/starsinc1708/mediadeka/MainActivity.kt
  - android/app/src/main/java/io/github/starsinc1708/mediadeka/LocalLibrary.kt
  - android/app/src/main/java/io/github/starsinc1708/mediadeka/PlaybackService.kt
  - android/tv/src/main/java/io/github/starsinc1708/mediadeka/tv/JellyfinClient.kt
  - android/tv/src/main/java/io/github/starsinc1708/mediadeka/tv/JellyfinSessionStore.kt
  - android/tv/src/main/java/io/github/starsinc1708/mediadeka/tv/TvPlaybackService.kt
  - android/tv/src/main/java/io/github/starsinc1708/mediadeka/tv/TvUi.kt
  - experiments/android-platform-inventory/verify_android_contract.py
depends_on:
  - media.desktop-sound
  - media.android-playback
  - media.android-tv
  - media.android-cast
  - media.dlna-output
  - integrations.spotify-connect
  - runtime.executors
related:
  - media.local-library
  - media.local-video
  - decision.device-sync
---

# TIM-49: платформы и устройства

Исследование фактической матрицы платформ, устройств вывода и честности
capability-флагов. Живые устройства не проверялись.

## Проверенная база

- `main` `eb3cfe4f`; Rust 1.100.0, edition 2024.
- Desktop: Windows x64 (`x86_64-pc-windows-msvc`), Linux x64
  (`x86_64-unknown-linux-gnu`), macOS arm64 (`aarch64-apple-darwin`).
- Android: телефон `minSdk 26`, TV `minSdk 26`, оба на Media3 1.9.4.
- Целевые пакеты собираются в CI; Android-модули в desktop CI не входят.

## Матрица платформ

| Возможность | Windows x64 | Linux x64 | macOS arm64 | Android 8+ | Android TV |
| --- | --- | --- | --- | --- | --- |
| UI | GPUI + Fluid Glass | GPUI + Wayland/X11 | GPUI + Metal | Android Views, Fluid Glass tokens | Android Views, D-pad |
| Декодирование | libmpv-2.dll | libmpv.so.2 | встроенный libmpv | ExoPlayer/Media3 | ExoPlayer/Media3 |
| Аудиовыход | WASAPI | PulseAudio/PipeWire/ALSA | CoreAudio | AudioTrack/audio focus | AudioTrack/audio focus |
| Системная медиасессия | WinRT Media Control | MPRIS/D-Bus | Now Playing/remote commands | MediaSession | MediaSession |
| Локальная медиатека | папки + SQLite | папки + SQLite | папки + SQLite | MediaStore | Jellyfin |
| Наблюдение за папками | `ReadDirectoryChangesW` | нет нативного watcher | нет нативного watcher | нет | нет |
| FFT/волна в UI | WASAPI process loopback | `Unavailable` | `Unavailable` | нет | нет |
| Выбор аудиоустройства | libmpv | libmpv | libmpv | системный | системный |
| DLNA-рендерер | да | да | да | нет | нет |
| Google Cast | нет | нет | нет | да, relay | нет |
| Spotify Connect | да | да | да | нет | нет |
| Soloist | да | да | да | нет | нет |
| Видео | отдельное окно | отдельное окно | отдельное окно | нет | нет |
| Провайдеры | все шесть | все шесть | все шесть | нет | Jellyfin |
| Хранилище секретов | Credential Manager | keyring/libsecret | Keychain | Учётных данных сервисов нет | Android Keystore, AES-GCM |

## TIM-104: покрытие настольных пакетов

Аудит 2026-12-11 UTC относится к публичному дереву
[`3a592f30b943b631cee6a002928cdf8fb09f4d42`](https://github.com/starsinc1708/mediadeka/tree/3a592f30b943b631cee6a002928cdf8fb09f4d42)
(`4b9c599afa8ef9f3f6d22fe0b972712452716543`) ветки
`implementation/linear-github-issues`. В нём есть предыдущие Windows и
Unix точки, но ни одна из них не имеет того же итогового дерева.
[Windows push этого SHA](https://github.com/starsinc1708/mediadeka/actions/runs/48678909093):
все три задания пропущены; по этому SHA не найдено PR/dispatch-прогонов с
Linux/macOS пакетами. `main` `71d881f21d77fd7062d615f442a64731d2f5bf6d`
не содержит этот кандидат; его [проверка merge](https://github.com/starsinc1708/mediadeka/actions/runs/48547999404/job/149157180708)
относится к другому дереву PR №114.

| Пакет и точка | Доказанное на этой точке | Что не подтверждено |
| --- | --- | --- |
| Windows x64 paired Preview, `73c097e84a972dc1dda615cc03f9c62c2b2b2439` | [Windows job](https://github.com/starsinc1708/mediadeka/actions/runs/48667118562/job/149583101385) подтверждает статический worker, авторский FLAC, импорт и штатный libmpv. [ZIP](https://github.com/starsinc1708/mediadeka/actions/runs/48667118562/artifacts/16466399818), внутренний SHA-256 `b7ee552f80b87191696239fc2cef4d07bf67f3302fa562cc551d6b27a5be7f4e`. Windows Server 2025 x64 10.0.26100 и Rust `1.100.0`. | Гостевой ввод и wide-приёмка не прошли; чистая клиентская Windows и пакет на `3a592f30` — NOT VERIFIED. Хеши EXE и разбор GUI принадлежат [TIM-126](../quality/beta-release-readiness.md#tim-126-аудит-windows-preview). |
| Ubuntu x64 обычный DEB, `f51fa967cd8c2efcc49dc1f917d92f4f611b0c8b` | [Linux job](https://github.com/starsinc1708/mediadeka/actions/runs/48662842520/job/149568258419) собрал пакет на Ubuntu 24.04.5, Rust `1.100.0`, bundled libmpv `0.40.0`; 1255 библиотечных тестов прошли, 60 пропущены. Smoke проверяет извлечённый EXE под Xvfb/X11, PulseAudio с ненулевым синтетическим сигналом, Jellyfin loopback, видео и seek. [Actions-архив](https://github.com/starsinc1708/mediadeka/actions/runs/48662842520/artifacts/16463603973), SHA-256 внешнего ZIP `3acb6f35dfa36df13d3c509d91251658bfa9a4479efb71b06f0dccb92aa4e445`. | Это не установка через APT на чистой Ubuntu, не Wayland или реальный PipeWire/ALSA; worker отсутствует в обычном DEB. Итоговый Linux-пакет — NOT VERIFIED. |
| Debian 13 amd64, специальный DEB с worker, `3c7787873d073703807ac5d056a4d0b78e0dbe4e` | [PR №121, job](https://github.com/starsinc1708/mediadeka/actions/runs/48600683038/job/149345771497), строки 5666–5729 и 5768–5785: контрольная сумма DEB проверена, `apt-get` установил `0.2.1~preview+debian13`; непривилегированный сценарий Xvfb запустил EXE из `/usr/lib/mediadeka`, получил оба авторских FLAC и сверил опубликованные байты. Rust `1.100.0`, GNU C++ `14.2.0`, системный `libtorrent-rasterbar2.0t64=2.0.11-1`. EXE `4ffebbd02f4edd4da1072f7a8e7b15d9679f1b904a2b984efc3652d6d23f7ab6`; worker `9541499637d2835ae215c2dc52c2259ad44a17036817aaac0604971f3fb65d2c`. [Actions-архив](https://github.com/starsinc1708/mediadeka/actions/runs/48600683038/artifacts/16433850216), внешний SHA-256 `d9f61fed914fde121360e7c3942b37d832d6443418bd78d3a7956d43aa77da3c`. | Доказан импорт ранее поставленного в очередь альбома, не управление загрузкой с экрана и не воспроизведение звука в этом job. Debian job на `f51fa967` был skipped. Актуальный paired Debian — NOT VERIFIED. |
| macOS arm64 обычный ZIP, `f51fa967cd8c2efcc49dc1f917d92f4f611b0c8b` | [macOS job](https://github.com/starsinc1708/mediadeka/actions/runs/48662842520/job/149568258797): macOS 15.8.2 (24H232), Rust `1.100.0`, Xcode 16.4 (16F6), Metal `32023.620`, bundled libmpv `0.40.0`; 1249 библиотечных тестов прошли, 59 пропущены. Проверены целостность .app, нативное окно, software video и seek, CoreAudio на BlackHole; измерения PCM-пика нет. [Actions-архив](https://github.com/starsinc1708/mediadeka/actions/runs/48662842520/artifacts/16464164127), внешний SHA-256 `893e6cb8fa1cacd27db08b50836e0223c35af1960b3cc8c5fbfbc5e97e8a05d5`. | Ad hoc проверка не доказывает Developer ID/notarization. Полный нативный UX, реальный звуковой выход и текущий ZIP — NOT VERIFIED. Worker не включён в .app; в скрипте не предусмотрен paired macOS ZIP. |

SHA-256 внешнего архива Actions не является SHA-256 внутреннего DEB/ZIP.
Linux/macOS логи подтверждают `sha256sum -c`/`shasum -c`, но не выводят само
значение внутреннего пакета. Для него использовать вложенные файлы
`SHA256SUMS-linux-x64.txt`, `SHA256SUMS-linux-x64-debian13.txt` и
`SHA256SUMS-macos-arm64.txt` из соответствующего архива; полные Unix
артефакты в этом аудите не скачивались. Для повторного прогона сначала
сверить строку `Package source`: CI использует SHA головы PR только при
совпадении дерева checkout, иначе пакет относится к объединённому дереву.

На одном будущем кандидате отдельно проверить MusicScope, ввод/фокус,
локальный звук и видео, чистый и обновлённый профиль с откатом, keyring/Keychain,
ручную установку/обновление и отсутствие ложной доступности FFT вне Windows.
Сборка, CI, нативные устройства и новая публикация в рамках аудита не запускались.

## TIM-105: статус Android и Android TV по коду

Проверен публичный срез [`74b3f708`](https://github.com/starsinc1708/mediadeka/commit/74b3f7080370804d87f1ba4e54033d6c5243981d). Метки:
**в коде** не означает запуск, **не реализовано** не означает API-запрет,
**не проверено** не означает отказ. Это уточнение мобильных колонок, не
переоценка desktop. [TIM-105](https://linear.app/timofey-argus/issue/TIM-105/android-i-android-tv-razvit-sushestvuyushie-klienty-i-obshie-kontrakty)
· [Issue #7](https://github.com/starsinc1708/mediadeka/issues/7)
· [Issue #8](https://github.com/starsinc1708/mediadeka/issues/8).

| Граница | Телефон `:app` | Телевизор `:tv` |
| --- | --- | --- |
| APK и UI | `io.github.starsinc1708.mediadeka`, Android Views, MediaStore, системная навигация | `io.github.starsinc1708.mediadeka.tv`, Android Views, `LEANBACK_LAUNCHER`, без требования touchscreen, D-pad. Leanback здесь категория/feature, не зависимость на Leanback UI. |
| Модели источников | [`LocalTrack`](https://github.com/starsinc1708/mediadeka/blob/74b3f7080370804d87f1ba4e54033d6c5243981d/android/app/src/main/java/io/github/starsinc1708/mediadeka/LocalLibrary.kt) → `MediaItem`, `content://media/<volume>/audio/media/<id>` как ID. `LocalCatalog`: группировка альбомов/артистов; обложки и локальные TXT/LRC. Не `CatalogId`, не серверный ID. | [`JellyfinTrack`](https://github.com/starsinc1708/mediadeka/blob/74b3f7080370804d87f1ba4e54033d6c5243981d/android/tv/src/main/java/io/github/starsinc1708/mediadeka/tv/JellyfinClient.kt) → `MediaItem`, ID в контексте сервера/пользователя; только `Items` с `includeItemTypes=Audio` и `Audio/{id}/stream?static=true`. Каталог, поиск/пагинация, очередь, крупный экран. Сезоны, эпизоды, видео и «Продолжить просмотр» не реализованы. |
| Жизненный цикл | [`PlaybackService`](https://github.com/starsinc1708/mediadeka/blob/74b3f7080370804d87f1ba4e54033d6c5243981d/android/app/src/main/java/io/github/starsinc1708/mediadeka/PlaybackService.kt): один ExoPlayer/MediaSession, audio focus, noisy/wake, `MediaController` на время видимости; очередь в памяти активного сервиса. Восстановление после смерти процесса не реализовано. Local доступен без интернета при сохранённом разрешении и файле; нет скачивания удалённого каталога или зеркала. | [`TvPlaybackService`](https://github.com/starsinc1708/mediadeka/blob/74b3f7080370804d87f1ba4e54033d6c5243981d/android/tv/src/main/java/io/github/starsinc1708/mediadeka/tv/TvPlaybackService.kt): один ExoPlayer/MediaSession, те же системные audio hooks, состояние очереди в памяти, очистка при потере/смене Jellyfin-сессии. Позиция при паузе в текущей сессии, не постоянное «Продолжить»; offline-кэша/импорта/загрузок нет. |
| Границы доступа | Локальные `READ_MEDIA_AUDIO` (API 33+) / `READ_EXTERNAL_STORAGE` до 32; добавлять записи может приложение, URI должен быть MediaStore audio. Системные/уведомительные контроллеры получают транспортные команды, не право подставить медиаданные. MediaStore и отдельный SAF-доступ к тексту не являются профилем провайдера; vault токенов не нужен. | Неэкспортируемый сервис; добавление только своим контроллером и для URI текущего Jellyfin. [`JellyfinSessionStore`](https://github.com/starsinc1708/mediadeka/blob/74b3f7080370804d87f1ba4e54033d6c5243981d/android/tv/src/main/java/io/github/starsinc1708/mediadeka/tv/JellyfinSessionStore.kt) хранит одну сессию в `AtomicFile` под `noBackupFilesDir`, AES-GCM/Keystore; пароль только при входе, токен в заголовке после проверки запроса, не в URI. Ответы каталога проверяют поколение и текущую сессию. |
| Сеть и внешние устройства | Cast SDK выводит разрешённый локальный файл через временный relay, не добавляет каталог, аккаунт, TV-приложение или Sync. Физический приёмник не подтверждён в этом срезе. | Отдельный прямой Jellyfin-клиент, без DLNA/Cast-приёмника/desktop relay. Обычная сеть Jellyfin обязательна для каталога и аудио; отказ или истечение сессии не превращать в доступный offline-файл. |
| Общие контракты | `android/shared-ui` делит ресурсы, цвета, шрифт и значок, не хранение, модель аккаунта, MediaSession или очередь. Такой же принцип владения сессией не означает одну сессию на два APK. | Никакого подключения к desktop MusicScope/Sync в обоих APK; [ADR-019](../decisions/ADR-019-device-sync.md) не переносит секреты, очереди, пути, медиа и не заменяет локальное хранилище мобильных пользовательских данных. |

Оба модуля: Kotlin 2.2.21, AGP 8.13.2, Gradle wrapper 8.13, Java/Kotlin
JVM 17, minSdk 26, compile/target 36, Media3 1.9.4. `:app` использует
Cast Framework 22.1.0; `:tv` — Media3 OkHttp datasource. В GitHub нет
отдельного Android workflow; desktop CI не является приёмкой APK.

### Решения по дочерним задачам

- **GO TIM-161 независимо от TV и TIM-61/102.** Сначала подтверждать
  существующий Local: два разрешённых трека, авиарежим без Cast,
  фон/lockscreen/уведомление, восстановление контроллера после создания
  активности и различие между живым сервисом и завершением процесса.
  Отозвать разрешение на тестовом профиле и проверить честное состояние.
  Именованные пространства, провайдеры, постоянная очередь и загрузки —
  **NO-GO как принятая возможность**. Ввести новые модели только отдельным
  контрактом и после воспроизведённого пробела, не копировать desktop Store.
- **GO TIM-162 независимо от телефона и TIM-61/102.** Существующий
  аудиосценарий Jellyfin: пульт/IME/назад, два синтетических трека, поиск и
  следующая страница, очередь/перемотка, временный сбой и 401 на изолированном
  тестовом сервере, остановка/очистка на выходе. После baseline можно
  спроектировать добавочный read-only каталог сериалов с отдельными
  Season/Episode/Resume контрактами и образом с тестовым видео. Пока
  нативно не подтверждено и **NO-GO заявлять поддержку** сезонов/эпизодов,
  «Продолжить просмотр», общего desktop resume или управления Cast/DLNA.
- **Только после этих срезов:** если понадобится общий идентификатор,
  хранить происхождение и scope, не приравнивать `MediaStore` URI, Jellyfin
  ID и desktop `CatalogId`; статус unknown/offline должен иметь причину и
  не транслировать недоступное действие. Синхронизация пользовательских данных
  остаётся отдельно; пароль, токен, URI аудио, очередь и live-позиция не
  переходят между устройствами. Никаких обязательных внешних сервисов.

### Проверка и блокеры

Запущен только `python3 experiments/android-platform-inventory/verify_android_contract.py`:
сверка манифестов, Gradle, границ медиа и моделей с исходниками. Unit fixtures
уже есть (`LocalLyricsTest`, `CastPlaybackRouteTest`, `CastMediaRelayTest`,
`JellyfinClientTest`), но сборка, lint, юнит-тесты, установка APK,
эмуляторы, живой Jellyfin и физическое устройство в этом срезе не запускались. Облако видит
JDK 21, не видит `adb`, `emulator`, `sdkmanager`, `ANDROID_HOME` и
`ANDROID_SDK_ROOT`; SDK/образа не скачивались. Для будущей приёмки нужны
готовые cloud SDK/API 36 и раздельные phone/TV образы либо разрешённые
устройства плюс тестовый Jellyfin. [Блокеры и аппаратная граница](../USER-ACTIONS.md#android-и-android-tv-устройства-для-приёмки).

## Ключевые расхождения

### 1. Наблюдение за папками на Linux/macOS

На Windows используется `ReadDirectoryChangesW` с буфером 64 KiB,
дебаунсом 400 мс и полным сканом каждые 10 минут. На остальных
платформах `DirectoryWatch::open` возвращает `None`, поэтому после
каждого полного скана `next_scan` выставляется в `FALLBACK_SCAN` — 2
секунды. Это не «10 минут» из спецификации локальной медиатеки:
при недоступном watcher приложение пересканирует папку каждые 2 секунды.

Последствия: постоянный дисковый ввод-вывод, пробуждение CPU, риск
разряда батареи и конкуренция с воспроизведением. Для видео это
особенно дорого. Нужен либо нативный watcher (inotify/FSEvents), либо
явная политика polling с backoff и документированным интервалом.

### 2. FFT и аудиореактивный фон

`fluid_glass/audio/loopback` собран только под Windows и использует
WASAPI application loopback. На Linux/macOS `PlaybackCapabilities::fft`
равен `Unavailable`, и волна не рисуется. Это честно, но продуктовая
спецификация говорит о «RMS-следах» без платформенной оговорки. Нужно
либо принять ограничение в UI, либо добавить безопасный источник
сигнала на macOS/Linux.

### 3. Android — отдельный клиент, а не порт

Телефон читает `MediaStore`, не подключает провайдеров и не
синхронизирует очередь с desktop. TV подключается только к Jellyfin.
Это осознанное разделение, но его нельзя описывать как «Mediadeka на
всех устройствах» с полным паритетом.

### 4. Устройства вывода

- DLNA: обнаружение и управление рендерером, возврат на системный
  вывод; внешний рендерер не использует локальные FFT/DSP/эквалайзер.
- Google Cast: только Android, временный HTTP relay для локальных
  файлов, граница доверия LAN.
- Spotify Connect: управление сессией Spotify отдельно от очереди.
- Soloist: внешний процесс, системный выход, управление по WebSocket.

### 5. DPI, окно и мониторы

Спецификация требует 100% и 150% DPI, минимальное окно 800×400 DIP,
проверки 1920×1080 и 800×400. Перенос окна между мониторами с разным
DPI не подтверждён; физический D3D11 device loss не подтверждён.

## Варианты

| Вариант | Плюсы | Минусы | Вывод |
| --- | --- | --- | --- |
| Оставить как есть и задокументировать | Ноль работы | Linux/macOS постоянно сканируют папки; ложные ожидания по FFT | Минимум |
| Нативный watcher на Linux/macOS | Корректная инкрементальность, экономия IO | Новые зависимости (`notify` или прямые inotify/FSEvents), тесты | Рекомендуется |
| Единый polling с backoff | Просто, кроссплатформенно | Задержка обнаружения, всё равно IO | Временный fallback |
| FFT на всех платформах через PCM-tap | Паритет визуализации | Меняет аудиотракт, задержка, сложность | Отложить |
| Android как полноценный клиент провайдеров | Паритет | Большой объём, отдельный продукт | Отклонить в текущем цикле |

## Критерии

1. Core playback и локальная медиатека работают на всех трёх desktop
   платформах.
2. Capability-флаги не обещают больше, чем есть: `Unknown` допустим,
   ложный `Available` — нет.
3. Наблюдение за папками не сканирует библиотеку каждые 2 секунды.
4. Мобильные клиенты не обязаны повторять desktop-функции.
5. Устройства вывода деградируют предсказуемо: потеря рендерера
   возвращает звук на компьютер с последней позиции.
6. Сборка и проверки платформы воспроизводимы в CI.

## Рекомендуемое решение

1. Зафиксировать матрицу платформ как контракт в спецификации
   возможностей; убрать из UI ложные ожидания по FFT на не-Windows.
2. Исправить watcher: на Linux — inotify, на macOS — FSEvents, с общим
   интерфейсом и fallback на polling 10 минут, а не 2 секунды.
3. Оставить Android телефон и TV отдельными клиентами. Не добавлять
   провайдеров на TV, пока Jellyfin-сценарий не стабилен.
4. Для устройств вывода сохранить текущие границы: DLNA, Cast, Spotify
   Connect и Soloist не входят в локальный DSP-тракт.
5. Добавить проверки: папка на Linux/macOS, смена устройства,
   отключение рендерера, перенос окна между мониторами с разным DPI.

## Риски

- `notify`/inotify/FSEvents добавляют зависимости и различия в
  семантике событий; нужен общий контракт `FolderChange`.
- Частый polling на Linux/macOS может маскировать ошибки watcher и
  создавать нагрузку; после исправления убрать 2-секундный fallback.
- FFT через loopback может захватывать чужой звук; текущая привязка к
  pid это ограничивает, но политика приватности должна быть явной.
- Android TV без D-pad-фокуса на новых элементах ломает навигацию.
- Мультимониторный DPI остаётся неподтверждённым.

## Открытые вопросы

- Нужен ли FFT/визуализация на Linux и macOS как продуктовая функция.
- Должен ли Android-телефон синхронизировать очередь с desktop.
- Нужна ли поддержка ARM Linux/Windows и Intel macOS.
- Нужен ли Cast на desktop.
- Какой минимальный набор устройств вывода считается обязательным.

## NOT VERIFIED

- Поведение inotify/FSEvents на сетевых дисках и больших деревьях.
- Влияние 2-секундного скана на батарею и температуру на Linux/macOS.
- Перенос окна между мониторами с разным DPI.
- Физический D3D11 device loss и восстановление.
- Работа WASAPI process loopback в exclusive mode.
- Фактическое шифрование, восстановление и удаление сеанса в Android Keystore
  на эмуляторе/устройстве (реализация TV сверена по коду).
- Полный паритет Android TV с Jellyfin API.

## Следующий шаг

Создать issue на watcher Linux/macOS с воспроизведением: подключить
папку, измерить частоту сканов и IO за 10 минут. Параллельно добавить
в UI явное состояние `fft = Unavailable` и обновить матрицу платформ в
спецификации.
