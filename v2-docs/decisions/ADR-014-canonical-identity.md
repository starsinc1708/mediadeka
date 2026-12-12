---
id: decision.canonical-identity
status: proposed
type: decision
sources:
  - app2/src/storage.rs
  - app2/src/storage/tests.rs
  - app2/src/storage/library_projection.rs
  - app2/src/storage/catalog_identity.rs
  - app2/src/storage/music.rs
  - app2/src/model/page.rs
  - app2/src/model/playlist.rs
  - app2/src/music/catalog_identity.rs
  - app2/src/music/identity.rs
  - app2/src/music/service/release/evidence.rs
depends_on:
  - domain.canonical-identity
  - persistence.database
  - research.local-first-personal-media
related:
  - architecture.model
  - integrations.musicbrainz
  - integrations.provider-contract
---

# ADR-014: Каноническая идентичность MBID/ISRC

Для TIM-182 принята локальная архитектура с одним владельцем БД.
Расширение схемы claims сохраняет статус proposed до отдельной приёмки.

## Личная медиатека и импорт предпочтений · TIM-182

Профиль настольного приложения владеет одной SQLite и локальной очередью
записи. Обязательного облака, внешнего сервера и платного SDK нет. При
отсутствии аккаунтов доступны локальные файлы, коллекции и история.
OpenSubsonic и Jellyfin служат источниками. Для возможного headless-режима
нужен один владелец БД и доступ через API. Одновременно открывать этот же
файл базы по сети с нескольких компьютеров нельзя.

| Путь данных | Владелец и срок | Действие при отключении |
| --- | --- | --- |
| Файл → локальная дорожка → вхождение в плейлист | Владелец профиля, до явного удаления. Вхождения сохраняют порядок и повторы | Сохранить файл, собственную историю и плейлист |
| Аккаунт → снимок MusicScope | Кэш в области provider, profile, region, slot до обновления, вытеснения или отзыва | Удалить снимок, отклонить поздний ответ старого сеанса |
| Провайдер → catalog_binding → CatalogId исполнителя или издания | Публичный источник или связь с конкретным профилем. Предпочтение указывает на действующую связь | Удалить привязку профиля и зависимое предпочтение. Сохранить ID и redirect при независимом источнике. Удалить осиротевшие цели и их псевдонимы |
| Авторский оригинал → проверенный файл → локальная коллекция | Происхождение, SHA-256 и версия. Подтверждённая связь с каталогом необязательна | Отзыв подключения не служит командой удалить собственный файл |
| Импортируемый сигнал → назначение → агрегат | Проект TIM-188/191. Для каждого поля нужны источник, профиль, поколение, цель, версия согласия, срок и ключ удаления | При отзыве исключить сигнал до чтения, пересчитать производные. Не удалять независимые пользовательские факты |

Снимок лайков не создаёт постоянного пользовательского факта. При ошибке
пагинации старый разрешённый снимок остаётся доступным. Вывод об исчезновении
элемента возможен только после полного прохода соответствующего поколения.
Подтверждённый отзыв имеет приоритет над незавершённым обновлением.

| Источник | Чтение | Запись и назначение |
| --- | --- | --- |
| Локальное хранилище | Файлы и собственные коллекции доступны гостю | Явное добавление в локальный плейлист |
| Spotify, Яндекс Музыка | Снимки профиля, каталог и поток | Добавление в проверенный плейлист выбранного аккаунта. Для Яндекса учитывается ревизия |
| YouTube Music, Jellyfin | Представление подключённого профиля | Добавление при подтверждённом праве редактирования |
| SoundCloud | Включая частичное обновление главной | Чтение плейлистов без замены массива дорожек |
| OpenSubsonic | Каталог сервера и авторизованное чтение аудио | Сам запрос воспроизведения не создаёт постоянную локальную копию |
| MusicBrainz | Проверка идентификаторов и изданий | Обогащение метаданных без переноса пользовательских действий |

Точные операции задаёт [контракт провайдеров](../integrations/provider-contract.md).
OAuth определяет доступ к операциям. Решения о целях использования и сроках
хранения сторонних данных принимает владелец проекта.

TIM-73 устанавливает идентичность записи и версии. TIM-70 выбирает доступный
источник звука и адрес действия в рамках выбранного профиля. Ни прослушивание
альтернативы, ни общие MBID/ISRC не переносят лайк между аккаунтами.
TIM-190 строит страницы All по подтверждённым связям. При неоднозначном
разделении сущности сохраняются исходные наблюдения. Пока адреса и
предпочтения нельзя однозначно перепривязать, запись изменения отклоняется.
Расширение recording должно сохранить единую модель каталога.

[Проверка отключения](../../app2/src/storage/tests.rs)
`disconnecting_last_provider_preserves_local_data_and_live_catalog_redirects`
проходит через Store, отключение последнего Jellyfin и повторное открытие.
Она проверяет исходный WAV, плейлист, историю, обе разновидности redirect,
удаление предпочтения и отказ поздней записи. Проверка не вводит сервер,
полноценные recording-сущности или импорт предпочтений.
[Сравнение архитектур](../research/local-first-personal-media.md) и
[контракт идентичности](../domain/canonical-identity.md) задают границы
последующих изменений.

## Context · исходное состояние до расширения каталога

До расширения каталога Mediadeka хранит `CatalogEntity`
kind `artist` или `album` (`app2/src/storage/catalog_identity.rs`). Запись
(recording) не имеет канонического ID: `MusicPage` хранит `isrc`, но не
recording MBID; `PlaylistTrack` не имеет выделенных ISRC и MBID
(`app2/src/model/page.rs`, `app2/src/model/playlist.rs`). Проверки совпадения
опираются на ISRC, название, исполнителей, версию и длительность
(`app2/src/music.rs`, `app2/src/music/service/release/evidence.rs`).

Следствия текущего состояния:

- ISRC негде хранить с происхождением и уверенностью; повторная проверка
  начинается с нуля.
- Маркеры версии из `music::identity` и явное поле версии помогают
  сравнить две дорожки, но не задают постоянную связь.
- Клиент MusicBrainz получает `tracks[].recording.id`, но отбрасывает его
  (`app2/src/music/links/musicbrainz.rs`).
- Неоднозначность неотличима от отрицательного ответа и не кэшируется
  отдельно.
- Recording MBID и release-group MBID не входят в модель, поэтому «та же
  запись в другом издании» и «другое издание той же группы» нельзя выразить
  без слияния того, что сливать нельзя.

Ограничения:

- Порядок и резервирование определяет [реестр](../persistence/database.md#резервирование-миграций).
  Версии добавляются только в конец. При открытии более новой схемы
  возвращается `StoreError::NewerVersion`.
- `CatalogId`, `catalog_binding`, `catalog_preference` уже используются
  маршрутом, предпочтением и проекцией медиатеки. Ломать их нельзя.
- MusicBrainz ограничивает IP одним запросом в секунду в среднем и требует
  контакт в User-Agent
  ([Rate Limiting](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting),
  проверено 2026-12-06).

## Decision

Ввести один слой идентичности поверх существующей канонической модели.

1. `CatalogId` остаётся ключом. MBID, ISRC и UPC — claims, а не ключи.
2. Уровни: artist, recording, release track, release, release group.
   Recording становится `CatalogEntity` kind `track`; release group остаётся
   claim на release-сущности и не получает отдельной сущности.
3. Для каждого claim хранятся `scheme`, нормализованное значение, `source`,
   `provenance`, `confidence`, `state`, `profile_scope`, `observed_at_ms`.
   `observed_at_ms` — Unix-время в миллисекундах; SQLite хранит его как `i64`,
   поэтому значения выше `i64::MAX` отклоняются.
4. Псевдонимы хранятся отдельно и никогда не являются доказательством.
5. `Ambiguous` и `Conflict` — самостоятельные состояния. Они не создают
   связь и не кэшируются как `not_found`. Неоднозначность запроса истекает в
   `identity_lookup`, история claims сохраняется.
6. Версии сравниваются набором маркеров; разные наборы не сливаются.
7. Fingerprint и similarity остаются кандидатами и не входят в обязательный
   путь.
8. Предлагаются три последовательных этапа. Сначала добавляются
   таблицы наблюдений, затем тип `track`, в конце удаляются теневые копии.

Полные правила — в [канонической идентичности](../domain/canonical-identity.md).

## Implementation status

На базе `eb3cfe4f` уже существуют `CatalogId`, `catalog_entity`,
`catalog_binding`, `catalog_address` и `catalog_preference`. Таблиц `identity_*`
и recording-сущностей нет. На `eb3cfe4f` было 63 записи `MIGRATIONS`; TIM-67
добавил 64–65. Граница сохранена: `catalog_identity`
владеет ключом и привязками, новый слой `identity` — только claims,
состояниями и вердиктами.

Без сети и без записи в БД реализованы:

- `IdentityScheme`, `IdentitySubjectKind`, `IdentityProvenance`,
  `IdentityConfidence`, `IdentityState`, `IdentityClaim`,
  `RecordingIdentity`, `ReleaseIdentity`, `IdentityAssessment`;
- нормализация MBID, ISRC и UPC поверх существующих `valid_mbid`, `isrc` и
  `barcode`, без второй нормализации;
- маркеры версий и правила совпадения recording/release/release group/artist;
- извлечение claims из существующих `MusicPage` (`isrc`, `barcode`,
  `release_details.musicbrainz_release_id`, `artist_details.identity_ids`,
  MusicBrainz artist URL) и `PlaylistTrack`;
- `IdentityTrack` сохраняет release track MBID в `id`; claims
  `ReleaseTrackMbid` из album-треков не создаются до появления
  `identity_release_track` на первом этапе;
- 29 fixture-пар в `app2/src/music/identity/fixtures/pairs.json` и unit-тесты
  `app2/src/music/identity/tests.rs`; покрыты переставленный треклист, наборы
  UPC, конфликт release MBID/UPC, разные album credits, release group, year и
  release kind, несколько artist MBID, отклонённые claims и нулевая длительность.

Реализация находится в `app2/src/music/identity.rs`. Миграции ниже
зафиксированы как proposal; в `app2/src/storage.rs` они не добавлены до
отдельного согласования. Живые запросы MusicBrainz не выполнялись.

Проверки TIM-73: `cargo test --locked --features capture --lib music::identity`
— 11 passed; `cargo fmt --all -- --check`; `cargo clippy --locked --features
capture --lib -- -D warnings`; `cargo xtask quality --docs --comments` — граф
документов согласован (79 на интеграционной ревизии), новых комментариев нет.
Независимое ревью проведено: первый раунд вернул CHANGES_REQUESTED по
release-match (album credits, release group, year, kind), B2/B3/B4 закрыты;
этот коммит исправляет семантический блокер и ожидает повторного ревью.
Полный CI не выполнялся.

## Migration

Следующий SQL — проект. Номера слотов определяет только
[реестр](../persistence/database.md#резервирование-миграций).
Перед регистрацией сверить фактическую схему, не откатывать привязки
OpenSubsonic/Jellyfin к глобальным ключам, сохранить ID, ordinal, адреса,
предпочтения и sqlite_sequence. На копии профиля нужны проверка обновления,
восстановление предварительной копии, quick_check, foreign_key_check
и проверка сохранённых маршрутов и очереди.

### Этап 1: аддитивные таблицы

Ни одна существующая таблица не перестраивается. Миграция только создаёт
новые объекты и индексы.

```sql
CREATE TABLE identity_claim (
    claim_id INTEGER PRIMARY KEY,
    subject_kind TEXT NOT NULL CHECK (subject_kind IN ('artist','album','track')),
    subject_id TEXT NOT NULL,
    scheme TEXT NOT NULL CHECK (scheme IN (
        'musicbrainz_artist','musicbrainz_recording','musicbrainz_release',
        'musicbrainz_release_group','musicbrainz_track','isrc','upc')),
    value TEXT NOT NULL,
    normalized TEXT NOT NULL,
    source TEXT NOT NULL,
    provenance TEXT NOT NULL CHECK (provenance IN (
        'provider_field','provider_link','musicbrainz','file_tag','user','fingerprint')),
    confidence TEXT NOT NULL CHECK (confidence IN (
        'decisive','strong','supporting','candidate')),
    state TEXT NOT NULL CHECK (state IN (
        'candidate','confirmed','rejected','conflict','ambiguous')),
    profile_scope TEXT NOT NULL DEFAULT '',
    observed_at_ms INTEGER NOT NULL CHECK (observed_at_ms >= 0),
    CHECK (length(subject_id) = 32 AND subject_id NOT GLOB '*[^0-9a-f]*'),
    CHECK (length(normalized) BETWEEN 1 AND 128),
    CHECK (profile_scope = '' OR length(profile_scope) <= 2048)
) STRICT;

CREATE UNIQUE INDEX identity_claim_unique
    ON identity_claim (subject_kind, subject_id, scheme, normalized, source, profile_scope);
CREATE INDEX identity_claim_value ON identity_claim (scheme, normalized, state);
CREATE INDEX identity_claim_subject ON identity_claim (subject_kind, subject_id, scheme);

CREATE TABLE identity_alias (
    alias_id INTEGER PRIMARY KEY,
    subject_kind TEXT NOT NULL CHECK (subject_kind IN ('artist','album','track')),
    subject_id TEXT NOT NULL,
    namespace TEXT NOT NULL CHECK (namespace IN (
        'title','artist_credit','release_title','provider_title','mbid_redirect')),
    value TEXT NOT NULL,
    normalized TEXT NOT NULL,
    locale TEXT NOT NULL DEFAULT '',
    source TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL CHECK (created_at_ms >= 0),
    CHECK (length(subject_id) = 32 AND subject_id NOT GLOB '*[^0-9a-f]*'),
    CHECK (length(normalized) BETWEEN 1 AND 512)
) STRICT;

CREATE UNIQUE INDEX identity_alias_unique
    ON identity_alias (subject_kind, subject_id, namespace, normalized, locale, source);
CREATE INDEX identity_alias_lookup ON identity_alias (namespace, normalized);

CREATE TABLE identity_release_track (
    release_mbid TEXT NOT NULL,
    medium INTEGER NOT NULL CHECK (medium > 0),
    position INTEGER NOT NULL CHECK (position > 0),
    track_mbid TEXT NOT NULL,
    recording_mbid TEXT,
    release_id TEXT,
    recording_id TEXT,
    CHECK (length(release_mbid) = 36 AND release_mbid = lower(release_mbid)),
    CHECK (length(track_mbid) = 36 AND track_mbid = lower(track_mbid)),
    CHECK (recording_mbid IS NULL OR
        (length(recording_mbid) = 36 AND recording_mbid = lower(recording_mbid))),
    CHECK (release_id IS NULL OR
        (length(release_id) = 32 AND release_id NOT GLOB '*[^0-9a-f]*')),
    CHECK (recording_id IS NULL OR
        (length(recording_id) = 32 AND recording_id NOT GLOB '*[^0-9a-f]*')),
    PRIMARY KEY (release_mbid, medium, position),
    UNIQUE (release_mbid, track_mbid)
) STRICT;

CREATE INDEX identity_release_track_recording
    ON identity_release_track (recording_mbid) WHERE recording_mbid IS NOT NULL;
CREATE INDEX identity_release_track_entity
    ON identity_release_track (release_id, recording_id) WHERE release_id IS NOT NULL;

CREATE TABLE identity_merge (
    merge_id INTEGER PRIMARY KEY,
    from_id TEXT NOT NULL,
    into_id TEXT NOT NULL,
    evidence TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL CHECK (created_at_ms >= 0),
    reverted_at_ms INTEGER,
    CHECK (length(from_id) = 32 AND from_id NOT GLOB '*[^0-9a-f]*'),
    CHECK (length(into_id) = 32 AND into_id NOT GLOB '*[^0-9a-f]*'),
    CHECK (from_id <> into_id),
    CHECK (reverted_at_ms IS NULL OR reverted_at_ms >= created_at_ms),
    UNIQUE (from_id, into_id)
) STRICT;

CREATE INDEX identity_merge_target ON identity_merge (into_id);

CREATE TABLE identity_lookup (
    lookup_kind TEXT NOT NULL CHECK (lookup_kind IN (
        'musicbrainz_entity','musicbrainz_search','isrc_recordings','release_by_region')),
    query TEXT NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('found','not_found','ambiguous')),
    payload TEXT CHECK (payload IS NULL OR length(payload) <= 65536),
    checked_at_ms INTEGER NOT NULL CHECK (checked_at_ms >= 0),
    expires_at_ms INTEGER NOT NULL CHECK (expires_at_ms >= checked_at_ms),
    CHECK (length(query) BETWEEN 1 AND 512),
    PRIMARY KEY (lookup_kind, query)
) STRICT;

CREATE INDEX identity_lookup_expiry ON identity_lookup (expires_at_ms);

CREATE TABLE identity_backfill (
    scope TEXT PRIMARY KEY,
    cursor TEXT,
    updated_at_ms INTEGER NOT NULL CHECK (updated_at_ms >= 0)
) STRICT;
```

`identity_lookup.payload` хранит только производные идентификаторы
(claim-набор), а не тело ответа MusicBrainz: большой треклист не раздувает
кэш. `identity_merge.evidence` — JSON со ссылками на `claim_id` и схемы,
которые обосновали объединение.

Почему нет внешнего ключа `identity_claim.subject_id → catalog_entity.id`:
subject полиморфен, а второй этап перестраивает `catalog_entity`. Внешний
ключ вынудил бы перестраивать и claim-таблицу в той же транзакции. Целостность
проверяет слой `Store`. Чтение разрешает `redirect_to`. До включения
теневой записи очистка профиля должна удалять его claims и зависимые
записи удаляемых сущностей в той же транзакции.

Запись на первом этапе — shadow: claims пишутся, решения о связях принимаются
старым путём. Автоматический backfill выключен.

### Этап 2: recording-сущности

Расширяется CHECK `catalog_entity.kind` до `('artist','album','track')`.
SQLite не меняет CHECK на месте, поэтому выполняется перестройка по образцу
`catalog_identity::SCOPED_PROVIDER_MIGRATION`.

Порядок в одной транзакции:

```sql
PRAGMA defer_foreign_keys = ON;

CREATE TABLE catalog_entity_v63 AS SELECT * FROM catalog_entity;
CREATE TABLE catalog_binding_v63 AS SELECT * FROM catalog_binding;
CREATE TABLE catalog_address_v63 AS SELECT * FROM catalog_address;
CREATE TABLE catalog_preference_v63 AS SELECT * FROM catalog_preference;

CREATE TABLE catalog_entity_v2 (
    ordinal INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
    kind TEXT NOT NULL CHECK (kind IN ('artist','album','track')),
    redirect_to TEXT,
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
    CHECK (redirect_to IS NULL OR redirect_to <> id),
    UNIQUE (id, kind),
    FOREIGN KEY (redirect_to, kind) REFERENCES catalog_entity_v2 (id, kind)
) STRICT;
INSERT INTO catalog_entity_v2 (ordinal, id, kind, redirect_to)
    SELECT ordinal, id, kind, redirect_to FROM catalog_entity;

CREATE TABLE catalog_binding_v2 (
    binding_id INTEGER PRIMARY KEY,
    entity_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    provider TEXT NOT NULL,
    object_id TEXT NOT NULL,
    native_key TEXT NOT NULL,
    identity_scope TEXT NOT NULL,
    profile_scope TEXT NOT NULL,
    address TEXT,
    CHECK ((provider IN ('jellyfin','opensubsonic') AND profile_scope <> ''
                AND identity_scope = profile_scope)
        OR (provider NOT IN ('jellyfin','opensubsonic') AND identity_scope = '')),
    UNIQUE (kind, provider, native_key, identity_scope, profile_scope),
    FOREIGN KEY (entity_id, kind) REFERENCES catalog_entity_v2 (id, kind)
) STRICT;
INSERT INTO catalog_binding_v2 SELECT * FROM catalog_binding;

CREATE TABLE catalog_address_v2 (
    address TEXT NOT NULL,
    binding_id INTEGER NOT NULL REFERENCES catalog_binding_v2 (binding_id) ON DELETE CASCADE,
    PRIMARY KEY (address, binding_id)
) STRICT;
INSERT INTO catalog_address_v2 SELECT * FROM catalog_address;

CREATE TABLE catalog_preference_v2 (
    entity_id TEXT PRIMARY KEY NOT NULL REFERENCES catalog_entity_v2 (id),
    binding_id INTEGER NOT NULL REFERENCES catalog_binding_v2 (binding_id)
) STRICT;
INSERT INTO catalog_preference_v2 SELECT * FROM catalog_preference;

DROP TABLE catalog_preference;
DROP TABLE catalog_address;
DROP TABLE catalog_binding;
DROP TABLE catalog_entity;

ALTER TABLE catalog_entity_v2 RENAME TO catalog_entity;
ALTER TABLE catalog_binding_v2 RENAME TO catalog_binding;
ALTER TABLE catalog_address_v2 RENAME TO catalog_address;
ALTER TABLE catalog_preference_v2 RENAME TO catalog_preference;

CREATE INDEX catalog_entity_redirect ON catalog_entity (redirect_to);
CREATE INDEX catalog_binding_entity ON catalog_binding (entity_id);

PRAGMA foreign_key_check;
```

Резервные `*_v63` — снимки данных без `STRICT`, CHECK и внешних ключей. Они не
участвуют в работе и служат только источником восстановления. `CREATE TABLE
AS SELECT` поэтому допустим только для них; рабочие `*_v2` создаются с полным
набором ограничений и `STRICT`.

Требования к исполнению:

- `PRAGMA legacy_alter_table` остаётся выключенным: при переименовании
  родителя SQLite обновляет ссылки дочерних таблиц.
- После переименования `sqlite_sequence` должен указывать на
  `catalog_entity`; следующий `INSERT` не переиспользует ordinal.
- До commit проверяются: число строк и множество `id` до/после,
  `PRAGMA foreign_key_check`, отсутствие дублей в `catalog_binding`.
  `execute_batch` не возвращает строки PRAGMA, поэтому проверку выполняет
  Rust-хук после миграции, как `install_catalog_budget` в `Store::open`.
- Теневые таблицы `*_v63` остаются до третьего этапа.

Создание recording-сущности:

- только лениво, при наличии подтверждённого claim и привязки провайдера;
- порог создания — `Decisive` или `Strong` с единственным кандидатом;
  `Candidate` и `Ambiguous` сущность не создают;
- `CatalogBinding::new` расширяется до `ObjectKind::Track`;
- `read_entity` разбирает `track`;
- `confirm_catalog_bindings` используется как есть: generation, redirect и
  предпочтение сохраняют прежнюю семантику;
- массовое создание сущностей для всех треков запрещено.

### Этап 3: завершение

- Удаляются `catalog_entity_v63`, `catalog_binding_v63`,
  `catalog_address_v63`, `catalog_preference_v63`.
- Backfill по умолчанию включён; локальные теги добавляются отдельным
  решением.

### Backfill существующих записей

Этап 1:

- `identity_backfill.scope = 'snapshot'`.
- Курсор идёт по `music_snapshot` со слотами `artist:*` и `album:*`.
- Payload разбирается в Rust как `MusicPage`; SQL не извлекает JSON-поля.
- Claim создаётся только если для `ObjectRef` уже есть `catalog_binding`.
  Новые сущности backfill не создаёт.
- Источники: `release_details.musicbrainz_release_id`, `barcode`,
  `artist_details.identity_ids`.
- Партия: 500 строк или 2 с, затем cursor и commit. Прерванный проход
  продолжается с курсора.
- Ошибка разбора строки пропускается и считается; она не откатывает партию.

Этап 2:

- track-claims появляются при первом открытии страницы трека.
- ISRC и recording MBID пишутся одной транзакцией с привязкой трека.
- `identity_release_track` заполняется из ответа MusicBrainz release, где уже
  есть `media[].tracks[].id` и `recording.id`; дополнительный запрос не нужен.

### Обратная совместимость

- Этап 1 не меняет форму существующих таблиц: текущая логика продолжает
  читать их как раньше.
- Новые поля `MusicPage`/`PlaylistTrack` используют `serde(default)`, поэтому
  снимки без полей читаются.
- Приложение старой версии на более новой схеме получает `NewerVersion`; откат
  приложения возможен только с восстановлением копии профиля.
- Этап 2 сохраняет все `CatalogId`, `binding_id`, адреса и предпочтения.
  Redirect-цепочки и `ordinal` не меняются.
- `identity_claim` не влияет на маршрут, кэш страниц и проекцию медиатеки,
  пока режим не `on`.

### Rollback и флаги

| Флаг | Значения | Действие |
| --- | --- | --- |
| `MEDIADEKA_IDENTITY_MODE` | `off`, `shadow`, `on` | `off` — не читать и не писать claims; `shadow` — писать, читать старым путём; `on` — использовать claims |
| `MEDIADEKA_IDENTITY_BACKFILL` | `0`, `1` | включает ограниченный проход backfill |

- Этап 1: безопасный откат — `off`; таблицы остаются пустыми или
  игнорируются.
- Этап 2: режим по умолчанию `on`; `off` остаётся аварийным выключателем
  чтения claims. Откат схемы — восстановление `*_v63` (offline, при
  выключенных внешних ключах) или копии профиля. Пока третий этап не удалил
  копии, восстановление не требует резервной копии файла.
- Этап 3: копии удалены; откат только из резервной копии профиля.
- `catalog_entity.redirect_to`, созданный объединением, обратим через журнал
  `identity_merge`: unmerge возвращает привязки и предпочтение, если ни одна
  дочерняя запись не зависит от объединённой сущности. Операция выполняется
  отдельным инструментом, не автоматически.
- Каждое объединение записывается в `identity_merge` с доказательством и
  временем; без записи объединение не выполняется.
- Понижение версии БД не поддерживается (`StoreError::NewerVersion`).

## Alternatives

- **MBID как первичный ключ.** MusicBrainz объединяет и перенаправляет MBID;
  локальные объекты без MBID потеряли бы маршрут и предпочтение. Отклонено.
- **Отдельный граф MBID рядом с `CatalogId`.** Две канонические модели,
  расходящиеся при merge. Отклонено.
- **Recording MBID как строка на треке без сущности.** Нельзя хранить
  псевдонимы, неоднозначность и объединение записей между изданиями.
  Отклонено.
- **Только кэш страниц, без таблиц claims.** Повторный запрос при каждом
  решении, лишний трафик к MusicBrainz и потеря происхождения. Отклонено.
- **Перестроить все канонические таблицы на первом этапе.** Один большой шаг без
  безопасного отката. Отклонено в пользу трёх этапов.
- **Кластеризация по fingerprint.** Отпечаток не подтверждает версию и
  издание; высокая цена ошибки. Отклонено как источник идентичности.
- **Сливать по названию, исполнителю и длительности.** Немаркированный
  remaster/live неотличим; это уже известно как ограничение
  `app2/src/music/artist.rs`. Отклонено.

## Consequences

- Появляется единый слой идентичности с историей, уверенностью и
  неоднозначностью; MBID перестаёт быть строкой без происхождения.
- Recording получает канонический ID и может объединяться между изданиями,
  не сливая издания и версии.
- Release group выражается без новой сущности и без слияния deluxe/live.
- Запись claims добавляет транзакцию на страницу; она выполняется на
  исполнителе БД, не в UI-потоке.
- Этап 2 перестраивает четыре небольшие таблицы каталога; теневые копии
  дают откат, но занимают место до третьего этапа.
- Ленивое создание track-сущностей ограничивает рост БД, но не даёт
  глобальной карты записей без обогащения.
- MusicBrainz остаётся источником проверки: бюджет не превышается, polling
  запрещён, User-Agent требует контакта. Отсутствие контакта остаётся
  риском.
- `Ambiguous` и `Conflict` видны в данных, но не в готовом интерфейсе; UI
  появится отдельной задачей.
- Старые версии приложения не открывают новую БД; это осознанная цена
  append-only схемы.
- Fingerprint не входит в это решение и требует отдельного ADR.

## Related

- [Каноническая идентичность](../domain/canonical-identity.md)
- [Доменная модель](../architecture/model.md)
- [MusicBrainz](../integrations/musicbrainz.md)
- [База данных](../persistence/database.md)
- [Контракт провайдеров](../integrations/provider-contract.md)
- `app2/src/storage.rs`
- `app2/src/storage/catalog_identity.rs`
- `app2/src/model/page.rs`
- `app2/src/music/catalog_identity.rs`
