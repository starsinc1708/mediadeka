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

## Implementation

- `app2/src/soloist/daemon.rs`
- `app2/src/soloist/daemon/key.rs`
- `app2/src/soloist/pairing/process.rs`
- `app2/src/soloist/install.rs`

## Constraints

- Секрет не попадает в командную строку, логи и diagnostics.
- Официальный бинарник загружается только с CDN Spotify и проверяется по
  SHA-256.
