---
id: cache.architecture
status: implemented
type: architecture
sources:
  - app2/src/music/negative_cache.rs
  - app2/src/music/page_cache.rs
  - app2/src/music/search_cache.rs
  - app2/src/music/library/playlist_source.rs
  - app2/src/storage/home_cache.rs
  - app2/src/storage/lyrics.rs
  - app2/src/music/lyrics/request/pending.rs
  - app2/src/storage/sound_cache.rs
  - app2/src/storage/sound_cache/publish.rs
  - app2/src/playback/worker/driver/resolve/download.rs
  - app2/src/playback/worker/driver/resolve/album.rs
  - app2/src/ui/components/artwork/cache.rs
  - app2/src/ui/components/artwork/cache/refresh.rs
  - app2/src/ui/components/artwork/disk.rs
  - app2/src/ui/music/prefetch.rs
depends_on:
  - persistence.database
  - integrations.authentication
used_by: []
related:
  - decision.credential-rotation
---

# Кэши

## Responsibility

Ограничить память и диск для метаданных, обложек, декодированных вариантов,
GPU-изображений и скачанного аудио; разделить владельцев.

## Contracts

```rust
const CACHE_ENTRIES: usize = 64;
const DECODED_BYTE_BUDGET: usize = 24 * 1024 * 1024;
const ORIGINAL_ENTRIES: usize = 24;
const ORIGINAL_BYTE_BUDGET: usize = 20 * 1024 * 1024;
const STALE_ENTRIES: usize = 16;
const STALE_BYTE_BUDGET: usize = 8 * 1024 * 1024;

const MAX_ENTRIES: usize = 64;
const NETWORK_FAILURE_TTL: Duration = Duration::from_secs(15);
const PROVIDER_FAILURE_TTL: Duration = Duration::from_secs(60);
```

## Layers

| Кэш | Владелец | Ключ | Предел |
| --- | --- | --- | --- |
| Метаданные провайдера | `music::page_cache` | provider/object/region/account | TTL и LRU 64 / 16 MiB |
| Негативные результаты страниц и плейлистов | `music::negative_cache` | scope + generation | 15 с сеть, 60 с площадка, 64 записи |
| Результаты поиска | `music::search_cache` | provider/account/query | 5 мин свежие, 30 мин stale, 60 с пустые, 64 / 8 MiB |
| Домашняя подборка | `storage::home_cache` | guest или подключённый provider/profile | до 8 MiB JSON на область, до 6 строк и 48 MiB у поддерживаемых путей записи, свежесть у вызывающего |
| Снимки плейлистов | `music::library::playlist_source` / SQLite | provider/account/id/generation | 5 мин, 256 слотов / 128 MiB на диске |
| Тексты в памяти | `music::lyrics::request::pending` | запись или текст | 30 мин локальные, 15 мин отсутствие, 128 / 8 MiB |
| Снимки текстов на диске | `storage::lyrics` | ключ текста, площадка, профиль и ссылка на учётные данные | срок ответа, 128 записей / 8 MiB полезной нагрузки на профиль SQLite |
| HTTP-соединения | `providers::transport` | агент | пул ureq |
| Обложки на диске | `ui::components::artwork::disk` | source URL | 160 обложек на площадку, 96 MiB |
| Декодированные варианты | `ArtworkCache::recent` | `ArtworkRequest` | 64 записи / 24 MiB |
| Сжатые оригиналы | `ArtworkCache::originals` | `ArtworkSource` | 24 / 20 MiB после обработки загрузки |
| Устаревшие варианты | `ArtworkCache::stale_variants` | `ArtworkRequest` | 16 / 8 MiB |
| Скачанное аудио | `sound_cache` | `LikeIdentity` | LRU по байтам |

## Invariants

- `stale_variants` ограничены по количеству и байтам; вытесненные изображения
  освобождаются через `cx.defer(drop_image)`.
- Prefetch-варианты обложек вытесняются раньше вариантов, запрошенных при
  отрисовке. Если тот же вариант попадает в предзагрузку, например для
  соседней строки с общей обложкой, он сохраняет приоритет отрисовки.
- Обновление исходной обложки снимает байты заменённого варианта из
  `decoded_bytes` до переноса в `stale_variants`, поэтому бюджет не
  завышается на время устаревшего изображения.
- При ручном удалении `local_tag_cache` проверяется по индексу удалённых
  путей. Записи общих файлов и файлов подключённых папок сохраняются.
- Неудачная загрузка обложки помнится 20 секунд, затем источник повторяется;
  ошибка не отравляет кэш на сессию.
- Очистка дискового кэша обложек очищает recent, originals и stale.
- Аудио, скачанное под аккаунтом, удаляется при его отключении, если на файл
  не ссылается другой профиль; файл ставится в `sound_cache_garbage` и
  удаляется после коммита. Кандидатами служат только записи с источником
  отключаемого аккаунта; независимые записи без источников сохраняются.
- Источник публикации определяется плейлистом очереди. Подготовленный файл
  записывается во временную папку до захвата SQLite writer. Транзакция
  `Immediate` проверяет точную пару площадка/профиль в `account_source`
  перед обновлением индекса, вытеснением и перемещением файла в основной кэш.
  Если отключение зафиксировано первым, публикация возвращает `false` и
  временная копия удаляется. Для публичного источника и локального плейлиста
  проверка привязки аккаунта не требуется.
- Незавершённые файлы в `sound-cache/partial` старше семи дней удаляются при
  открытии профиля. Подтверждённое аудио перемещается из временной папки
  в основной кэш под транзакцией SQLite. При повторном открытии под тем же
  writer lock очищаются обычные файлы новой схемы без записи в индексе и
  неиндексированные файлы прежней схемы `audio-` с шестью буквами или цифрами
  в суффиксе, если они старше семи дней. Действующие записи индекса и свежие
  файлы прежней схемы сохраняются.
- Prefetch обрабатывает связанные объекты отдельно от ближайших строк.
  Окно опережающего чтения пересчитывается при изменении видимого диапазона,
  включая resize с неизменной первой строкой.
- Негативный кэш один для страниц и плейлистов: `Network` помнится 15 с,
  `Rejected`/`InvalidResponse`/`Unavailable` — 60 с; `Expired`, `Revoked`,
  `Cancelled` и `InvalidInput` не кэшируются. Кнопка «Повторить» снимает
  запись страницы; явное обновление плейлиста (`force`) обходит кэш.
- `clear_catalog_cache` очищает resident-страницы, оба негативных кэша и
  результаты поиска. Отключение или повторное подключение аккаунта удаляет
  его resident/negative/search/playlist-записи; общие обложки и аудио,
  на которые ссылается другой профиль, сохраняются.
- Опережающее чтение каталога выполняется на сетевом пуле с
  `Priority::Background`; пользовательские загрузки идут как `Interactive`
  и разбираются первыми. Планировщик отменяет потерявший актуальность полёт
  при смене маршрута, намерения или видимого окна.
- Предзагрузка текстов ограничена четырьмя ближайшими записями и
  приостанавливается, когда панель скрыта. Предзагрузка следующего аудио
  повторяется не более трёх раз с задержкой 5 с и отменяется при смене
  очереди.
- Запись снимка текста и вытеснение выполняются в одной транзакции. Сначала
  удаляются просроченные снимки, затем остаются последние записанные строки
  в пределах обоих лимитов. Снимки хранят абсолютный срок в секундах Unix.
  Текущая версия не вставляет ответ, просроченный по времени запроса.
  Миграция применяет политику бюджета к старым профилям и устанавливает
  SQLite-триггеры. Они удаляют истёкшие записи по времени записи перед
  вытеснением, в том числе из уже открытой связи прежней версии приложения.
  Запись подтверждает сохранение только если снимок остался после триггеров.
  Размер измеряется в байтах сохранённого JSON. SQLite может повторно использовать
  освобождённые страницы. Слишком большой свежий ответ остаётся доступен текущему
  запросу при действующей привязке аккаунта, а прежний снимок сохраняется.
- Домашний снимок записывается только для допустимого гостевого или
  подключённого профиля. SQLite оставляет гостевую строку и удаляет прежний
  снимок аккаунта при смене привязки или отключении. Пять поддерживаемых
  площадок имеют по одной текущей привязке, поэтому для общего бюджета не
  нужен отдельный проход вытеснения. Миграция удаляет прежние снимки без
  привязки и слишком большие записи. Триггеры при вставке и обновлении
  защищают лимит размера, включая уже открытые связи старой версии.
  Слишком большая новая подборка возвращается вызывающему, а прежний
  снимок остаётся доступен при запуске или при сбое сети.
- Повторные `Retry-After` ограничены одним часом; cooldown применяется к
  408, 425, 429, 500, 502, 503 и 504. Счётчики `rate_limits` и
  `cooldown_blocks` входят в `telemetry::Received`.

## Implementation

- `app2/src/music/negative_cache.rs`
- `app2/src/music/page_cache.rs`
- `app2/src/music/search_cache.rs`
- `app2/src/music/library/playlist_source.rs`
- `app2/src/storage/home_cache.rs`
- `app2/src/ui/music/prefetch.rs`
- `app2/src/ui/lyrics/prefetch.rs`
- `app2/src/playback/worker/driver/resolve/prefetch.rs`
- `app2/src/ui/components/artwork/cache.rs`
- `app2/src/ui/components/artwork/cache/refresh.rs`
- `app2/src/storage/sound_cache.rs`
- `app2/src/storage/sound_cache/publish.rs`

## Verification

- `storage::sound_cache::publish::tests::disconnect_removes_owned_audio_and_rejects_late_publication`
  — запоздалая публикация после отключения, сохранение общего файла и прежнего
  качества, независимые публикации публичного и локального источников.

## Constraints

- Кэш не хранит токены и приватные ключи.
- Бюджеты задаются в байтах, не только в количестве объектов.
