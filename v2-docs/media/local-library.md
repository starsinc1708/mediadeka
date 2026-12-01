---
id: media.local-library
status: implemented
type: architecture
sources:
  - app2/src/playlist/library/folders.rs
  - app2/src/playlist/library/folders/windows.rs
  - app2/src/storage/playlists/folders.rs
  - app2/src/storage/playlists/imports.rs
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

## Contracts

```rust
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
    changed: &[PathBuf],
    cancelled: &AtomicBool,
) -> Result<FolderScan>;
```

## Invariants

- Windows watcher использует `ReadDirectoryChangesW` с буфером 64 KiB и
  возвращает абсолютные пути; переполнение или ошибка даёт полный скан.
- События копятся 400 мс; пачка применяется одной транзакцией.
- Инкрементально удаляются только пути, которых больше нет; ошибка `stat`,
  отличная от `NotFound`, не удаляет известный трек.
- Каталоги пересканируются только по сообщённому поддереву.
- Стейджинг дедуплицирует пути, полученные из события каталога и файла.
- Полный скан выполняется при первом подключении, отсутствии watcher,
  переполнении, ошибке, конфликте ревизии и каждые 10 минут.
- Пустая читаемая точка монтирования не публикует пустой плейлист.
- `local_tag_cache` очищается для удалённых и переименованных путей, при полном
  скане и при удалении подключённой папки.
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

- Не удалять строки при недоступном накопителе.
- Не выполнять сканирование на foreground-потоке.
