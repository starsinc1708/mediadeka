---
id: integrations.authentication
status: implemented
type: architecture
sources:
  - app2/src/providers.rs
  - app2/src/providers/yandex/auth.rs
  - app2/src/providers/spotify.rs
  - app2/src/providers/spotify/catalog_session.rs
  - app2/src/providers/soundcloud/account.rs
  - app2/src/providers/opensubsonic.rs
  - app2/src/state.rs
  - app2/src/state/recovery.rs
  - app2/src/state/recovery/connection.rs
  - app2/src/providers/soundcloud/account.rs
  - app2/src/state/transitions.rs
  - app2/src/state/maintenance.rs
  - app2/src/ui/login.rs
  - app2/src/storage.rs
  - app2/src/storage/connection_lock.rs
  - app2/src/storage/credential_cleanup.rs
  - app2/src/music/spotify_access.rs
  - app2/src/ui/connections/yandex.rs
depends_on:
  - integrations.provider-contract
  - integrations.http-transport
  - security.credentials
  - runtime.executors
used_by:
  - cache.architecture
  - integrations.opensubsonic
related:
  - decision.credential-rotation
---

# Авторизация и ротация токенов

## Responsibility

Не терять ротированный refresh-токен, если вторичная проверка профиля
завершилась ошибкой, отменой или закрытием представления.

## Contracts

```rust
pub fn restore(
    provider: ProviderId,
    previous_profile: &Profile,
    credentials: &mut Credentials,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError>;

pub(crate) fn renew(
    session: &mut Session,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError>;
```

При обмене OAuth-токена Spotify или Яндекс Музыки `providers::restore`
и `providers::renew` меняют переданные credentials перед запросом профиля.
`state::recovery::restore_connection_with_receipt` читает действующую
привязку и credentials на пуле БД, проверяет сессию на сетевом пуле и
завершает условную запись на пуле БД. Новый грант сохраняется и при
совпадающих профиле и возможностях. Повторный запуск в том же профиле
читает зафиксированную ссылку из SQLite и грант из vault.

Отмена, замеченная до начала сетевого этапа, прекращает восстановление
до запроса. После начала этого этапа общий исполнитель ведёт операцию
до фиксации полученной ротации даже при снятии ожидающей задачи или при
отмене либо временной ошибке проверки профиля. При успешной записи
привязка результата содержит новый `credential_ref`. Если запрос потерял
владельца или привязка изменилась, его ответ отбрасывается.
При `SQLITE_BUSY`, `SQLITE_LOCKED` или таймауте блокировки очистки
хранилища полученный грант и файловая блокировка сохраняются между
попытками записи, пока работает процесс. Задержка между попытками растёт
от 25 мс до 1 с и выполняется вне блокирующих пулов. Операция завершается
при записи, отзыве, смене привязки или ошибке, не относящейся к ожиданию
блокировки. При неизменившихся credentials достаточно трёх попыток.

## Invariants

- Успешный обмен не может быть отменён последующей ошибкой профиля.
- `confirm_profile` не уничтожает действующую сессию.
- Сохранение условно по старому `credential_ref`: конкурентный writer с более
  новым грантом не перезаписывается.
- `ErrorKind::Revoked` помечает действующую привязку отозванной и удаляет
  сохранённые снимки Home и каталога. Запоздалый отзыв относится к прежнему
  `credential_ref`. Явное переподключение создаёт действующую привязку.
- Хранилище браузера SoundCloud может содержать cookie другого аккаунта.
  Замена credentials допускается только после подтверждения того же
  профиля запросом `/me`. После получения cookie эта проверка завершается
  даже при отмене ожидания. При временной ошибке новый cookie остаётся
  в браузерном хранилище для следующей попытки.
- Проактивное обновление выполняется за 5 минут до истечения.
- Повторный refresh не выполняется, если срок действия ещё не подошёл.
- В одном процессе обмен сериализуется по refresh-токену: ожидающий получает
  результат первого обмена (окно 60 с) и не отправляет второй запрос.
- Восстановление Spotify, Яндекс Музыки и SoundCloud берёт файловую
  блокировку площадки в каталоге профиля до повторного чтения привязки и
  удерживает тот же объект до завершения условной записи. Ожидание файла
  использует таймер с дедлайном 2 с и интервалом до 25 мс вне сетевого и
  сессионного пулов. Библиотечные операции
  Spotify используют ту же блокировку Spotify.
- Вход, подключение, переподключение и отключение Яндекс Музыки меняют
  привязку под той же файловой блокировкой, что и запись видимости плейлиста
  и отмена скрытия в рекомендациях. Если блокировка остаётся занята, смена
  привязки завершается с предложением повторить действие. Сетевая операция
  под блокировкой проверяет ожидаемую привязку и сохранённый признак отзыва,
  читает credentials и держит блокировку до завершения запроса записи.
  Смена привязки использует асинхронный захват и освобождает блокировку
  до запроса Home и возможного восстановления подключения.
- После чтения vault восстановление сверяет исходный `Account` с текущей
  привязкой до сетевого запроса. При смене привязки запрос завершается
  ошибкой изменившегося аккаунта. Условная запись по `credential_ref`
  также проверяет смену привязки после сетевого запроса. Транзакция выбора
  подключённого аккаунта сверяет `credential_ref` и признак отзыва с
  результатом восстановления перед сохранением маршрута. Перед выдачей
  предварительного снимка Home проверяется та же привязка без признака отзыва.
- Первый запрос Home после входа или переподключения Spotify получает
  зафиксированную привязку аккаунта. Менеджер сеансов каталога переиспользует
  сессию в пределах каталога профиля, идентификатора аккаунта,
  `credential_ref` и client ID. Хранилище передаёт менеджеру проверку
  текущей привязки. Менеджер вызывает её перед открытием или повторным
  использованием сеанса и после чтения. Смена привязки и отзыв закрывают
  устаревшие сеансы. Привязка менеджера существует только в памяти.
- Библиотечные операции Spotify (`likes::contains`/`set`) при `401` один раз
  вызывают `spotify_access::prepare_for_account` с отклонёнными credentials,
  получают актуальную пару account и credentials и повторяют операцию.
  Намерение лайка сохраняется, если повтор
  завершился `Network`/`Cancelled`; `Expired`/`Rejected` удаляют намерение.
  `replay_pending` использует тот же путь после восстановления сессии.
- Устаревший refresh не перезаписывает новые credentials и не возвращает
  отключённый аккаунт: запись условна по старому `credential_ref` и наличию
  `account_source`; после обмена вызывающий перечитывает текущую пару.
  Автоматическая ротация также атомарно отвергает отозванную прежнюю
  привязку. До обмена и при отсутствии ротации проверяется отзыв текущей
  привязки; это не отменяет уже начатый сетевой запрос при позднем отзыве.

## Разрешение Spotify на перенос обложки

OAuth PKCE запрашивает `ugc-image-upload` в дополнение к действующим
разрешениям на управление плейлистами. Грант, полученный до добавления
разрешения, обновляется повторным входом. Обложка загружается с разрешённого
публичного CDN, кодируется JPEG и передаётся в Base64 на
`PUT /v1/playlists/{id}/images`. Максимальный размер передаваемого Base64
составляет 256 КБ. [Spotify Add Custom Playlist Cover Image](https://developer.spotify.com/personal/documentation/web-api/reference/upload-custom-playlist-cover).

## Повторная проверка OpenSubsonic

`restore` повторяет проверку по сохранённому паролю или API-ключу.
`tokenInfo` связывает ключ с владельцем. `getUser` возвращает сведения
о запрошенном пользователе, поэтому используется для входа по паролю,
где имя входит в параметры аутентификации. При восстановлении сервер
должен вернуть сохранённое имя. Несовпадение даёт `Expired`. ID профиля
зависит от нормализованного адреса и подтверждённого имени.
[Запросы входа](opensubsonic.md).

## Known Debt

- Файловая блокировка общая для экземпляров с одним каталогом профиля.
  Вызов `providers::renew` сам по себе использует только внутрипроцессную
  координацию. Один грант в разных каталогах профиля требует координации
  на стороне вызывающего кода.

## Data Flow

```mermaid
flowchart TD
    A[Файловая блокировка площадки] --> B[SQLite и vault: прочитать привязку]
    B --> C[HTTP: подтвердить сессию, при необходимости обменять грант]
    C --> D[SQLite и vault: сохранить ротацию условно по исходной привязке]
    D --> E[Освободить блокировку и вернуть результат]
```

## Implementation

- `app2/src/providers.rs`
- `app2/src/providers/yandex/auth.rs`
- `app2/src/providers/spotify.rs`
- `app2/src/providers/soundcloud/account.rs`
- `app2/src/state/recovery.rs`

## Constraints

- OAuth-идентификатор клиента не является пользовательским секретом.
- Приватные credentials хранятся только в vault.
- Обмен меняет credentials в памяти до вторичной проверки профиля.
  Сохранение в vault выполняется с проверкой исходного `credential_ref`.

## Verification

- `providers::renewal_tests::a_recent_exchange_is_reused_for_the_same_refresh_token`
  — повторное использование обмена без сети.
- `providers::yandex::auth::tests::device_grant_recovery_through_http` —
  устройство, отказ, отмена и повторное открытие профиля после ротации с
  прежним профилем и прежними возможностями.
- `state::recovery_tests::recovery_rejects_an_account_snapshot_after_its_binding_is_replaced`
  — чтение актуальных credentials со старым `Account` отклоняется перед сетью.
- `yandex_mutations_share_connection_order_with_disconnect_and_reconnect` —
  локальный HTTP-сервер останавливает проверку плейлиста или профиля до
  запроса записи. Отключение и переподключение проверяются через штатные
  запросы состояния. Тест также проверяет отказ записей с устаревшей или
  отозванной привязкой.
- `music::likes::tests::spotify_like_refreshes_once_after_a_rejected_access_token`
  — один refresh после 401, повтор записи и сохранение ротированных токенов.
- `music::spotify_access::tests::another_process_reuses_the_rotated_grant_after_waiting_on_the_exchange`
  — межпроцессная библиотечная ротация.
- `music::spotify_access::tests::discards_a_grant_when_the_account_is_disconnected_during_the_exchange`
  — отключение во время обмена не возвращает аккаунт.

- `music::spotify_access::tests::revoked_during_refresh_never_restores_the_binding`
  и `revoked_access_is_rejected_before_and_after_unchanged_refresh` —
  отзыв до или во время обмена не возрождает сохранённую привязку.
