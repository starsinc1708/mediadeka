---
id: integrations.authentication
status: implemented
type: architecture
sources:
  - app2/src/providers.rs
  - app2/src/providers/yandex/auth.rs
  - app2/src/providers/spotify.rs
  - app2/src/providers/soundcloud/account.rs
  - app2/src/state/recovery.rs
depends_on:
  - integrations.provider-contract
  - integrations.http-transport
  - security.credentials
used_by:
  - cache.architecture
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

## Known Debt

- Между процессами (два экземпляра приложения) обмен не сериализуется:
  условное сохранение по `credential_ref` не различает два refresh одного
  гранта. Это следующий кандидат на общий файловый/именованный lock.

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
