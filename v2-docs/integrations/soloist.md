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
used_by: []
---

# Spotify Soloist

## Responsibility

Установить нативный Soloist, выполнить сопряжение и запустить локальный
WebSocket-демон для воспроизведения Spotify.

Сообщения Mediadeka об установке, сопряжении и запуске используют язык
настольного интерфейса. [Язык интерфейса](../gui/localization.md).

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
    Daemon --> WS[ws.addr + ws.port]
    WS --> Mediadeka
```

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
