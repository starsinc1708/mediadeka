---
id: integrations.soloist
status: implemented
type: architecture
sources:
  - app2/src/soloist.rs
  - app2/src/soloist/pairing.rs
  - app2/src/soloist/daemon.rs
  - app2/src/soloist/daemon/key.rs
  - app2/src/soloist/pairing/process.rs
  - app2/src/soloist/install.rs
  - app2/src/soloist/install/signature.rs
  - app2/src/soloist/install/unix.rs
depends_on:
  - gui.localization
  - security.credentials
used_by:
  - media.desktop-sound
  - quality.user-actions
related:
  - integrations.spotify-connect
---

# Spotify Soloist

## Responsibility

Установить нативный Soloist, выполнить сопряжение и запустить локальный
WebSocket-демон для управления воспроизведением Spotify. Soloist
аутентифицирует устройство Spotify Connect, получает и декодирует аудио,
открывает системный аудиовыход.

Сообщения Mediadeka об установке, сопряжении и запуске используют язык
настольного интерфейса. [Язык интерфейса](../gui/localization.md).

## Статус

Soloist — поддерживаемый путь полноформатного воспроизведения Spotify, а не
экспериментальная замена. Внутренняя обработка PCM в аудиодвижке Mediadeka
остаётся отдельной будущей возможностью; её отсутствие не понижает статус
Spotify или Soloist.

## Contracts

```rust
pub(crate) fn command(
    installed: &Installed,
    data: &Path,
    cache: &Path,
    key: &str,
) -> Command;

pub(in crate::soloist) fn prepare_key(
    installed: &Installed,
    data: &Path,
    key: &str,
    cancelled: &AtomicBool,
) -> Result<LaunchKey, String>;
```

## Invariants

- API-ключ передаётся `setup-api-key` через stdin, не через аргументы
  командной строки.
- Ключ пишется в `<data-dir>/credentials/api_key`; `LaunchKey` удаляет файл
  при завершении запуска.
- Демон запускается с `--data-dir`, `--cache-dir`, `--device-name`,
  `--cache-size 256`, `--initial-volume 0`, `--ws 127.0.0.1:0`.
- На Windows процесс привязан к Job Object с `KILL_ON_JOB_CLOSE`.
- Основной запуск приложения владеет демоном и освобождает его вне цикла GPUI.
  При завершении запоздавший воркер не может заменить остановленный процесс.
- Сопряжение читает только маркеры порта и отказа; сырой вывод не логируется.
- Ошибка сопряжения не блокирует остальные площадки.

## Data Flow

```mermaid
flowchart LR
    Key[API key] -->|stdin| Setup[soloist setup-api-key]
    Setup --> File[data-dir/credentials/api_key]
    File --> Daemon[soloist daemon]
    Daemon <-->|команды и события| WS[WebSocket 127.0.0.1]
    WS <--> Mediadeka
    Daemon --> Output[Системный аудиовыход]
```

## Граница аудиовыхода

Soloist выводит звук через WASAPI на Windows, Core Audio на macOS,
PipeWire или PulseAudio на Linux. `--pipewire-device` выбирает узел в
Linux. В справке `--help` двух подписанных сборок Windows x64
(`1.4.0.5` из установленной копии и `2.0.0.4` с CDN Spotify от
4 декабря 2026 года) параметр `--audio-device` принимает идентификатор
устройства WASAPI. CLI и WebSocket API предоставляют управление,
состояние и метаданные. Документированного интерфейса PCM через stdout,
callback или собственный sink в Soloist нет. Spotify публикует
репозиторий с инструкциями и разрешает ссылку на загрузку с CDN.
[Командная строка](https://developer.spotify.com/documentation/soloist/reference/command-line) ·
[WebSocket API](https://developer.spotify.com/documentation/soloist/reference/websocket-api) ·
[Репозиторий Soloist](https://github.com/spotify/soloist) ·
[Условия распространения](https://developer.spotify.com/documentation/soloist#access-and-distribution).

В Mediadeka подготовка Soloist подтверждает доступную сессию. При каждой
новой записи клиент отправляет отдельный `play` с URI и ждёт подтверждения
старта. WebSocket Soloist описывает `get_queue`, `add_to_queue` и команды
повтора, но не предоставляет замены или удаления ранее добавленного
вхождения и не подтверждает непрерывность PCM. Добавление в очередь
демона нельзя использовать для временной подготовки: перестановка в
Mediadeka, смена источника или таймер сна должны отменять такой переход.
Spotify → Spotify и переходы между Soloist и libmpv требуют измерения
на изолированном системном выходе.

Диагностическая проверка Windows использует временную копию профиля для
воспроизведения и отдельную временную БД для записей истории. Внутренние
источники используют `ao=null`. Для проверки воспроизведения Soloist
требуется подтверждённый виртуальный выход и принадлежащий тестовому
процессу демон с нулевым уровнем. Измеряется подтверждение транспорта.
Акустический разрыв требует отдельного измерения.

Начиная с eSDK 3.167.55 Spotify использует Media Delivery вместо PCM
callback. Этот API передаёт медиаданные декодеру партнёра и согласует
перемотку, сброс и завершение потока. Подключение рассчитано на одобренных
производителей устройств и системных интеграторов с соглашениями и
сертификацией Spotify. Spotify также выпустила отдельные настольные
DJ-интеграции по соглашениям с партнёрами. Публичная Developer Policy
ограничивает анализ контента и сведение. Условия для Mediadeka следует
уточнить у Spotify, включая право подать поток в собственный движок и
выполнять локальный FFT или DSP. Общие вопросы о Soloist Spotify
принимает в официальном обсуждении.
[История eSDK](https://developer.spotify.com/documentation/commercial-hardware/implementation/changelog#version-316755) ·
[Media Delivery](https://developer.spotify.com/documentation/commercial-hardware/implementation/guides/media-delivery) ·
[Доступ к eSDK](https://developer.spotify.com/documentation/commercial-hardware/onboarding) ·
[DJ-интеграции](https://newsroom.spotify.com/2025-09-24/dj-software-integration-premium/) ·
[Обсуждение Soloist](https://community.spotify.com/forum/en/discussion/7529090/spotify-soloist-a-new-terminal-based-player-for-headless-and-diy-setups) ·
[Spotify Developer Policy, раздел III](https://developer.spotify.com/policy#iii-some-prohibited-applications).

Web Playback SDK воспроизводит Spotify в браузере и публикует
управление и состояние браузерного плеера. Его публичный API не
выдаёт PCM. Spotify документирует OAuth-разрешение `streaming` для
Web Playback SDK и требует Premium для этой операции.
[Разрешения OAuth](https://developer.spotify.com/documentation/web-api/concepts/scopes#streaming) ·
[Web Playback SDK](https://developer.spotify.com/documentation/web-playback-sdk/reference).

Mediadeka использует закреплённые `librespot-core` и `librespot-protocol`
для сессии, каталога и URI Spotify. В той же ревизии `24495fa` есть
`librespot-playback` с пользовательским `Sink` и выводом в pipe.
Получению PCM предшествует отдельный запрос аудиоключа для файла трека.
Успешная OAuth-авторизация и чтение каталога могут сочетаться с отказом
в выдаче аудиоключа. Такой отказ подтверждён upstream для части аккаунтов,
в том числе Premium. Совместимость с кодом сессии позволяет передать
успешно декодированный поток в аудиодвижок при наличии разрешённого
доступа к аудиоключам. Публичный контракт Spotify для такого доступа
из Mediadeka не подтверждён.
[Ревизия librespot](https://github.com/starsinc1708/mediadeka/commit/24495faf2d056b6eceb2949dcb98904c353d94cf) ·
[Проверка аудиоключей upstream](https://github.com/librespot-org/librespot/issues/1649).

### Актуальность альтернатив на 4 декабря 2026 года

| Клиент | Проверенная ревизия | Результат |
|---|---|---|
| Librespot Rust | [v0.8.0 и dev 15e02e86](https://github.com/librespot-org/librespot/compare/v0.8.0...15e02e86c72d96dd39d548e3749f00abe39ffdde) | Вход по коду устройства и исправления Connect не влияют на серверный отказ в аудиоключе. Открытые PR [#1869](https://github.com/librespot-org/librespot/pull/1869) и [#1878](https://github.com/librespot-org/librespot/pull/1878) меняют обработку отказа и кэш. [#1871](https://github.com/librespot-org/librespot/pull/1871) касается переподключения. |
| go-librespot | [v0.10.7 и master 658a2a07](https://github.com/devgianlu/go-librespot/compare/v0.10.7...658a2a07b4c942f50a4a62e59a7d89b4dd916723) | Исправлены команды Web API и восстановление связи после запроса без ответа. Серверный отказ остаётся отдельно описан в [#279](https://github.com/devgianlu/go-librespot/issues/279). |
| Sonora | [v0.51.1](https://github.com/sonorahq/sonora/blob/v0.51.1/Cargo.lock) | Перешла со своего форка librespot на отдельную реализацию Spotify. Для аккаунтов с ограничением прямого воспроизведения автор рекомендует Soloist. [Переписывание Spotify](https://github.com/sonorahq/sonora/pull/1623#issuecomment-7085152885). |
| Spotifast | [v0.17.3](https://github.com/crmne/spotifast/blob/v0.17.3/Cargo.toml) | Использует форк librespot и рекомендует Soloist при отказе в аудиоключе. Захват вывода в некоторых ОС демонстрирует способ визуализации уже сыгранного сигнала. В Windows конечным выводом владеет Soloist. [Внешний тракт Spotifast](https://github.com/crmne/spotifast/blob/main/docs/_reference/soloist.md). |

Внутреннее воспроизведение Spotify остаётся открытой задачей до
подтверждения допустимого доступа и приёмки на реальном потоке.
[Issue #61](https://github.com/starsinc1708/mediadeka/issues/61).

Mediadeka управляет паузой, перемоткой и громкостью Soloist через
WebSocket. Выход и параметры сигнала Soloist остаются в ведении
демона. Положение трека вычисляется по событиям Spotify Connect.
Перед сменой источника воркер подтверждает, что запись на прежнем
сеансе остановлена или заменена. После выхода из аккаунта Soloist
может перестать отдавать состояние плеера. Тогда воркер завершает
процесс только при наличии сохранённой привязки к дочернему процессу,
который Mediadeka запустила для этого сеанса, и ждёт подтверждения
выхода процесса. При переиспользовании чужого процесса воркер
сохраняет ожидающую остановку и повторяет проверку по WebSocket.
Захват системного выхода не используется для передачи аудио
в Audio Engine. FFT использует уже полученные отсчёты. Когда плеер
подтверждает Soloist как источник звука, Fluid Glass отключает
захват звука для визуализации.
[Контракт настольного плеера](../media/desktop-sound.md).

## Установка и обновление

- Установщик загружает архив с официального CDN Spotify. На Windows x64
  он проверяет формат PE x64 и доверенную подпись Authenticode издателя
  `Spotify AB` перед запуском. На Linux x64 и macOS arm64 он проверяет
  закреплённый SHA-256 архива до распаковки, а формат ELF или Mach-O и
  закреплённый SHA-256 исполняемого файла до `--version`.
- Проверка установленной копии на Linux и macOS допускает текущую и
  предыдущую одобренные сборки и сверяет SHA-256 и версию с манифестом.
  Мастер продолжает работу с доступной установленной копией. При вызове
  установщика текущая копия используется без сети. Для предыдущей сборки
  установщик загружает текущую и заменяет манифест после её проверки.
  При отказе или отмене прежняя копия сохраняется.
- Spotify заменяет архивы по тем же URL. На Linux и macOS контрольные
  суммы архива и извлечённого файла обновляются вместе для каждой
  платформы. `live_desktop_install_from_spotify_cdn` на целевой ОС
  проверяет чистую установку, `--version` и повторное чтение манифеста.
  [Загрузки Soloist](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates#download-archives).

## Implementation

- `app2/src/soloist/daemon.rs`
- `app2/src/soloist/daemon/key.rs`
- `app2/src/soloist/pairing/process.rs`
- `app2/src/soloist/install.rs`
- `app2/src/soloist/install/signature.rs`
- `app2/src/soloist/install/unix.rs`

## Constraints

- Секрет не попадает в командную строку, логи и diagnostics.
