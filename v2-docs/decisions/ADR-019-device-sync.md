---
id: decision.device-sync
status: proposed
type: decision
sources:
  - app2/src/storage.rs
  - app2/src/storage/backup.rs
  - app2/src/storage/playlists.rs
  - app2/src/storage/history.rs
  - app2/src/storage/likes.rs
  - app2/src/storage/pins.rs
  - app2/src/storage/space_view.rs
  - android/app/src/main/java/io/github/starsinc1708/mediadeka/LocalLibrary.kt
depends_on:
  - research.device-sync
  - persistence.database
  - persistence.profile-backup
  - security.credentials
  - media.shared-listening
related:
  - media.listening-history
  - media.local-video
  - decision.musicscope-scope
---

# ADR-019 — Архитектура Mediadeka Sync

Status: Proposed. Требует подтверждения MAIN LEAD как глобального координатора
и записи номеров миграций в реестр; правовые вопросы остаются за владельцем.
Вход для независимых Security и Architect — [пакет ревью](ADR-019-review-package.md).
Актуальные решения MVP-1 и обязательные правки — в
[резолюции после ревью](../research/adr-019-review-resolution.md).

## Context

Пользователь хочет продолжать работу на нескольких устройствах без
обязательного облака Mediadeka и без потери данных при одновременных правках.
Исследование [TIM-140](../research/device-sync.md) уже сравнило варианты и
исключило полную синхронизацию SQLite, Syncthing профиля, `cr-sqlite` на всей
базе и обязательный сервер. Резервная копия профиля
([persistence.profile-backup](../persistence/profile-backup.md)) закрывает
ручной перенос и восстановление, но не совместную работу.

Нужен отдельный контур данных. Очередь, текущая позиция и вывод принадлежат
устройству; credentials не покидают устройство; аудио и производные кэши не
синхронизируются. Android пока не имеет локальной базы пользовательских
данных, поэтому сначала получает только desktop-сценарий.

## Decision

### 1. Транспорт и границы

- **MVP-1 — `FolderTarget`.** Пользователь выбирает папку; target хранит
  иммутабельные зашифрованные пакеты операций и курсоры. WebDAV/Nextcloud —
  второй транспорт, S3 — позже. Multi-target и LAN вне MVP-1. Сервер
  Mediadeka, аккаунт Mediadeka и облачный биллинг не обязательны.
- **LAN — после MVP-1.** Прямая передача между сопряжёнными устройствами по
  явному адресу. Broad discovery не используется; доверие к подсети
  отсутствует. LAN-адаптер не переиспользует TLS/CA совместного прослушивания:
  у sync свой протокол и threat model.
- **Файлы, аудио, кэши и очередь не передаются.** Передача воспроизведения —
  отдельный сценарий TIM-103/TIM-163, а не операция sync.
- Android подключается после появления локальной БД плейлистов, лайков,
  истории и настроек; отсутствие Android не блокирует desktop.

### 2. Классы данных

MVP-1 синхронизирует только `smart_playlist`, provider `pinned_object`
(membership; порядок локален) и `interface_language`, опционально opaque
`space_view`. История, локальные плейлисты и состав, лайки, видео, очередь,
настройки с device-local ключами и статистика в MVP-1 не синхронизируются.
Таблица ниже описывает полную модель после MVP-1.

| Класс | Данные | Правило |
| --- | --- | --- |
| Секреты | OAuth refresh/access, cookies, API keys, vault, пароли target | Никогда не синхронизировать; вход и target credentials на каждом устройстве |
| Синхронизируемые | локальные плейлисты (метаданные и состав), smart playlists, площадочные лайки и локальные лайки с контентным id, закрепления, `space_view`/`space_selection`, настройки без device-local ключей, журнал прослушивания | Append-only журнал и доменные таблицы |
| Локальные | пути файлов, привязка плейлиста к папке (`local_playlist_folder`), локальная медиатека, output device, окно, mini-player geometry, display ids, очередь и позиция, позиции локального видео | Не синхронизировать |
| Производные | `music_snapshot`, `home_cache`, каталог, обложки, lyrics, genius, статистика, аудиокэш | Пересобрать локально |
| Площадочные | Spotify/Jellyfin лайки и плейлисты | Источник истины — площадка; только через её API |

Снимок для sync строится не тем же payload, что backup: `SyncProjection`
исключает локальные пути, `local_playlist_folder`, `mini_player_geometry`,
identity локальных файлов и device-local ключи настроек. Backup остаётся
полной пользовательской копией и может содержать пути. Локальные лайки с
path-based identity не синхронизируются до появления контентного id; это
явное ограничение MVP.

`space_view` синхронизируется; `space_selection` синхронизируется как
подсказка, но профильный выбор без действующей привязки на устройстве
игнорируется. `local_video_resume` в MVP не синхронизируется: `file_key`
зависит от пути, mtime и размера и не является контентным id. Привязка
плейлиста к папке остаётся локальной; синхронизируются метаданные и состав
плейлиста, но не путь папки и не файловая идентичность.

### 3. Идентичность устройства

```sql
CREATE TABLE sync_device (
    device_id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    signing_public_key BLOB NOT NULL,
    agreement_public_key BLOB NOT NULL,
    created_at_ms INTEGER NOT NULL,
    last_seen_at_ms INTEGER,
    revoked_at_ms INTEGER,
    epoch INTEGER NOT NULL
) STRICT;

CREATE TABLE sync_identity (
    entity TEXT NOT NULL,
    local_id TEXT NOT NULL,
    sync_id TEXT NOT NULL,
    PRIMARY KEY (entity, local_id),
    UNIQUE (entity, sync_id)
) STRICT;
```

- `device_id` — 128-битный случайный публичный идентификатор устройства.
  Хранится в sync-таблицах этого устройства (`sync_device`, ссылки в ops) и
  участвует в подписи; секретом не является. Приватный seed и приватные ключи
  Ed25519/X25519 — только в vault. `device_id` и `sync_identity` не входят в
  backup профиля. После restore sync-состояние сбрасывается: создаётся новый
  `device_id` и новая пара ключей, а прежняя запись устройства помечается
  отозванной.
- Ключ подписи Ed25519 и ключ согласования X25519 создаются на устройстве;
  приватный seed и приватные ключи — только в vault, публичные ключи — в
  `sync_device`.
- `sync_id` — стабильный ULID сущности, создаётся при первом включении sync.
  Локальные AUTOINCREMENT id и path-based identity не попадают в `sync_op`;
  `sync_identity` связывает их с `sync_id`. Локальные плейлисты, закрепления
  и smart playlists получают `sync_id` при первом sync; папка и её путь
  остаются локальными.
- Имя устройства задаёт пользователь; отображаемое имя не является ключом.
- `epoch` — поколение мастер-ключа. В MVP-1 `epoch` равен 1 и не ротируется.
  Отозванное устройство сохраняет ключ и может читать любые объекты этой
  эпохи, которые получит, включая опубликованные после отзыва.

### 4. Сопряжение и отзыв

1. Устройство A создаёт target и мастер-ключ, показывает pairing bundle:
   адрес target, публичный `device_id` A, эфемерный X25519-ключ, nonce, срок
   действия и одноразовый код/QR. Target не считается доверенным каналом
   обмена ключами.
2. Устройство B вводит код, генерирует свою пару ключей и отправляет
   X25519-публичный ключ и подпись nonce по каналу ответа сопряжения.
3. A и B показывают SAS, выведенный из транскрипта; пользователь сравнивает
   его на обоих экранах и подтверждает. A добавляет B в зашифрованный реестр
   устройств и передаёт мастер-ключ в обёртке на ключ B; KDF, AEAD, AAD и
   подпись обёртки фиксируются в спецификации.
4. Обе стороны сохраняют приватный seed и ключи в vault и проверяют подпись
   первого пакета.
5. Отзыв автора: проверив актуальную запись registry, доверенные устройства
   отклоняют ops от B. Кто вправе менять registry, как подтверждается его
   версия и с какого момента применяется решение — открытые условия ревью.
6. Доступ к чтению FolderTarget зависит от разрешений на папку и её зеркала.
   У приложения нет универсального способа сменить credentials или отозвать
   доступ к папке. Отзыв автора сам по себе не отзывает чтение. Для
   криптографического ограничения доступа к будущим данным пришлось бы
   сменить ключ или пространство; это за пределами согласованного MVP-1.

Коды сопряжения одноразовые, живут ограниченное время и не попадают в логи.
Автоматического доверия по подсети, mDNS-имени или имени пользователя нет.

### 5. Шифрование и формат объекта

- XChaCha20-Poly1305 на объект; ключ объекта — HKDF-SHA256 от мастер-ключа,
  `device_id` и `object_id`.
- Мастер-ключ не хранится в target. Target credentials — отдельные секреты
  vault; TLS обязателен, E2EE его не заменяет.
- Пакет: версия, `device_id`, `seq`, `epoch`, подпись Ed25519, зашифрованный
  payload. Метаданные минимизируются: без названий треков, путей и провайдера
  в открытом виде.
- Повторная доставка идемпотентна по `op_id`; старые `seq`/`epoch`
  игнорируются.
- Пакет ограничен по размеру и количеству ops; превышение отклоняется без
  применения. Код сопряжения ограничен по времени и числу попыток; при
  превышении устройство требует новый код.
- Метаданные минимизируются, а размеры пакетов выравниваются, чтобы target не
  раскрывал точное число треков по длине объекта.
- Резервная копия профиля не шифруется и не является sync-объектом; её
  хранение — ответственность пользователя.

### 6. Версионирование и журнал изменений

```sql
CREATE TABLE sync_op (
    op_id TEXT PRIMARY KEY NOT NULL,
    device_id TEXT NOT NULL REFERENCES sync_device(device_id),
    seq INTEGER NOT NULL,
    entity TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    payload BLOB NOT NULL,
    epoch INTEGER NOT NULL,
    lamport INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL,
    UNIQUE (device_id, seq)
) STRICT;
CREATE INDEX sync_op_entity ON sync_op (entity, entity_id, lamport);

CREATE TABLE sync_cursor (
    device_id TEXT NOT NULL,
    scope TEXT NOT NULL,
    applied_seq INTEGER NOT NULL,
    lamport INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (device_id, scope)
) STRICT;

CREATE TABLE sync_version (
    entity TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    lamport INTEGER NOT NULL,
    device_id TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (entity, entity_id)
) STRICT;

CREATE TABLE sync_tombstone (
    entity TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    deleted_at_ms INTEGER NOT NULL,
    lamport INTEGER NOT NULL,
    device_id TEXT NOT NULL,
    PRIMARY KEY (entity, entity_id)
) STRICT;

CREATE TABLE sync_ack (
    device_id TEXT NOT NULL,
    scope TEXT NOT NULL,
    applied_seq INTEGER NOT NULL,
    lamport INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (device_id, scope)
) STRICT;
```

`payload` — BLOB с ciphertext. `epoch` обязателен, потому что пакет
отозванного поколения нельзя применять даже при валидной подписи. `sync_ack`
хранится в зашифрованном реестре target и определяет horizon для compaction.
Доменные singleton-таблицы не получают колонку `lamport`: версия сущности
живёт в `sync_version`, а локальная таблица — проекция. Порядок состава
плейлиста переносится fractional-index строкой в payload; локальный
`ordinal` пересчитывается.

- `seq` монотонен на устройстве; `lamport` задаёт детерминированный порядок.
- Применение ops и обновление курсора — одна транзакция `Immediate`.
- Tombstone хранится не менее 90 дней и удаляется только при подтверждении
  всеми активными устройствами через `sync_ack`.
- Начальная синхронизация — `SyncProjection`, затем ops. `SyncProjection`
  исключает пути, папки, device-local настройки и path-based identity; это не
  сериализация backup.
- Target хранит immutable objects: объект не перезаписывается, повтор с теми
  же байтами идемпотентен, другие байты по тому же имени — конфликт.
  В целевой схеме `scope` входит в `sync_op` и `sync_cursor`; курсор двигается
  только по непрерывному префиксу `seq`. Достоверный
  сохранённый high-water mark обнаруживает откат ниже уже наблюдавшейся
  границы `scope`; сам listing не выявляет скрытый хвост, которого клиент
  ещё не видел. Кто удостоверяет и хранит high-water mark, в том числе для
  первого подключения или восстановления, остаётся условием ревью.

### 7. Разрешение конфликтов

| Сущность | Правило |
| --- | --- |
| История прослушивания | Union по `play_id`; дубликат игнорируется. `play_id` добавляется в `listening_history` отдельной миграцией и бэкфиллится |
| Статистика | Не синхронизируется; отдельные агрегаты, пересчёт — вне MVP |
| Лайк | LWW по `(target, profile)`; площадка — источник истины; локальный intent отдельно |
| Плейлист (метаданные) | LWW по `lamport`, tie-break `device_id`; удаление — tombstone |
| Состав плейлиста | Add/remove ops; remove-wins до нового add с большим `lamport`; порядок — fractional index |
| Smart playlist | LWW по правилам; состав производный |
| Настройки | LWW по ключу через `sync_version`; device-local ключи исключены |
| `space_view`/pins | LWW; допустимо локальное переопределение |
| Видео-позиция | В MVP не синхронизируется: `file_key` зависит от пути, mtime и размера. Контентный id — отдельная задача |
| Очередь/позиция | Не синхронизируется; отдельный playback handoff |

Destructive-конфликт (удаление плейлиста, массовое удаление) не применяется
молча: пользователь видит его до применения. Часы ОС не используются как
порядок.

### 8. Offline и reconnect

- Sync выключен по умолчанию; включается выбором target, пароля, устройств и
  категорий.
- Ошибка или недоступность target не блокирует запуск, воспроизведение и
  локальные записи. Неотправленные ops лежат локально и повторяются.
- Курсор и `seq` позволяют продолжить с места остановки; повторный пакет не
  меняет состояние.
- Rollback target (старый курсор/снимок) обнаруживается и не откатывает новые
  данные без подтверждения.
- `local_change` не синхронизируется. Перед применением ops sync проверяет
  журнал локальных намерений: непустые намерения по синхронизируемым
  сущностям сначала применяются и удаляются в той же транзакции, а при
  повреждённом журнале sync блокируется до восстановления. Sync не должен
  конкурировать с отложенной записью настроек, иначе восстановленные значения
  будут перезаписаны после restart.

### 9. UX и согласие

- Согласие на каждую категорию; новые категории требуют нового согласия.
- Экран pairing/revoke показывает устройства, отпечатки, дату последней связи
  и статус.
- Отчёт sync: устройство, категория, количество ops, код ошибки; без названий,
  путей и тел.
- Восстановление из копии и sync — разные действия; backup не считается
  target.

## Consequences

- Появляется второй контур хранения и журнал ops; доменные таблицы остаются
  источником истины для чтения.
- Нужны миграции под `sync_device`, `sync_identity`, `sync_op`,
  `sync_cursor`, `sync_version`, `sync_tombstone`, `sync_ack`, плюс
  `play_id` в `listening_history` только вместе с историей. Диапазон 74–80
  зарезервирован в [реестре миграций](../persistence/database.md); реестр —
  единственный источник действующих номеров. `play_id` в MVP-1 не вводится.
  Четырёх миграций недостаточно.
- Android требует локальной БД до подключения; desktop не ждёт Android.
- E2EE и отзыв устройства добавляют криптографические зависимости; до
  реализации нужен технический аудит крейтов и проверка на Rust 1.100.
- Синхронизация истории увеличивает объём; нужен предел и дедупликация по
  `play_id`; это вне MVP-1.

## Alternatives

- **Полная копия SQLite** — отклонено: секреты, кэши, WAL, конфликтные копии.
- **Syncthing профиля** — отклонено: файловая синхронизация не даёт merge.
- **`cr-sqlite` на всей БД** — отклонено: triggers, FTS, STRICT, миграции.
- **Обязательный сервер Mediadeka** — отклонено: стоимость, доверие, аккаунт.
- **P2P iroh до Phase 1** — отложено до доказанной потребности.
- **Общий CRDT документа** — только пилот для отдельного документа, не всей
  базы.

## Open questions

1. Подтверждение MAIN LEAD: диапазон 74–80 зарезервирован в
   [реестре миграций](../persistence/database.md); точный состав и владелец
   таблиц sync фиксируются там же. Порядок `play_id` в `listening_history`
   относится к истории и вне MVP-1.
2. Первый target-адаптер MVP-1 — `FolderTarget`; WebDAV/Nextcloud — второй,
   S3 — позже. Лицензионный вопрос остаётся за владельцем.
3. Нужен ли LAN-транспорт в MVP TIM-102 или достаточно target-адаптера.
4. Политика перешифрования при отзыве устройства: полная или только будущие
   объекты.
5. Android: схема локальной БД и миграции — отдельная задача TIM-105.
