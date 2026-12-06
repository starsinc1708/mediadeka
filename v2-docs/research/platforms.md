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
  - android/app/build.gradle.kts
  - android/tv/build.gradle.kts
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
| UI | GPUI + Fluid Glass | GPUI + Wayland/X11 | GPUI + Metal | Compose, Fluid Glass tokens | Compose, D-pad |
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
| Хранилище секретов | Credential Manager | keyring/libsecret | Keychain | Android Keystore? | Android Keystore? |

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
- Android Keystore для хранения секретов (в текущем коде не проверялось).
- Полный паритет Android TV с Jellyfin API.

## Следующий шаг

Создать issue на watcher Linux/macOS с воспроизведением: подключить
папку, измерить частоту сканов и IO за 10 минут. Параллельно добавить
в UI явное состояние `fft = Unavailable` и обновить матрицу платформ в
спецификации.
