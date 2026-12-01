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
- Jellyfin playback URL с `api_key` локализован в `jellyfin::track_stream`.
  На Windows-сборке токен передаётся только заголовком
  `Authorization: MediaBrowser Token="…"` в
  per-file опциях libmpv и отсутствует в URL; это канонический заголовок
  Jellyfin, тогда как legacy `X-Emby-Token` удалён в Jellyfin 12 и, кроме
  того, пересылается libmpv через редирект. На остальных платформах
  сохраняется `api_key`, пока тот же redirect-тест не подтвердит изоляцию
  заголовка в системном libmpv. Токен проверяется до воспроизведения, URL не
  сохраняется в модели плейлиста и не логируется.
- Заголовок авторизации Jellyfin действует только на текущий файл mpv:
  следующий источник загружается без него.
- OAuth client id — публичная идентичность, не секрет.
- OAuth redirect URI Spotify и Last.fm принимается только как loopback HTTP
  с явным портом; пользовательские данные в URI, query и fragment
  отклоняются.
- HTTP-клиент использует rustls; ослабление TLS или проверки сертификатов
  отсутствует. Jellyfin по-прежнему допускает `http://` для локального
  сервера по требованиям сценария.
- Отключение аккаунта удаляет credential и связанный аудиокэш.

## Known Debt

- На Linux и macOS Jellyfin по-прежнему кодирует токен в URL: per-file
  заголовки libmpv проверены только на Windows-сборке libmpv с libcurl.
  Условие снятия — тот же redirect-тест с системным libmpv, показывающий
  заголовок на исходном origin и его отсутствие на цели редиректа.
- `cargo audit` выполняется только при установленном инструменте.
- Пароль Jellyfin передаётся в теле `Users/AuthenticateByName` по адресу
  сервера; для удалённого сервера TLS обязателен на стороне пользователя.

## Implementation

- `app2/src/storage.rs`
- `app2/src/storage/vault.rs`
- `app2/src/storage/connection_lock.rs`
- `app2/src/providers/jellyfin/playlist.rs`
- `app2/src/soloist/daemon/key.rs`

## Verification

- `playback::tests::mpv_keeps_authorization_at_the_redirect_origin` — на
  Windows-сборке libmpv заголовок приходит на исходный origin и отсутствует
  на цели 302. Тест opt-in (`--ignored`), требует `libmpv-2.dll`.
- `providers::jellyfin::tests::a_stream_token_is_not_exposed_in_the_url_on_windows`
  — URL не содержит `api_key`, заголовок содержит токен, отмена проверяется.
- `providers::spotify::tests::the_redirect_uri_stays_on_loopback_http` —
  допустимые и отклонённые redirect URI.
- `storage::vault::tests` — round-trip Windows Credential Manager, приватность
  Unix-каталога и базы.

## Constraints

- Не добавлять секреты в отслеживаемые файлы и Git-историю.
- Не ослаблять TLS и проверку сертификатов.
