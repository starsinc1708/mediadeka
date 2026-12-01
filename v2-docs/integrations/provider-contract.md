---
id: integrations.provider-contract
status: implemented
type: architecture
sources:
  - app2/src/providers.rs
  - app2/src/providers/catalog.rs
  - app2/src/providers/streams.rs
depends_on:
  - architecture.module-boundaries
  - architecture.model
used_by:
  - integrations.authentication
---

# Контракт провайдеров

## Responsibility

Единый набор операций площадки: вход, восстановление, каталог, поиск,
плейлисты, избранное, поток, обложки, тексты.

## Contracts

```rust
pub fn sign_in(
    provider: ProviderId,
    input: LoginInput,
    cancelled: &AtomicBool,
    prompt: impl Fn(LoginPrompt),
) -> Result<Session, ProviderError>;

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

pub(crate) enum StreamOffer {
    Full(DirectStream),
    Preview,
}
```

## Invariants

- Проверка отмены до и после каждого сетевого шага.
- Ошибки типизированы (`ErrorKind`): `Network`, `Unavailable`, `Expired`,
  `Rejected`, `Revoked`, `InvalidResponse`, `Cancelled`, `InvalidInput`.
- Отказ одной площадки не блокирует остальные.
- Восстановление возвращает `Session` с профилем, capabilities и credentials.
- Ротированный грант записывается в `credentials` до вторичной проверки
  профиля; см. [авторизацию](authentication.md).
- Потоковые URL не сохраняются в модели плейлиста.

## Implementation

- `app2/src/providers.rs`
- `app2/src/providers/spotify.rs`
- `app2/src/providers/yandex/`
- `app2/src/providers/youtube/`
- `app2/src/providers/soundcloud/`
- `app2/src/providers/jellyfin.rs`
- `app2/src/providers/streams.rs`

## Constraints

- Провайдер не импортирует GPUI и экраны.
- Прямые зависимости `providers` ограничены `model`, `profile`, `telemetry`;
  гейт `cargo xtask quality --architecture` проверяет allowlist.
- Внешние DTO остаются внутри адаптера. Общие типы берутся из `model`.
- Вызывающий код читает credentials из хранилища и передаёт их адаптеру.
- Вход SoundCloud на macOS использует очередь заданий провайдера. GPUI-окно
  и обработчик WKWebView принадлежат модулю `ui`.
