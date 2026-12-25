---
id: security.credentials
status: implemented
type: architecture
sources:
  - app2/src/storage.rs
  - app2/src/storage/credential_cleanup.rs
  - app2/src/storage/lidarr.rs
  - app2/src/ui/settings/lidarr.rs
  - app2/src/storage/genius.rs
  - app2/src/storage/listening_integrations.rs
  - app2/src/storage/vault.rs
  - app2/src/storage/connection_lock.rs
  - app2/src/providers/jellyfin/playlist.rs
  - app2/src/providers/opensubsonic.rs
  - app2/src/playback/relay.rs
  - app2/src/soloist/daemon/key.rs
depends_on:
  - persistence.database
used_by:
  - integrations.lidarr
  - integrations.authentication
  - integrations.http-transport
  - integrations.opensubsonic
  - integrations.soloist
  - media.android-tv
  - media.shared-listening
---

# Учётные данные и границы секретов

## Responsibility

Хранить приватные credentials вне SQLite, не выводить секреты в URL, логи,
командную строку и диагностику.

Lidarr подключается в настройках профиля без создания стримингового аккаунта.
Проверка версии и сохранение выполняются по явному действию. Ключ, адрес
сервера и каноническая папка профиля связаны внутри системного хранилища:
перенос ссылки на секрет или подмена адреса в SQLite не переадресует ключ.
В SQLite остаются адрес, необязательная пара папок, поколение и случайная
ссылка на ключ; экспорт резервной копии их не переносит. Смена адреса
требует ввода ключа заново. Отключение отзывает поколение, очищает ссылку
на ключ, но не удаляет импортированные пользователем файлы и плейлист.

## Contracts

```rust
vault::write(target, credential) -> Result<()>;
vault::read(target) -> Result<Option<Vec<u8>>>;
vault::delete(target) -> Result<()>;
```

Windows использует Credential Manager, Linux — Secret Service, macOS — Keychain.
Доступ к Windows Credential Manager сериализуется именованным мьютексом
`Local\Mediadeka-app2-vault` с блокирующим ожиданием; профили и процессы
пользователя не соревнуются по таймауту.
`account.credential_ref`, `genius_connection.credential_ref` и
`listening_connection.credential_ref` связывают строки
[БД](../persistence/database.md) с записями vault.

Запись ссылки и её очистку согласует файловая блокировка профиля
`credential-cleanup.lock`. Запись аккаунта, Genius или скробблера добавляет
новую цель в `credential_staging` до обращения к vault. После проверки записи
одна транзакция публикует новую ссылку, удаляет её из `credential_staging`
и добавляет заменённую ссылку в `credential_cleanup`. Старая сборка, уже
открывшая профиль, видит в `credential_cleanup` только цели к удалению.
При отмене или сбое до commit новый процесс может подобрать незавершённую
цель из `credential_staging`. После commit очистка старой цели идемпотентна.
Операция записи ждёт освобождения файловой блокировки до 2 с. При запуске
очистка пропускает занятый профиль. ОС освобождает блокировку при выходе
процесса, и следующий проход может обработать оставшиеся записи.

`<provider>-connection.lock` координирует использование привязки между
процессами с одним каталогом профиля. Асинхронный путь пробует захватить
файл на дисковом пуле и ждёт повторной попытки вне блокирующих пулов.
Системный guard vault остаётся внутри синхронного `read`, `write` или
`delete`, включая работу со всеми частями записи.

При записи по частям vault сначала сохраняет размер в служебном манифесте.
Завершённый манифест появляется после всех частей. Чтение принимает только
завершённую запись. Очистка обеих форм сначала удаляет части, затем манифест.

## Invariants

- SQLite не хранит access/refresh-токены и пароли.
- Логи и telemetry не содержат заголовков авторизации и тел с токенами.
- Soloist получает ключ через stdin.
- Jellyfin playback URL с `api_key` локализован в `jellyfin::track_stream`.
  На Windows-сборке токен передаётся только заголовком
  `Authorization: MediaBrowser Token="…"` в
  per-file опциях libmpv и отсутствует в URL; это канонический заголовок
  Jellyfin, тогда как legacy `X-Emby-Token` удалён в Jellyfin 12 и, кроме
  того, пересылается libmpv через редирект. На Linux и macOS
  сохраняется `api_key`, пока тот же redirect-тест не подтвердит изоляцию
  заголовка в системном libmpv. Токен проверяется до воспроизведения, URL не
  сохраняется в модели плейлиста и не логируется.
- OpenSubsonic записывает API-ключ или пароль в vault. Запросы к серверу
  передают авторизацию в теле form POST, отключают прокси и следуют общей
  политике транспорта без редиректов. Libmpv получает временный адрес
  loopback. Удалённый адрес, пароль, ключ и производные токены не входят
  в адрес плеера или диагностику. [Контракт OpenSubsonic](../integrations/opensubsonic.md).
- Заголовок авторизации Jellyfin действует только на текущий файл mpv:
  следующий источник загружается без него.
- Клиент Android TV хранит зашифрованный сеанс в своём профиле и передаёт
  токен Jellyfin в заголовке авторизации разрешённых запросов. [Контракт Android TV](../media/android-tv.md).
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
- `app2/src/storage/credential_cleanup.rs`
- `app2/src/storage/genius.rs`
- `app2/src/storage/listening_integrations.rs`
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
  удаления частей незавершённой записи.
- `storage::tests::verified_account_and_vault_survive_restart_and_abort_an_uncommitted_rotation`
  — отказ commit, скрытая от старого очистителя цель при конкурентной ротации
  и удаление старого секрета.
- `storage::tests::credential_recovery_removes_a_secret_abandoned_before_commit`
  — восстановление обеих очередей, включая цель, оставшуюся до публикации ссылки.
- `storage::credential_cleanup::tests::credential_lock_wait_has_a_deadline_across_processes`
  — ограниченное ожидание блокировки, занятой другим процессом.

## Constraints

- Не добавлять секреты в отслеживаемые файлы и Git-историю.
- Не ослаблять TLS и проверку сертификатов.
