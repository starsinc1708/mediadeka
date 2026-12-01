---
id: security.credentials
status: implemented
type: architecture
sources:
  - app2/src/storage.rs
  - app2/src/storage/vault.rs
  - app2/src/storage/connection_lock.rs
  - app2/src/providers/jellyfin/playlist.rs
  - app2/src/soloist/daemon/key.rs
depends_on: []
used_by:
  - integrations.authentication
  - integrations.http-transport
  - integrations.soloist
---

# Учётные данные и границы секретов

## Responsibility

Хранить приватные credentials вне SQLite, не выводить секреты в URL, логи,
командную строку и диагностику.

## Contracts

```rust
vault::write(target, credential) -> Result<()>;
vault::read(target) -> Result<Option<Vec<u8>>>;
remove_credential(target);
```

Windows: Credential Manager. Unix: файл профиля с правами `0600`, каталог `0700`.
Доступ к Windows Credential Manager сериализуется именованным мьютексом
`Local\Mediadeka-app2-vault` с блокирующим ожиданием; профили и процессы
пользователя не соревнуются по таймауту.
`account.credential_ref` связывает строку БД с записью vault; отложенная
очистка — `credential_cleanup`.

## Invariants

- SQLite не хранит access/refresh-токены и пароли.
- Логи и telemetry не содержат заголовков авторизации и тел с токенами.
- Soloist получает ключ через stdin.
- Jellyfin playback URL с `api_key` локализован в
  `jellyfin::track_stream`; токен проверяется до воспроизведения, URL не
  сохраняется в модели плейлиста и не логируется.
- OAuth client id — публичная идентичность, не секрет.
- Отключение аккаунта удаляет credential и связанный аудиокэш.

## Known Debt

- Jellyfin по-прежнему кодирует токен в URL, потому что поток передаётся
  libmpv строкой; переход на HTTP-заголовки требует per-file опций mpv.
- `cargo audit` выполняется только при установленном инструменте.

## Implementation

- `app2/src/storage.rs`
- `app2/src/storage/vault.rs`
- `app2/src/storage/connection_lock.rs`
- `app2/src/providers/jellyfin/playlist.rs`
- `app2/src/soloist/daemon/key.rs`

## Constraints

- Не добавлять секреты в отслеживаемые файлы и Git-историю.
- Не ослаблять TLS и проверку сертификатов.
