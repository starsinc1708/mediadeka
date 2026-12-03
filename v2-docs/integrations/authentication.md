---
id: integrations.authentication
status: implemented
type: architecture
sources:
  - app2/src/providers.rs
  - app2/src/providers/yandex/auth.rs
  - app2/src/providers/spotify.rs
  - app2/src/providers/soundcloud/account.rs
  - app2/src/providers/opensubsonic.rs
  - app2/src/state.rs
  - app2/src/state/recovery.rs
  - app2/src/storage/connection_lock.rs
  - app2/src/music/spotify_access.rs
  - app2/src/ui/connections/yandex.rs
depends_on:
  - integrations.provider-contract
  - integrations.http-transport
  - security.credentials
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

`providers::restore` и `providers::renew` обязаны менять переданные
credentials сразу после успешного обмена токена и до запроса профиля.
`state::recovery::restore_connection` сохраняет изменение даже при ошибке.
Успешная сессия сравнивается с credentials, прочитанными из vault до
обмена. При совпадающих профиле и возможностях новый грант всё равно
записывается.

## Invariants

- Успешный обмен не может быть отменён последующей ошибкой профиля.
- `confirm_profile` не уничтожает действующую сессию.
- Сохранение условно по старому `credential_ref`: конкурентный writer с более
  новым грантом не перезаписывается.
- `ErrorKind::Revoked` удаляет аккаунт; прочие ошибки оставляют его.
- Проактивное обновление выполняется за 5 минут до истечения.
- Повторный refresh не выполняется, если срок действия ещё не подошёл.
- В одном процессе обмен сериализуется по refresh-токену: ожидающий получает
  результат первого обмена (окно 60 с) и не отправляет второй запрос.
- Восстановление Spotify, Яндекс Музыки и SoundCloud берёт файловую
  блокировку площадки в каталоге профиля до чтения текущих credentials и
  удерживает её до завершения записи. Библиотечные операции Spotify используют
  ту же блокировку Spotify.
- Вход, подключение, переподключение и отключение Яндекс Музыки меняют
  привязку под той же файловой блокировкой, что и запись видимости плейлиста
  и отмена скрытия в рекомендациях. Если блокировка остаётся занята, смена
  привязки завершается с предложением повторить действие. Сетевая операция
  под блокировкой проверяет ожидаемую привязку и сохранённый признак отзыва,
  читает credentials и держит блокировку до завершения запроса записи.
  Смена привязки ждёт на исполнителе сессии и освобождает блокировку до
  загрузки ленты и возможного восстановления подключения.
- После чтения vault восстановление сверяет исходный `Account` с текущей
  привязкой до сетевого запроса. При смене привязки запрос завершается
  ошибкой изменившегося аккаунта. Условная запись по `credential_ref`
  также проверяет смену привязки после сетевого запроса.
- Библиотечные операции Spotify (`likes::contains`/`set`) при `401` один раз
  вызывают `spotify_access::prepare_after_expired`, заменяют account и
  credentials и повторяют операцию. Намерение лайка сохраняется, если повтор
  завершился `Network`/`Cancelled`; `Expired`/`Rejected` удаляют намерение.
  `replay_pending` использует тот же путь после восстановления сессии.
- Устаревший refresh не перезаписывает новые credentials и не возвращает
  отключённый аккаунт: запись условна по старому `credential_ref` и наличию
  `account_source`; после обмена вызывающий перечитывает текущую пару.
  Автоматическая ротация также атомарно отвергает отозванную прежнюю
  привязку. До обмена и при отсутствии ротации проверяется отзыв текущей
  привязки; это не отменяет уже начатый сетевой запрос при позднем отзыве.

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
    A[restore saved credentials] --> B{access valid?}
    B -- yes --> C[confirm profile]
    B -- no --> D[exchange refresh token]
    D --> E[write rotated grant into credentials]
    E --> F[confirm profile]
    F -- ok --> G[Session]
    F -- error --> H[persist rotated grant, return error]
    C -- error Expired --> D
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
