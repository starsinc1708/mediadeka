---
id: media.personalization
status: proposed
type: architecture
sources:
  - app2/src/integrations.rs
  - app2/src/integrations/personalization.rs
  - app2/src/integrations/listenbrainz.rs
  - app2/src/integrations/playback.rs
  - app2/src/integrations/scrobble.rs
  - app2/src/integrations/scrobble/listenbrainz.rs
  - app2/src/integrations/scrobble/audioscrobbler.rs
  - app2/src/integrations/submission.rs
  - app2/src/storage/listening_integrations.rs
  - app2/src/storage/history.rs
  - app2/src/storage/listening_stats.rs
  - app2/src/storage/recommendations.rs
  - app2/src/music/recommendations.rs
  - app2/src/music/station/recommendations.rs
  - app2/src/playback/worker/driver/listening.rs
  - app2/src/providers/transport.rs
  - app2/src/providers/transport/budget.rs
  - app2/src/ui/settings/integrations.rs
depends_on:
  - integrations.listenbrainz
  - media.recommendations
  - media.listening-history
  - integrations.provider-contract
  - security.credentials
  - persistence.database
used_by: []
---

# Персонализация прослушивания

## Ответственность

Единая граница между воспроизведением, локальной историей и внешними
персональными сервисами: отправка прослушиваний и now playing, явная обратная
связь, чтение истории, статистики и метаданных записи. Граница не даёт доступа
к аудио, не добавляет площадку в `ProviderId` и не меняет
[контракт провайдеров](../integrations/provider-contract.md).

`Personalization` — точка расширения для будущих MusicScope: пространства
потребляют один типизированный контракт, а не модули
`integrations::scrobble::*` и не код конкретной площадки. Состав пространств и
их текущие пробелы описаны в [MusicScope](musicscope-providers.md); этот
документ определяет только их источник персональных данных.

## Границы

| Возможность | Владелец | Не входит |
|---|---|---|
| Завершённое прослушивание, now playing | `media.personalization` | Аудиопоток, выбор источника |
| Явная оценка рекомендации | `media.personalization` | Локальная отметка «нравится» |
| Чтение истории, статистики, метаданных | `media.personalization` | Агрегация локальных измерений |
| Журнал 1000 запусков, недельная статистика | [История](listening-history.md) | Отправка и удалённые снимки |
| Подборки, волна, автопродолжение | [Рекомендации](recommendations.md) | Сеть площадок персональных данных |
| Каталог, поток, обложки, тексты | Провайдер площадки | Персональная история |

Инварианты границы:

- Локальные `listening_history` и `listening_stats_*` остаются единственным
  источником истины для журнала и статистики Mediadeka.
- Удалённая история и статистика читаются как проекции и не записываются в
  локальные таблицы истории.
- Контракт возвращает MBID и метаданные, но не URL воспроизведения и не
  аудиобайты.
- Любой сетевой вызов идёт через `providers::request_external` и бюджеты
  [HTTP-транспорта](../integrations/http-transport.md).

## Текущее состояние

| Факт | Путь и символ |
|---|---|
| Прослушивание для отправки | `app2/src/integrations/scrobble.rs`: `Play { artist, title, album, duration, at }`; MBID, `provider` и `play_id` отсутствуют |
| Порог зачёта | `app2/src/integrations/scrobble.rs`: `Play::earned` — ≥30 с и (≥240 с или половина) |
| Настройка | `app2/src/integrations.rs`: `Preferences.listenbrainz`/`lastfm: Consent`; legacy ListenBrainz → только `scrobble`, legacy Last.fm → `scrobble` и `now_playing`; UI — два переключателя на сервис |
| Адресация сервиса | `app2/src/integrations.rs`: `Service::{LastFm, ListenBrainz}`, `Service::ALL` |
| Диспетчеризация | `app2/src/integrations/playback.rs`: `Current::report` — now playing при первой возможности в `generation` (`Playing/Paused`), scrobble после `earned` независимо от now playing; `Row::allows` проверяет согласие, признак отправки не допускает второй попытки |
| Очередь | `app2/src/integrations/submission.rs`: `Row`, `QUEUE_CAPACITY = 16`, `async_channel::bounded`, поток `mediadeka-<service>`, без сохранения и повтора |
| Отправка ListenBrainz | `app2/src/integrations/scrobble/listenbrainz.rs`: `ListenBrainzAccount::submit` → `POST /1/submit-listens`, `Idempotency::NonIdempotent`; payload без `recording_mbid`, `music_service`, `origin_url` |
| Отправка Last.fm | `app2/src/integrations/scrobble/audioscrobbler.rs`: `LastFmAccount::scrobble` → `track.scrobble`; ответ без идентификатора записи |
| Учётная запись | `app2/src/storage/listening_integrations.rs`: `listening_connection(service, credential_ref)` + JSON аккаунта в vault; `set_listening_account` согласует ссылку и очистку |
| Настройки на диске | `app2/src/storage/listening_integrations.rs`: `listening_preferences` — один JSON `Preferences` |
| Локальная история | `app2/src/storage/history.rs`: `listening_history` — 1000 записей, `started` в секундах UTC, запись при первом звуке |
| Локальная статистика | `app2/src/storage/listening_stats.rs`: `listening_stats_play.play_id`, `listening_stats_day`, `listening_stats_credit`; `app2/src/playback/worker/driver/listening.rs`: `play_id` = `{unix_nanos}-{pid}-{occurrence}` |
| Локальные рекомендации | `app2/src/music/recommendations.rs`, `app2/src/music/station/recommendations.rs`: не используют персональные данные площадок |
| Бюджет | `app2/src/providers/transport/budget.rs`: `Service::ListenBrainz` — 1 параллельно, 0 фоновых, 1 токен/с; `Service::LastFm` — 1/0/1 |
| User-Agent | `app2/src/integrations/listenbrainz.rs`: `USER_AGENT = Mediadeka/<version> ( contact )` на каждом запросе |
| Согласие на диске | `app2/src/integrations.rs`: `Preferences.lastfm`/`listenbrainz: Consent`; legacy ListenBrainz → только `scrobble`, legacy Last.fm → `scrobble` и `now_playing` |
| Единый контракт | `app2/src/integrations/personalization.rs`: `Listen`, `Feedback`, `Range`, `RemoteListen`, `StatsSnapshot`, `Capabilities`, `Error`, `Personalization` |
| Чтения и импорт | `app2/src/integrations/listenbrainz.rs`: `Client::{lookup, stats, cf_recommendations, radio_by_artist, radio_by_tag, feedback, import, latest_import}` |
| Модель очереди | `app2/src/integrations/personalization.rs`: `Outbox`, `OutboxEntry`, `backoff`; проект SQL `OUTBOX_MIGRATION` проверен на in-memory SQLite |
| Миграция 71 | Не добавлена в `app2/src/storage.rs`; DDL зафиксирован в [реестре](../persistence/database.md#резервирование-миграций) |

Чтения ListenBrainz, обратная связь и модель очереди реализованы локально с
loopback-фикстурами. Durable-хранилище очереди, миграция 71, исполнитель очереди,
UI согласия и подключение чтений к MusicScope остаются `proposed`.

## Контракт

### Возможности

| Возможность | Last.fm | ListenBrainz |
|---|---|---|
| `submit(Scrobble)` | Да | Да |
| `submit(NowPlaying)` | Да | Да |
| `feedback` | Нет | Да, только по явному действию |
| `lookup` (история) | Нет | Да, публично |
| `stats` | Нет | Да, beta |
| `metadata` | Нет | Endpoint есть; локальный разбор `Unsupported` до фиксации схемы |

Неподдерживаемая возможность возвращает `Error::Unsupported`, а не пустой
успех. Отсутствие возможности не скрывается нулём или пустым списком.

### Типы

```rust
pub(crate) enum Report {
    NowPlaying,
    Scrobble,
}

pub(crate) struct ListenKey {
    pub generation: u64,
    pub started_at: i64,
}

pub(crate) struct Listen {
    pub key: ListenKey,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub duration: std::time::Duration,
    pub listened_at: i64,
    pub recording_mbid: Option<String>,
    pub music_service: Option<ProviderId>,
}

pub(crate) enum Feedback {
    Love,
    Hate,
    BadRecommendation,
}

pub(crate) enum ArtistType {
    Top,
    Similar,
    Raw,
}

pub(crate) enum Range {
    Week,
    Month,
    Year,
    AllTime,
}

pub(crate) struct RemoteListen {
    pub recording_mbid: Option<String>,
    pub listened_at: i64,
    pub artist: String,
    pub title: String,
    pub release: Option<String>,
}

pub(crate) struct PlayingNow {
    pub recording_mbid: Option<String>,
    pub artist: String,
    pub title: String,
    pub release: Option<String>,
}

pub(crate) struct StatsSnapshot {
    pub range: Range,
    pub updated_at: Option<i64>,
    pub rows: Vec<StatsRow>,
}

pub(crate) struct StatsRow {
    pub mbid: Option<String>,
    pub name: String,
    pub count: u64,
}

pub(crate) struct RecordingMetadata {
    pub mbid: String,
    pub artist: String,
    pub title: String,
    pub release: Option<String>,
    pub duration_ms: Option<u64>,
}

pub(crate) struct Capabilities {
    pub scrobble: bool,
    pub now_playing: bool,
    pub feedback: bool,
    pub lookup: bool,
    pub stats: bool,
    pub metadata: bool,
}

pub(crate) enum Error {
    Network,
    RateLimited { retry_at: Option<i64> },
    Rejected,
    Revoked,
    InvalidResponse,
    Unsupported,
    ConsentRequired,
    NotConnected,
    Full,
    Cancelled,
    Status(u16),
}

pub(crate) trait Personalization: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    fn submit(&self, report: Report, listen: &Listen, cancelled: &AtomicBool)
        -> Result<(), Error>;
    fn feedback(&self, recording_mbid: &str, value: Feedback, cancelled: &AtomicBool)
        -> Result<(), Error>;
    fn lookup(&self, user: &str, after: Option<i64>, count: u16, cancelled: &AtomicBool)
        -> Result<Option<Vec<RemoteListen>>, Error>;
    fn stats(&self, user: &str, range: Range, cancelled: &AtomicBool)
        -> Result<Option<StatsSnapshot>, Error>;
    fn metadata(&self, recordings: &[String], cancelled: &AtomicBool)
        -> Result<Vec<RecordingMetadata>, Error>;
}
```

`Status(u16)` сохраняет HTTP-код для диагностики и решения очереди; 5xx
повторяются, 4xx кроме 401/403/429 удаляются или показываются.
`Error::NotConnected` означает отсутствие подключения/токена и не выдаётся за
`Revoked`. `cancelled` проверяется бюджетом до попытки и в ожиданиях
retry/backoff; после ответа отмена не отменяет уже выполненный запрос. Отмена
возвращает `Error::Cancelled` и не меняет состояние очереди, кроме возврата
строки в `pending` по текущему `next_at`.

`lookup` и `stats` возвращают `Option`: `None` — сервер ответил `204` или
«ещё не посчитано»; `Some(vec![])` — валидная пустая страница без новых
записей. CF и radio используют ту же семантику через `Option<Vec<_>>`; пустой
список не выдаётся за «нет вкуса».

`Capabilities` — структурная матрица из таблицы выше. Она публикуется
адаптером; UI и MusicScope не проверяют имя площадки. `Capabilities.stats`
покрывает только `recordings`-статистику (верх записей); artist/release/daily
stats в текущий контракт не входят.

### Вызовы и владельцы

- `submit(Scrobble)` вызывается только исполнителем очереди: очередь передаёт
  зафиксированный payload и `NonIdempotent`. UI и MusicScope не вызывают
  `submit` напрямую.
- `submit(NowPlaying)` вызывается только из воспроизведения после проверки
  согласия; он не создаёт строку очереди.
- `feedback` ставится в очередь только после явного действия пользователя; метод
  trait вызывается исполнителем очереди. Локальная
  реакция `Reaction::MoreLikeThis | Hide`
  (`app2/src/music/recommendations/ranking.rs`,
  `app2/src/storage/recommendations.rs`) не транслируется в `Feedback`
  автоматически: семантика «больше похожего/скрыть» не равна
  `love/hate/bad_recommendation`.
- `lookup`, `stats`, `metadata` — чтения, `Idempotent`, допускают повтор
  транспорта и кэш.
- `now_playing` не сохраняется и не повторяется: он живёт в памяти до смены
  записи или отключения сервиса.

### Граница с MusicScope

- MusicScope вызывает `Personalization`, а не `integrations::scrobble::*` и не
  адаптеры площадок.
- Новая площадка добавляет строку в `Capabilities`; новых таблиц истории не
  появляется.
- Отсутствующая возможность показывается как `Unsupported`, а не как пустой
  список или ноль.

### Реализация

| Часть | Путь |
|---|---|
| Общий write/read-клиент ListenBrainz | `app2/src/integrations/listenbrainz.rs` — реализован локально |
| Write-путь ListenBrainz | `app2/src/integrations/scrobble/listenbrainz.rs` — тонкий адаптер над общим клиентом |
| Write-путь Last.fm | `app2/src/integrations/scrobble/audioscrobbler.rs` (существует) |
| Контракт и модель очереди | `app2/src/integrations/personalization.rs` — реализованы локально |
| Хранение очереди | `app2/src/storage/listening_outbox.rs` — proposed; миграция 71 не подключена |

## Durable outbox

Очередь — часть профиля SQLite, а не vault и не память. Секреты остаются
только в vault по [контракту учётных данных](../security/credentials.md).

```sql
CREATE TABLE listening_outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    service TEXT NOT NULL CHECK (service IN ('lastfm', 'listenbrainz')),
    kind TEXT NOT NULL CHECK (kind IN ('scrobble', 'feedback')),
    dedupe_key TEXT NOT NULL,
    payload TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending', 'blocked')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_at INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    UNIQUE (service, kind, dedupe_key)
) STRICT;
CREATE INDEX listening_outbox_due ON listening_outbox(state, next_at, id);
```

Модель `Outbox` реализована как чистый Rust-тип с тестами на дедупликацию,
согласие, backoff, `blocked`/`unblock`, удаление по сервису и лимит 10 000.
`OUTBOX_MIGRATION` проверяется на in-memory SQLite в
`integrations::personalization::tests::proposed_sql_enforces_deduplication_and_states`;
в `MIGRATIONS` профиля она не добавлена.

- `dedupe_key` для scrobble — `{generation}-{started_at}`. Оба поля уже есть в
  `SoundStarted::generation` и `Play::at` (`integrations/playback.rs`,
  `integrations/scrobble.rs`). `play_id` статистики — отдельная идентичность
  измерения и в очередь не копируется.
- `dedupe_key` для feedback — `{recording_mbid}-{value}`; повторная та же
  оценка не создаёт вторую строку, смена оценки создаёт новую.
- `payload` — снимок допустимых полей `Listen`: исполнитель, название,
  альбом, длительность, `listened_at`, доступные MBID и `music_service`.
  Заполняются только реально известные поля; отсутствующие MBID и провайдер не
  синтезируются. Пути, имена профилей, токены и заголовки запрещены.
- Payload фиксируется при постановке и не перечитывается из каталога перед
  повтором. Иначе изменившиеся метаданные дадут другой `recording_msid` и
  дубль на сервере.
- Уникальность `(service, kind, dedupe_key)` делает повторную постановку
  того же прослушивания идемпотентной.

### Миграция

Очередь добавляется версией 71 по
[реестру миграций](../persistence/database.md#резервирование-миграций):
63 занята `space_view` (`media.musicscope-scope`), 64–65 — TIM-67, 66–68 —
канонической идентичностью, 70 — audio analysis (`media.madok-wave`),
71 — search, 72 — video. 69 закреплена за `media.personalization`.
Миграция создаёт только `listening_outbox`; backfill не нужен, потому что
очередь начинается пустой. Откат — удалить таблицу; приложение старой версии
на БД 69 получает `NewerVersion`. Порядок и флаг включения фиксируются в одном
коммите с DDL.

### Состояния и повтор

| Переход | Условие | Действие |
|---|---|---|
| `pending` → удаление | 2xx | Строка удалена |
| `pending` → `pending` | сеть, 5xx, 429 | `attempts += 1`, `next_at` по backoff |
| `pending` → `blocked` | 401/403 | Строка ждёт переподключения, не теряется |
| `pending` → удаление | 400 и невалидный payload | Строка удалена, ошибка показана |
| `blocked` → `pending` | смена или повторная авторизация | Повтор с тем же payload |

- Backoff: 30 с, 2 мин, 10 мин, 1 ч, далее 6 ч, с jitter. `429` использует
  `Retry-After` и `X-RateLimit-Reset-In`; без заголовка действует пауза
  транспорта 30 с.
- Два уровня повтора недопустимы: адаптер всегда отправляет с
  `Idempotency::NonIdempotent`, повтором владеет очередь.
- После перезапуска выбираются `pending` с `next_at <= now` в порядке `id`.
  At-least-once безопасен для ListenBrainz: сервер дедуплицирует
  `(user_id, listened_at, recording_msid)` и выполняет `ON CONFLICT DO NOTHING`
  ([дедупликация](../integrations/listenbrainz.md#дедупликация)).
- В очереди одновременно работает один поток на сервис; параллельная отправка
  запрещена бюджетом 1 rps.
- Очередь ограничена 10 000 строк на профиль. При заполнении новая постановка
  возвращает `Full`, а Settings показывает число и действие «очистить»;
  молчаливое вытеснение недопустимо.
- `now_playing` не попадает в таблицу: после перезапуска устаревший now playing
  не отправляется.

### Отключение и удаление

- Отключение сервиса удаляет credential существующим путём
  `listening_connection`/`credential_cleanup` и удаляет `pending`/`blocked`
  строки этого сервиса.
- Уже отправленные данные остаются у сервиса; Mediadeka не обещает их
  удаление.
- Удаление конкретного listen требует `recording_msid` и `listened_at`.
  Текущий `submit` msid не сохраняет, поэтому массовое и точечное удаление не
  входит в контракт до отдельного подтверждения формата ответа.

## Согласие и приватность

ListenBrainz публичен: история и now playing доступны без токена, приватного
режима нет, удаление отложено ([приватность](../integrations/listenbrainz.md#приватность-и-согласие)).
Поэтому согласие — отдельное состояние, а не следствие подключения токена.

```rust
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Consent {
    pub disclosure: u16,
    pub scrobble: bool,
    pub now_playing: bool,
    pub remote_reads: bool,
    pub experimental: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub discord_enabled: bool,
    pub discord_paused: bool,
    pub discord_private: bool,
    pub discord_application_id: String,
    pub lastfm_enabled: bool,
    pub listenbrainz_enabled: bool,
    pub lastfm: Consent,
    pub listenbrainz: Consent,
}
```

- Поля `lastfm`/`listenbrainz` добавлены в существующую структуру
  `Preferences` (`app2/src/integrations.rs`); Discord и legacy-флаги не
  удаляются, поэтому JSON `listening_preferences`
  (`app2/src/storage/listening_integrations.rs`) остаётся совместимым.
  Отсутствующие поля читаются как `false`/`0`; `disclosure` хранится отдельно
  для каждого сервиса.
- Одноразовая миграция при чтении реализована в `Preferences::consent`:
  legacy `listenbrainz_enabled = true` при `disclosure = 0` даёт
  `listenbrainz.scrobble = true`; `now_playing` остаётся `false` и требует
  нового согласия. Явный `disclosure > 0` отменяет legacy-перенос. До
  подтверждения раскрытия отправка не начинается. Обратное преобразование не
  выполняется.
- Legacy `lastfm_enabled` сохраняет прежнее поведение Last.fm: при
  `disclosure = 0` даёт `lastfm.scrobble = true` и `lastfm.now_playing = true`.
  Для ListenBrainz legacy-флаг даёт только `scrobble`, `now_playing = false`.
- `scrobble` и `now_playing` независимы. В рантайме `submission::Row` хранит
  `Consent`; `Row::allows(NowPlaying | Scrobble)` и `Row::dispatch` не
  отправляют без соответствующего флага. Scrobble больше не зависит от
  успешной отправки now playing. Подключение аккаунта не включает отправку:
  `Row` включается только при `Consent::sends_any()`.
- Настройки показывают два независимых переключателя на сервис: scrobble и
  now playing. Переключение фиксирует `disclosure = 1`; legacy-флаг после этого
  не переопределяет выбор. Проверка токена не является согласием.
- До первой постановки в очередь должно показываться раскрытие: данные
  публичны, хранятся постоянно, доступны без токена и в дампах, удаление
  отложено. Факт раскрытия фиксируется версией `disclosure`; переключатели
  настроек уже выставляют `disclosure = 1`. Полный текст раскрытия и повышение
  версии с остановкой отправки — follow-up.
- Согласие проверяется при постановке в очередь. Нет согласия — нет строки;
  ошибка `ConsentRequired` не создаёт отложенную запись.
- `remote_reads` разрешает чтение истории и статистики собственного профиля;
  без него доступны только локальные данные. Чтение чужого публичного профиля
  допускается по явному запросу пользователя и не требует токена.
- `experimental` разрешает CF-рекомендации и Labs.
- Ограничение текущей сборки: `remote_reads` и `experimental` сохранены в
  модели, но ещё не подключены к runtime-gate чтений и UI. Это follow-up;
  отправка scrobble/now playing уже управляется согласием.
- Отзыв согласия останавливает очередь и удаляет неотправленные строки;
  локальная история и статистика не затрагиваются.
- В payload не попадают локальные пути, `profile_id`, токены и другие
  секреты. Разрешён только музыкальный минимум из `Listen`.

## Лимиты, кэш и experimental API

### User-Agent

Каждый запрос ListenBrainz обязан явно передавать
`User-Agent: Mediadeka/<CARGO_PKG_VERSION> ( https://github.com/starsinc1708/mediadeka )`.
Текущий `ureq/<version>` и `CLIENT = "Mediadeka"` в payload не заменяют
заголовок; официальный инцидент показывает блокировку клиентов без контакта
([ListenBrainz, дефект User-Agent](../integrations/listenbrainz.md#дефект-user-agent-в-текущей-реализации)).
Заголовок задаётся в адаптере персональных запросов, а не в общем агенте:
иначе он затронет остальные площадки. Запрос без заголовка считается
программной ошибкой и не отправляется.

### Бюджет и кэш

- Write: `Service::ListenBrainz`/`Service::LastFm`, 1 параллельно, 1 токен/с.
- Read: тот же бюджет; фоновая полоса отсутствует, prefetch запрещён.
  Параллельные чтения коалесируются, устаревший ответ не публикуется.
- Кэш живёт в памяти адаптера и не создаёт новую таблицу. Ключ включает
  сервис, пользователя, endpoint и параметры.

| Данные | TTL | Поведение |
|---|---|---|
| Метаданные записи | 7 дней | Ошибка не кэшируется |
| Статистика пользователя | 1 час | `204` — отдельное состояние |
| История, первая страница | 5 мин | Далее инкремент по `max_ts` |
| CF-рекомендации | 1 час | Только при `experimental` |
| Радио LB | 5 мин | Seed/tag, не персональная история |
| `204`/`404` чтения | 15 мин | Negative cache, «недоступно», не «ноль» |
| `429` | по заголовкам, минимум 30 с | Общий cooldown транспорта |

- `429` без корректного `Retry-After` не превращается в немедленный повтор.
- Ошибка чтения не стирает предыдущий успешный снимок; истёкший снимок
  помечается устаревшим и не выдаётся за актуальный.

### Experimental API

- CF-рекомендации `/1/cf/recommendation/*`, Labs и `lb-radio/*` доступны только
  при `Consent.experimental`.
- Они не имеют SLA: схема и модель могут меняться, `204` означает «не
  посчитано», а не пустой вкус. Ошибка experimental не влияет на отправку,
  локальную историю и локальные рекомендации.
- Experimental-чтения не участвуют в счётчиках и рейтингах Mediadeka и не
  запускаются фоновой предзагрузкой.
- Отключение флага прекращает новые чтения; уже показанный снимок живёт до
  истечения TTL.

## Cold start и offline

| Сценарий | Поведение |
|---|---|
| Нет аккаунта | Только локальные рекомендации; очередь не создаётся |
| Новый аккаунт, пустая история | `stats`/CF `204` → «ещё не посчитано»; локальная волна |
| Нет сети | Очередь копит scrobble; чтения отдают кэш или локальный fallback |
| `429` | Пауза по заголовкам; интерфейс не блокируется |
| Токен отклонён | `blocked`, строка сохраняется, показано «переподключите» |
| Отозванный профиль | Чтения и отправка остановлены; локальная история видима по правилам статистики |
| Нет локальной истории | Локальный fallback не выдаётся за персональные данные сервиса |

Cold start не должен показывать пустой экран как доказательство отсутствия
вкуса. Источник fallback — [рекомендации](recommendations.md) и
[станции](musicscope-providers.md); внешний сервис лишь дополняет их.

## Отсутствие дублирования истории

- `listening_history` и `listening_stats_*` — единственная история и
  статистика Mediadeka. Адаптер не пишет в них.
- Удалённые listens не импортируются в локальный журнал и не смешиваются с
  измерениями плеера.
- Outbox не является второй историей: строка живёт до подтверждения доставки и
  удаляется; её payload не читается экранами истории.
- Повторная отправка использует тот же `Listen`, `listened_at` и метаданные,
  поэтому серверная дедупликация не создаёт вторую запись.
- Отзыв аккаунта не удаляет локальные измерения автоматически; действуют
  правила [статистики](listening-history.md) и ADR-009.
- Явный импорт локальной истории в сервис, если появится, остаётся отдельной
  командой и только ставит строки в очередь.

## Проверки

Реализованы локально:

- `Outbox::enqueue` создаёт одну строку; повторный `dedupe_key` не создаёт
  вторую, а отсутствие `Consent.scrobble` даёт `ConsentRequired`.
- `Outbox::retry` применяет backoff 30 с → 2 мин → 10 мин → 1 ч → 6 ч и
  учитывает `retry_at`; `block`/`unblock` сохраняют payload и строку.
- `Outbox::complete` и `remove_service` удаляют только выбранные строки;
  модель ограничена 10 000 строк и возвращает `Full`.
- `OUTBOX_MIGRATION` на in-memory SQLite запрещает дубли
  `(service, kind, dedupe_key)`, неизвестный сервис и `state = 'sent'`.
- `Preferences::consent` переносит legacy по сервисам: ListenBrainz — только
  `scrobble` с `now_playing = false`; Last.fm сохраняет прежние `scrobble` и
  `now_playing`. Явный `disclosure` уважается; `consent_slot` фиксирует
  `disclosure = 1` при явном переключении.
- `submission::Row` хранит `Consent`: `allows(NowPlaying)` и `allows(Scrobble)`
  независимы; `dispatch` не отправляет без флага. Scrobble не зависит от
  успешной отправки now playing.
- Настройки показывают два переключателя на сервис; подключение аккаунта без
  согласия не включает отправку.
- Общий `Client` отправляет `NonIdempotent` для submit/import/feedback и
  `Idempotent` для чтений; `401/403 → Revoked`, `400 → Rejected`,
  `429 → RateLimited { retry_at }`, `NotConnected`, отмена — до сети.
- `Retry-After` принимается числом и HTTP-date; публичные чтения не несут
  `Authorization`.
- `import` режет 1001 listen на батчи 1000 + 1 с сохранённым `listened_at`;
  без токена — `NotConnected`, отмена — до первого батча.
- `lookup`, `stats`, CF, `lb-radio` и feedback проверены loopback-фикстурами;
  `204 → None`, `200` пустая страница — валидные данные, MBID и `listened_at`
  не синтезируются.
- `playing_now` возвращает `PlayingNow` без `listened_at`; `submit` принимает
  ровно один listen и для `playing_now`, и для `single`; пустой/множественный
  список — `Rejected`.
- `Row` использует ревизию согласия: снятие `scrobble` или `now_playing`
  инвалидирует уже поставленные в очередь `Submission`, и рабочий поток их не
  отправляет.
- `Debug` клиента печатает `[redacted]` вместо токена.
- `stats` покрывает только recordings; `artist_name` не подменяет
  `recording_name`.
- Запрос без `User-Agent` невозможно построить: заголовок задаёт каждый метод
  клиента; тест проверяет его на проводе.

Остаются `proposed`: перезапуск профиля с durable-таблицей, фоновый исполнитель
очереди, кэш TTL, negative cache, experimental-gate в UI, подключение чтений к
MusicScope и живой профиль ListenBrainz.

## NOT VERIFIED

- Блокировка именно Mediadeka из-за `ureq` User-Agent; официальный риск
  подтверждён, собственный отказ не воспроизводился.
- Формат ответа `submit-listens` и наличие `recording_msid` для точечного
  удаления.
- Дедупликация повторного `track.scrobble` на Last.fm при at-least-once.
- Стабильность статистики, CF и Labs; поведение `204` по диапазонам.
- Требует ли `POST /1/player/` авторизации на практике (не используется).
- Поведение ListenBrainz при нескольких pending-запросах одного клиента при
  1 rps.
- Влияние отзыва согласия на уже поставленные, но не отправленные строки в
  текущей сборке: очередь ещё не реализована.

## Риски

- Публичная история: ошибка согласия необратима для уже отправленных данных.
- 1 rps ограничивает интерактивные чтения; параллельный prefetch запрещён.
- Неизменные метаданные в payload обязательны: их смена создаёт дубль.
- Массовый `blocked` после отзыва токена раздувает очередь; нужен видимый
  счётчик и очистка.
- Обход очереди прямым вызовом `submit` вернёт потерю offline и дубли.
- Experimental API может изменить схему без версии.
- Блокировка по User-Agent или IP затрагивает и отправку, и чтения.
- Отсутствие msid не позволяет обещать удаление конкретного listen.
- Асимметрия Last.fm: очередь общая, но чтений и обратной связи нет.

## Связи

- [ListenBrainz](../integrations/listenbrainz.md) — API, лимиты, приватность,
  дефект User-Agent.
- [Рекомендации](recommendations.md) — локальный fallback и антислоп.
- [История и статистика](listening-history.md) — источник истины.
- [Контракт провайдеров](../integrations/provider-contract.md) — граница без
  аудио.
- [Учётные данные](../security/credentials.md) — vault и `credential_ref`.
- [База данных](../persistence/database.md) — профиль SQLite и миграции.
- [HTTP-транспорт](../integrations/http-transport.md) — бюджеты, cooldown,
  повтор идемпотентных чтений.
- [MusicScope](musicscope-providers.md) — потребитель контракта.
- [ADR-015](../decisions/ADR-015-personalization-consent.md) — источник истины,
  очередь, согласие и experimental-чтения.
