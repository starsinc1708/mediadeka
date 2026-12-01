---
id: integrations.http-transport
status: implemented
type: architecture
sources:
  - app2/src/providers/transport.rs
  - app2/src/providers/transport/cooldown.rs
  - app2/src/providers/spotify/rate_limit.rs
  - app2/src/music/links/http.rs
depends_on:
  - security.credentials
used_by:
  - integrations.authentication
---

# HTTP-транспорт

## Responsibility

Единый агент `ureq` с таймаутами, ограничением тела и метриками; точечный
cooldown по origin для площадок.

## Contracts

```rust
pub fn agent() -> ureq::Agent;
pub fn response_error(provider: ProviderId, status: u16) -> ProviderError;
pub const HOME_LIMIT: usize = 24;
pub const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
```

Настройки агента: соединение 6 с, глобально 12 с, без редиректов,
`http_status_as_error(false)`.

## Invariants

- Тело ответа ограничено 8 MiB; JSON до 2,7 MiB читается в память.
- Статусы классифицируются: 401 → `Expired`, 403 → `Rejected`,
  408/425/429/5xx → `Network`, остальные → `Unavailable`.
- Общий агент учитывает `Retry-After` для 429 и 503 по scheme/host/port.
  Для 429 без корректного заголовка действует 30 с. Общий агент сообщает
  оставшееся время и останавливает повторные запросы на этот origin.
  Разбор заголовка один — `providers::retry_delay`; публичные ссылки
  `music::links::http` используют его с собственным агентом и ограничением
  задержки.
- Spotify OAuth может один раз дождаться короткого cooldown при обмене кода.
- Логи не содержат заголовков авторизации и тел с токенами.
- Неидемпотентные операции не повторяются автоматически.

## Known Debt

- libmpv, librespot и системные WebView используют собственный транспорт.
  Они не проходят через middleware общего `ureq`-агента.
- `music::links::http` использует отдельный агент для публичных метаданных:
  у него свои таймауты и бюджет, но общий разбор `Retry-After`.

## Implementation

- `app2/src/providers/transport.rs`
- `app2/src/providers/spotify/rate_limit.rs`
- `app2/src/telemetry.rs`

## Constraints

- Один общий агент на процесс.
- Сетевые вызовы вне foreground-потока.
