---
id: media.local-library
status: implemented
type: architecture
sources:
  - app2/src/playlist/library/folders.rs
  - app2/src/playlist/library/folders/windows.rs
  - app2/src/storage/playlists/folders.rs
  - app2/src/storage/playlists/imports.rs
  - app2/src/storage/playlists/imports/cache.rs
  - app2/src/ui/settings.rs
  - app2/src/ui/playlist/actions.rs
  - app2/src/ui/playlist/local.rs
  - app2/src/playback/queue.rs
depends_on:
  - persistence.database
  - runtime.executors
used_by: []
related:
  - decision.incremental-folder-index
---

# Локальная медиатека

## Responsibility

Подключить папку, поддерживать её содержимое в актуальном состоянии и не
терять последний снимок при временной недоступности накопителя.

«Настройки → Библиотека и тексты» запускает выбор папки и показывает ход
подключения, отмену и результат. Готовая папка появляется в плейлистах.
Подключение сохраняет текущий маршрут. Разовый импорт папки доступен через
меню «Импорт» коллекции плейлистов.

## Contracts

```rust
pub(crate) enum FolderChange {
    Updated,
    Removed,
}

pub(crate) enum FolderScan {
    Changed,
    Unchanged,
    Retry,
}

pub(crate) fn rescan_local_folder(
    &self,
    id: i64,
    root: &Path,
    cancelled: &AtomicBool,
) -> Result<FolderScan>;

pub(crate) fn apply_local_folder_changes(
    &self,
    id: i64,
    root: &Path,
    changed: &HashMap<PathBuf, FolderChange>,
    cancelled: &AtomicBool,
) -> Result<FolderScan>;
```

## Invariants

- Удаление позиции локального плейлиста проверяет оставшиеся ссылки на её
  канонический путь в той же транзакции. Когда файл уходит из медиатеки,
  плеер удаляет его предстоящие позиции после коммита, сохраняет текущую
  запись и курсор, обновляет предзагрузку и сохраняет новый снимок очереди.

- `local_library_tracks` дедуплицирует пути в SQLite оконной функцией
  `ROW_NUMBER() OVER (PARTITION BY path ORDER BY added, playlist_id, ordinal)`
  и возвращает первое вхождение; ручной `HashSet` не участвует.
- `local_library_matches(words, limit)` применяет к выборке те же слова,
  что и поиск интерфейса, и ограничивает результат в SQL. Слова проходят
  через `mediadeka_normalize` — детерминированную SQL-функцию над
  `model::normalized`, поэтому регистронезависимый поиск, `ё → е` и
  многословные запросы совпадают с индексом.
- Windows watcher использует `ReadDirectoryChangesW` с буфером 64 KiB и
  возвращает абсолютные пути с типом изменения. Удаление и старое имя при
  переименовании передаются как `Removed`. Переполнение или ошибка сбрасывает
  накопленные события и запускает полный скан.
- Пачка применяется одной транзакцией. Для каждого пути сохраняется последнее
  событие до истечения 400 мс с первого события пачки. При конфликте ревизии
  или ошибке записи пачка сохраняется для повторного применения.
- Инкрементально удаляются только пути, которых больше нет; ошибка `stat`,
  отличная от `NotFound`, не удаляет известный трек.
- Для исчезнувшего файла или каталога индекс канонизирует ближайшего
  существующего предка и добавляет оставшуюся часть пути. Так событие через
  символьную ссылку сопоставляется с сохранённым путём и записью кэша тегов.
  Ошибка канонизации, отличная от `NotFound`, сохраняет строки индекса.
- Каталоги пересканируются только по сообщённому поддереву.
- Стейджинг дедуплицирует пути, полученные из события каталога и файла.
- После вытеснения из кэша импорт при следующем сканировании читает теги
  из файла. Отображаемые метаданные остаются в снимке плейлиста.
- Полный скан выполняется при первом подключении, отсутствии watcher,
  переполнении, ошибке, конфликте ревизии и каждые 10 минут.
- Полный скан пустой читаемой точки монтирования сохраняет последний снимок.
  Если инкрементальная обработка видит пустую папку, она удаляет только пути,
  для которых наблюдатель сообщил `Removed` и которые действительно исчезли.
- `local_tag_cache` очищается для удалённых и переименованных путей, при полном
  скане и при удалении подключённой папки.
- При ручном удалении трека или плейлиста проверяются только пути удалённых
  позиций. Кэш тегов и оставшиеся вхождения проверяются по индексам
  `path COLLATE NOCASE`. Записи для общих файлов и файлов в подключённых
  папках сохраняются. Корни папок сравниваются в том же представлении пути,
  в котором индексируются треки.
- Symlink/junction-циклы ограничены каноническим набором и глубиной.

## Data Flow

```mermaid
flowchart LR
    Watch[ReadDirectoryChangesW] --> Debounce[400 ms]
    Debounce --> Apply[apply_local_folder_changes]
    Apply --> Staged[temp.import_track]
    Staged --> Upsert[ordinal + row_number]
    Upsert --> DB[local_playlist_track]
    Overflow --> Rescan[rescan_local_folder]
```

## Implementation

- `app2/src/playlist/library/folders.rs`
- `app2/src/playlist/library/folders/windows.rs`
- `app2/src/storage/playlists/folders.rs`
- `app2/src/storage/playlists/imports.rs`

## Constraints

- Оконные функции SQLite требуют версии 3.25 или новее; bundled rusqlite и
  системные SQLite целевых платформ это выполняют.
- Не удалять строки при недоступном накопителе.
- Не выполнять сканирование на foreground-потоке.
