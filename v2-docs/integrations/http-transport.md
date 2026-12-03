---
id: integrations.http-transport
status: implemented
type: architecture
sources:
  - app2/src/providers/transport.rs
  - app2/src/providers/transport/budget.rs
  - app2/src/providers/transport/cooldown.rs
  - app2/src/providers/transport/flight.rs
  - app2/src/providers/transport/retry.rs
  - app2/src/providers/spotify/rate_limit.rs
  - app2/src/music/links/http.rs
depends_on:
  - security.credentials
used_by:
  - integrations.authentication
  - integrations.provider-contract
  - integrations.opensubsonic
  - integrations.lrc-red
  - integrations.release-updates
---

# HTTP-транспорт

## Responsibility

Один агент `ureq` на процесс с переиспользованием соединений, независимые
бюджеты площадок, ограниченный повтор идемпотентных запросов, коалесинг
одновременных чтений и точечный cooldown по origin.

## Contracts

```rust
pub fn agent() -> ureq::Agent;
pub(crate) fn fetch<T: DeserializeOwned>(
    provider: ProviderId,
    cancelled: Option<&AtomicBool>,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<T, ProviderError>;
pub(crate) fn fetch_once<T: DeserializeOwned>(..) -> Result<T, ProviderError>;
pub(crate) fn request(
    provider: ProviderId,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError>;
pub(crate) fn request_until(
    provider: ProviderId,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    deadline: Instant,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError>;
pub(crate) fn request_external(
    service: Service,
    label: &'static str,
    cancelled: Option<&AtomicBool>,
    idempotency: Idempotency,
    request: impl FnMut() -> Result<Response<Body>, ureq::Error>,
) -> Result<Response<Body>, ProviderError>;
pub(crate) struct Flight<K, V>;
```

Настройки агента: соединение 6 с, глобально 12 с, без редиректов,
`http_status_as_error(false)`, общий middleware cooldown и telemetry.

## Invariants

- Тело ответа ограничено 8 MiB; JSON до 2,7 MiB читается в память.
- Статусы классифицируются: 401 → `Expired`, 403 → `Rejected`,
  408/425/429/5xx → `Network`, остальные → `Unavailable`.
- `Retry-After` разбирается один раз — `providers::retry_delay`; общий агент
  применяет его для 408/425/429/500/502/503/504 по scheme/host/port.
  Для 429 без корректного заголовка действует 30 с; 503 без заголовка не
  запускает cooldown.
- Повтор на уровне вызова: не более 3 попыток; только идемпотентные
  запросы; 408, 425, 429, 500, 502 и 504; 503 — только при наличии
  `Retry-After`; экспоненциальная пауза 300/600/1200 мс с jitter; ожидание
  `Retry-After` до 5 с, более длинная пауза возвращается пользователю сразу.
  `request_until` (лирика Яндекс Музыки) проверяет общий дедлайн при
  ожидании слота и непосредственно перед каждой отправкой. Если дедлайн
  истёк, возвращается `Network`. Если уже получен ответ и пауза перед
  повтором выйдет за дедлайн, возвращается последний ответ.
- OAuth-обмены, вход, создание станции и отправка скробблов не повторяются
  автоматически. Лайки — идемпотентные set/delete: повтор на 408/425/429/5xx
  устанавливает то же состояние и не дублирует запись.
- Form POST OpenSubsonic для чтения каталога использует правила повтора
  идемпотентного запроса. Для оригинала после получения сетевого слота
  проверяются исходная привязка и отмена. Запрос отправляется один раз.
  Ожидание ответа ограничено 12 с, отдельное чтение — 5 с. Общий дедлайн
  потока отключён.
- Запись лайка Spotify передаёт срок HTTP 429 через `RateLimited`, в том
  числе когда уже действует ограничение чтения медиатеки или общего HTTP
  агента. Интерфейс ждёт `Retry-After` без удержания сетевого слота и
  повторяет то же сохранённое намерение до двух раз, с общим бюджетом
  ожидания 60 секунд от первого ограничения. За пределами бюджета намерение
  остаётся для обслуживания подключения.
- Ожидание паузы и бюджета проверяет переданный `AtomicBool` отмены каждые
  50 мс; фоновая отправка скробблов не имеет пользовательского флага.
- Ошибки типизированы `ErrorKind`; сообщение о лимите содержит исходный
  статус и оставшееся время, но не заголовки авторизации.
- Коалесинг: одновременные одинаковые чтения Spotify `contains` объединяются
  по профилю, записи и отпечатку гранта. Перед публикацией результата или
  отмены лидер удаляет запись из реестра. Ожидающий с действующим запросом
  один раз повторяет поиск после отмены лидера, получая новый полёт.
  Каталожные страницы используют существующий
  `music::shared_reads::SharedReads`.
- Пользовательский запрос имеет приоритет: бюджет площадки резервирует
  слот для `Interactive`, `Background`-предзагрузка не может занять последний
  слот. Предзагрузка каталога помечает свою работу
  `telemetry::prefetch_body_bytes`; бюджет выбирает `Background` по этому
  маркеру. Планировщик GPUI дополнительно ставит `Interactive` впереди
  `Background` в очереди пула. Сервис без фоновой полосы выполняет такую
  работу в интерактивной полосе.
- Отказ одной площадки не блокирует остальные: бюджеты и cooldown привязаны
  к площадке/origin, пул имеет несколько потоков и ограниченный per-provider
  параллелизм.

## Per-provider budgets

| Площадка | Параллельно | Фон | Токенов/с |
| --- | --- | --- | --- |
| Spotify | 4 | 1 | 8 |
| YouTube Music | 4 | 1 | 6 |
| Яндекс Музыка | 4 | 1 | 6 |
| SoundCloud | 3 | 1 | 4 |
| Jellyfin | 3 | 1 | 8 |
| OpenSubsonic | 3 | 1 | 8 |
| Genius | 1 | 0 | 1 |
| LRCLIB | 2 | 0 | 4 |
| lrc.red | 1 | 0 | 1 |
| Last.fm | 1 | 0 | 1 |
| ListenBrainz | 1 | 0 | 1 |
| Публичные ссылки | 4 | 1 | 8 |

Ожидание слота ограничено 20 с и общим дедлайном запроса, если он задан.
При исчерпании 20 с возвращается `Network` с сообщением «Источник занят».
Бюджеты не разделяются между площадками.

Операция lrc.red делит единый дедлайн в 12 с между ожиданием бюджета,
поиском до двух страниц и загрузкой форматов. Редиректы отключены общим
агентом. Лимит тела каждой страницы поиска 256 КиБ, лимит тела каждого
текста 1 МиБ.
[Контракт lrc.red](lrc-red.md).

## Spotify query-hash trust model

Spotify Pathfinder требует persisted-query hash. Источники:

1. Собственный публичный bundle `open.spotify.com` (`web-player.*.js`) —
   предпочтительный источник, кэшируется на 24 часа и ищется для всех
   операций, где hash присутствует.
2. https://billowing-resonance-da83.johnwatson.workers.dev/hashes — только
   подсказка для операций, которых нет в bundle. Хост закреплён константой,
   ответ ограничен 1 MiB, допускается не более 32 операций, принимаются
   только известные имена операций и 64-символьный hex. Запрос не содержит
   учетных данных Spotify.

Hash — идентификатор запроса, а не доказательство подлинности данных.
Неверный hash приводит к ошибке Spotify или повторному обнаружению; данные
каталога всегда приходят из аутентифицированного ответа Spotify. Registry
не может изменить endpoint, добавить операцию или получить токен.

## Known Debt

- librespot (Spotify каталог/Soloist), libmpv и системные WebView используют
  собственный транспорт. Для них действуют собственные cooldown/бюджеты,
  но не middleware общего `ureq`-агента.
- `music::links::http` использует отдельный агент с отдельным бюджетом
  `PublicLinks` и общим разбором `Retry-After`.
- Сам `providers::renew` координирует обмен внутри процесса. Приложение
  координирует Spotify, Яндекс Музыку и SoundCloud между экземплярами с
  одним каталогом профиля. См. `integrations.authentication`.

## Verification

- `providers::transport::retry::tests` — 429/Retry-After, 5xx, лимит попыток,
  длинная пауза, отмена, jitter, отсутствие отправки при истёкшем дедлайне
  и ожидании занятого слота.
- `providers::transport::budget::tests` — параллелизм, rate limit, резерв
  интерактивного слота, отмена, изоляция площадок.
- `providers::transport::flight::tests` — коалесинг, повтор после завершения,
  отмена ожидающего и снятие регистрации до публикации отмены лидера.
- `providers::spotify::pathfinder::hashes::tests` — источник hash и
  валидация registry.
- `providers::transport::tests::provider_agent_reuses_a_connection_across_calls`
  — переиспользование HTTP-соединения.

## Implementation

- `app2/src/providers/transport.rs`
- `app2/src/providers/transport/budget.rs`
- `app2/src/providers/transport/cooldown.rs`
- `app2/src/providers/transport/flight.rs`
- `app2/src/providers/transport/retry.rs`
- `app2/src/providers/spotify/rate_limit.rs`
- `app2/src/telemetry.rs`

## Constraints

- Один общий агент на процесс.
- Сетевые вызовы вне foreground-потока.
- Логи и диагностика не содержат URL потоков с токенами, заголовков
  авторизации и тел с токенами.
