---
id: architecture.model
status: implemented
type: architecture
sources:
  - app2/src/model.rs
  - app2/src/model/reference.rs
  - app2/src/model/video_file.rs
  - app2/src/model/provider.rs
  - app2/src/model/page.rs
  - app2/src/model/content_version.rs
  - app2/src/model/home.rs
  - app2/src/model/playlist.rs
  - app2/src/model/lyrics.rs
  - app2/src/model/link.rs
depends_on: []
used_by:
  - architecture.overview
  - architecture.module-boundaries
  - integrations.provider-contract
  - integrations.lrc-red
---

# Доменная модель

## Responsibility

Хранить общий словарь домена ниже провайдеров: идентификаторы площадок,
ссылки на объекты, домашние полки, страницы каталога, элементы плейлиста,
тексты песен, правила идентификаторов площадок и поддерживаемые расширения
видеофайлов.

## Contracts

```rust
pub enum ProviderId { Spotify, YouTubeMusic, YandexMusic, SoundCloud, Jellyfin, OpenSubsonic }
pub struct ObjectRef { pub provider: ProviderId, pub kind: ObjectKind, pub id: String }
pub(crate) enum ContentVersion { Explicit, Clean, Unknown }
pub(crate) struct MusicPage { pub reference: ObjectRef, pub title: String, pub content_version: Option<ContentVersion>, .. }
pub struct Home { pub title: String, pub items: Vec<HomeItem>, .. }
pub struct Playlist { pub name: String, pub tracks: Vec<PlaylistTrack>, .. }
pub(crate) fn valid_id(provider: ProviderId, kind: ObjectKind, id: &str) -> bool;
pub(crate) fn jellyfin_item_id(id: &str) -> bool;
pub(crate) fn is_video_file(path: &Path) -> bool;
pub(crate) fn playlist_id(provider: ProviderId, item: &HomeItem) -> Option<String>;
pub(crate) fn scoped_key(kind: ObjectKind, id: &str) -> String;
pub(crate) fn parse_scoped_key(value: &str) -> Option<(ObjectKind, &str)>;
```

## Invariants

- Модуль не зависит ни от одного модуля crate: только `serde`, `url`, `std` и
  ICU-нормализация не требуются (нормализация текста живёт здесь же).
- Форматы идентификаторов площадок описаны в `model::reference`. Провайдеры
  и музыка переиспользуют проверки модели. Для нативного ID Jellyfin
  адаптер и видеотека вызывают `jellyfin_item_id`.
- `model::video_file::is_video_file` проверяет расширение без учёта регистра
  и без обращения к файловой системе. Его используют локальный сканер,
  наблюдатель папок и каталог TorrServer.
- Ключи областей `kind:id` строятся и разбираются только через `scoped_key`
  и `parse_scoped_key`. Их байтовое представление входит в сохранённые данные
  и кэш, поэтому изменение формата требует миграции.
- Идентификаторы объектов Jellyfin и OpenSubsonic имеют область профиля.
  Для сравнения таких объектов используются `ObjectRef` и исходный профиль.
  У объектов OpenSubsonic нет публичного URL каталога.
- Доменные типы не выполняют ввод-вывод; HTTP, SQLite и файлы остаются в
  `providers`, `storage` и `music`.
- `MusicPage.content_version` хранит результат проверки конкретной записи.
  Старый снимок без поля читается как `None` и требует одной проверки каталога,
  когда от версии зависит выбор аудио. `Some(Unknown)` означает, что ответ
  уже проверен и не содержит однозначной метки. Метка версии и соответствие
  двух записей требуют отдельных доказательств.
- `Line` хранит оригинальный `text`, необязательную `romanization` и один
  `time_ms`. `Word` содержит временные отметки и диапазоны UTF-16 в
  оригинальном тексте. Романизация не меняет диапазоны и не задаёт свою
  синхронизацию. serde читает старый снимок без `romanization` как `None`
  и опускает поле при записи, если оно пустое (`None`).
- `Source::LrcRed` — самостоятельный источник текста без `ProviderId`.
  `Lyrics::attribution` хранит ссылку на найденную запись lrc.red.
- Публичные пути `mediadeka::providers::ProviderId`, `mediadeka::playlist::*`
  и `mediadeka::music::ObjectRef` сохранены повторным экспортом.

## Data Flow

```mermaid
flowchart LR
    Model[model] --> Providers[providers]
    Model --> Music[music]
    Model --> Storage[storage]
    Model --> Playlist[playlist]
    Providers --> Music
```

## Implementation

- `app2/src/model.rs`
- `app2/src/model/reference.rs` — идентификаторы и публичные адреса объектов
- `app2/src/model/video_file.rs` — поддерживаемые видеоформаты по расширению
- `app2/src/model/provider.rs` — идентификаторы площадок и область профиля
- `app2/src/model/page.rs`, `home.rs`, `playlist.rs`, `lyrics.rs`
- `app2/src/model/link.rs` — разбор публичных ссылок без сети

## Constraints

- Новый тип, нужный одновременно `music` и `providers`, добавляется сюда, а не
  в один из этих модулей.
- Модуль не импортирует GPUI, сеть, SQLite и другие модули crate; это
  проверяет `cargo xtask quality --architecture`.
