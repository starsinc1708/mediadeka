---
id: cache.architecture
status: implemented
type: architecture
sources:
  - app2/src/ui/components/artwork/cache.rs
  - app2/src/ui/components/artwork/cache/refresh.rs
  - app2/src/storage/sound_cache.rs
  - app2/src/storage/sound_cache/publish.rs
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
```

## Layers

| Кэш | Владелец | Ключ | Предел |
| --- | --- | --- | --- |
| Метаданные провайдера | `music::page_cache` | provider/object/region | TTL и LRU |
| HTTP-соединения | `providers::transport` | агент | пул ureq |
| Обложки на диске | `ui::components::artwork::disk` | source URL | бюджет диска |
| Декодированные варианты | `ArtworkCache::recent` | `ArtworkRequest` | 64 записи / 24 MiB |
| Сжатые оригиналы | `ArtworkCache::originals` | `ArtworkSource` | 24 / 20 MiB после обработки загрузки |
| Устаревшие варианты | `ArtworkCache::stale_variants` | `ArtworkRequest` | 16 / 8 MiB |
| Скачанное аудио | `sound_cache` | `LikeIdentity` | LRU по байтам |

## Invariants

- `stale_variants` ограничены по количеству и байтам; вытесненные изображения
  освобождаются через `cx.defer(drop_image)`.
- Неудачная загрузка обложки помнится 20 секунд, затем источник повторяется;
  ошибка не отравляет кэш на сессию.
- Очистка дискового кэша обложек очищает recent, originals и stale.
- Аудио, скачанное под аккаунтом, удаляется при его отключении, если на файл
  не ссылается другой профиль; файл ставится в `sound_cache_garbage` и
  удаляется после коммита.
- Незавершённые файлы в `sound-cache/partial` старше семи дней удаляются при
  открытии профиля. Подтверждённое аудио перемещается из временной папки
  в основной кэш под транзакцией SQLite. При повторном открытии файлы
  новой схемы без записи в индексе удаляются под тем же writer lock.
- Prefetch обрабатывает связанные объекты отдельно от ближайших строк.
  Окно опережающего чтения пересчитывается при изменении видимого диапазона,
  включая resize с неизменной первой строкой.

## Implementation

- `app2/src/ui/components/artwork/cache.rs`
- `app2/src/ui/components/artwork/cache/refresh.rs`
- `app2/src/storage/sound_cache.rs`
- `app2/src/storage/sound_cache/publish.rs`

## Constraints

- Кэш не хранит токены и приватные ключи.
- Бюджеты задаются в байтах, не только в количестве объектов.
