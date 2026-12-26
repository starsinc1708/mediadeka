---
id: domain.canonical-identity
status: proposed
type: architecture
sources:
  - app2/src/model.rs
  - app2/src/model/page.rs
  - app2/src/model/playlist.rs
  - app2/src/model/link.rs
  - app2/src/music.rs
  - app2/src/music/catalog_identity.rs
  - app2/src/music/identity.rs
  - app2/src/music/artist.rs
  - app2/src/music/recording.rs
  - app2/src/music/sound.rs
  - app2/src/music/links/musicbrainz.rs
  - app2/src/music/links/http.rs
  - app2/src/music/service.rs
  - app2/src/music/service/release/evidence.rs
  - app2/src/music/library/index.rs
  - app2/src/music/negative_cache.rs
  - app2/src/music/page_cache.rs
  - app2/src/storage.rs
  - app2/src/storage/catalog_identity.rs
  - app2/src/storage/music.rs
  - app2/src/providers/transport/budget.rs
  - app2/src/providers/spotify/catalog.rs
  - app2/src/providers/jellyfin/catalog.rs
  - app2/src/providers/opensubsonic/catalog.rs
  - app2/src/providers/yandex/catalog.rs
  - app2/src/providers/youtube/catalog.rs
  - app2/src/providers/soundcloud/catalog.rs
depends_on:
  - architecture.model
  - integrations.provider-contract
  - integrations.musicbrainz
  - persistence.database
used_by: []
related:
  - architecture.module-boundaries
  - cache.architecture
  - media.local-library
---

# Каноническая идентичность

## Responsibility

Определять, когда два объекта каталога, трека, издания или локального файла
обозначают одну и ту же сущность. Документ фиксирует уровни идентичности,
внешние доказательства (MBID, ISRC, UPC/EAN, треклист), происхождение и
уверенность, псевдонимы, область профиля и правила неоднозначности.

`CatalogId` остаётся единственным ключом Mediadeka. MBID и ISRC — внешние
идентификаторы, которые подтверждают или опровергают связь, но не заменяют
канонический ID и не входят в ключи маршрутов и кэша страниц.

Матрица силы сигналов MusicBrainz описана в
[MusicBrainz: идентичность записей](../integrations/musicbrainz.md). Здесь
фиксируются уровни, состояния и хранение канонической модели.

## Контекст открытия карточки

В пространстве одной площадки (Главная, Библиотека или История) обычный
переход на трек, альбом или артиста этой площадки читает исходный профиль и
не запускает поиск второго источника. Внутренний ID каталога остаётся прежним;
он не подменяет выбранную площадку предпочтительным источником агрегата.
Контекст наследуют вложенные переходы и Back, но не глобальный поиск и не
закладка без истории. Меню источников или действие «Найти на площадке»
явно запрашивает обычное сопоставление; «Все» использует его сразу.
Предзагрузка связанных объектов читает конкретные адреса, не выполняя
сопоставление. Профиль, проверенные привязки, штатные сроки свежести и
отмена при уходе со страницы остаются обязательными.

## Уровни идентичности

| Уровень | Канонический носитель | Внешний ID | Что подтверждает | Что не подтверждает |
| --- | --- | --- | --- | --- |
| Artist | `CatalogEntity` kind `artist` | artist MBID | исполнителя | запись, издание, кредит под другим именем |
| Recording | `CatalogEntity` kind `track` (proposed, миграция 69) | recording MBID; ISRC | конкретную звукозапись (один микс/версию) | издание, позицию, страну, треклист |
| Release track | строка `identity_release_track` | track MBID | позицию записи на конкретном носителе издания | идентичность записи между изданиями |
| Release | `CatalogEntity` kind `album` | release MBID; UPC/EAN + треклист | конкретное издание и его треклист | запись вне издания, другие издания, группу |
| Release group | claim на release-сущности | release-group MBID | группу изданий (album/single/EP) | конкретное издание и запись; издания внутри группы остаются раздельными |

ISRC идентифицирует sound recording, а не песню: разные записи, edits, remix и
remaster получают собственные ISRC, одна запись имеет один ISRC во всех странах
([MusicBrainz ISRC](https://musicbrainz.org/doc/ISRC), проверено 2026-12-06).
Отсюда: равный ISRC подтверждает запись, но не издание; равный release MBID
подтверждает издание, но не запись; release group группирует, но не склеивает
издания.

Release track MBID — не recording MBID. Текущий клиент MusicBrainz берёт
`media[].tracks[].id` как `PlaylistTrack.id` и отбрасывает
`tracks[].recording.id` (`app2/src/music/links/musicbrainz.rs`). Это разделение
сохраняется: позиция издания хранится отдельно от записи. Строка
`identity_release_track` ключуется release MBID; `release_id` и `recording_id`
заполняются, когда каноническая сущность уже подтверждена.

## Существующая каноническая модель

| Факт | Путь |
| --- | --- |
| `CatalogId` — 32 hex, генерируется SQLite `lower(hex(randomblob(16)))` | `app2/src/music/catalog_identity.rs`, `app2/src/storage/catalog_identity.rs` |
| `CatalogEntity` содержит `id`, `kind`, `bindings`, `preferred` | `app2/src/music/catalog_identity.rs` |
| `catalog_entity.kind` ограничен `artist`/`album`; `catalog_binding` требует `profile_scope`, совпадающий с `identity_scope` для Jellyfin и OpenSubsonic | `app2/src/storage/catalog_identity.rs` |
| `CatalogBinding::new` принимает только `Artist` и `Album` | `app2/src/music/catalog_identity.rs` |
| `MusicPage` хранит `isrc`, `barcode`, `release_details.musicbrainz_release_id`, `artist_details.identity_ids` | `app2/src/model/page.rs` |
| Recording MBID и release-group MBID в модели отсутствуют | `app2/src/model/page.rs` |
| `PlaylistTrack` не хранит выделенных ISRC, recording MBID или release track MBID; в публичной странице MusicBrainz `id` содержит release track MBID | `app2/src/model/playlist.rs`, `app2/src/music/links/musicbrainz.rs` |
| `valid_mbid`: 36 символов, дефисы на позициях 8/13/18/23, хотя бы одна ненулевая hex-цифра | `app2/src/model/link.rs` |
| `isrc()`: удаляет дефисы, верхний регистр, `CC` — буквы, `OOO` — буквы/цифры, `YY`/`SSSSS` — цифры | `app2/src/music.rs` |
| `barcode()`: 12–14 цифр, ведущие нули удаляются | `app2/src/music.rs` |
| `same_object` для трека использует ISRC при наличии у обеих сторон, иначе название, исполнителей, версию и длительность | `app2/src/music.rs` |
| Проверка издания: `compatible`, затем release MBID, затем UPC + название, затем точная каталожная ссылка | `app2/src/music/service/release/evidence.rs` |
| Совместимость вариантов релиза использует общие маркеры версии (EN/RU) | `app2/src/music/artist.rs`, `app2/src/music/identity.rs` |
| Подтверждённая связь трека (`ConfirmedLink`) хранит `platform`, `id`, `url`, `evidence`, `checked_at` | `app2/src/music.rs`, `app2/src/storage/music.rs` |

`CatalogId` не заменяется MBID: MBID может подтверждать связь, но маршрут,
кэш и предпочтение объекта остаются на `CatalogId`.

### Проекция лайков в All (ограниченный срез TIM-190)

Строка не создаёт связи записей по близким метаданным: совпадение названия,
альбома, исполнителей и длительности недостаточно, в том числе для двух
Lossless-версий или Clean/Explicit с одинаковыми тегами. Применяются исходные
идентификаторы и уже сохранённые связи. Проекция читает привязки и активные
неотозванные аккаунты в одном SQLite-снимке, без запроса на каждый трек.
Локальный файл участвует при наличии связи; при смене аккаунта его собственный
лайк не изменяется. Выбор источника возвращает исходный PlaylistKey и трек этой
строки, а не идентификатор другого источника.

Это не точная идентичность мастера или устойчивый CatalogId трека: исторические
`confirmed_track_link` не различают ручное и автоматическое основание записи,
а ранее сохранённые связи каталога могут содержать устаревшие сопоставления.
Их повторная квалификация и разрешение конфликтов отложены до TIM-182/TIM-73;
срез не переносит лайки, не переписывает старые связи и не подтверждает
готовность канонических страниц артиста или издания.

Новые подтверждения при ручном выборе соответствия записывают признак
`reviewed` в JSON цели `confirmed_track_link`. При последующем
автоматическом подтверждении той же цели признак сохраняется. Резолвер
версий учитывает его только при актуальном профиле и независимо проверяет
признак Explicit и совместимость издания.

## Contracts

Существующие типы не меняются. Ниже — proposed-контракт; он реализуется
миграциями 68–70 ([ADR-014](../decisions/ADR-014-canonical-identity.md)).

```rust
pub(crate) enum IdentityScheme {
    ArtistMbid,
    RecordingMbid,
    ReleaseMbid,
    ReleaseGroupMbid,
    ReleaseTrackMbid,
    Isrc,
    Upc,
}

pub(crate) enum IdentityProvenance {
    ProviderField,
    ProviderLink,
    MusicBrainz,
    FileTag,
    User,
    Fingerprint,
}

pub(crate) enum IdentityConfidence {
    Decisive,
    Strong,
    Supporting,
    Candidate,
}

pub(crate) enum IdentityState {
    Candidate,
    Confirmed,
    Rejected,
    Conflict,
    Ambiguous,
}

pub(crate) struct IdentityClaim {
    pub subject: CatalogId,
    pub scheme: IdentityScheme,
    pub value: String,
    pub normalized: String,
    pub source: String,
    pub provenance: IdentityProvenance,
    pub confidence: IdentityConfidence,
    pub state: IdentityState,
    pub profile_scope: Option<String>,
    pub observed_at_ms: u64,
}

pub(crate) struct RecordingIdentity {
    pub recording_mbid: Option<String>,
    pub isrc: Vec<String>,
    pub release_track_mbid: Option<String>,
    pub ambiguous: bool,
}

pub(crate) struct ReleaseIdentity {
    pub release_mbid: Option<String>,
    pub release_group_mbid: Option<String>,
    pub profile_scope: Option<String>,
    pub ambiguous: bool,
}

pub(crate) enum IdentityMatch {
    Same,
    Different,
    Ambiguous,
    NotChecked,
}

pub(crate) struct IdentityAssessment {
    pub artist: IdentityMatch,
    pub recording: IdentityMatch,
    pub release: IdentityMatch,
    pub release_group: IdentityMatch,
    pub link_created: bool,
    pub state: IdentityState,
}
```

Ранее предложенный `IdentityVerdict` в коде отсутствует. Фактический API
разделяет результат по уровням (`IdentityMatch`) и состояние сущности
(`IdentityState`) от решения о привязке (`link_created`): `Confirmed` при
`link_created = false` означает подтверждённую сущность без общей привязки
профилей. `observed_at_ms` — Unix-время в миллисекундах; верхняя граница —
`i64::MAX`, потому что SQLite хранит `observed_at_ms` как `i64`.

`IdentityTrack` сохраняет release track MBID в `id`, а также исходные
`artists`/credits. Создание claims `ReleaseTrackMbid` из album-треков отложено
до `identity_release_track` (миграция 68); одна запись может легально
присутствовать на нескольких изданиях и не становится от этого неоднозначной.

`RecordingIdentity` добавляется к странице трека, `ReleaseIdentity` — к
странице издания. Новые поля `MusicPage` и `PlaylistTrack` используют
`#[serde(default, skip_serializing_if = ...)]`, чтобы старые снимки в
`music_snapshot` читались без миграции JSON.

Локально реализованная часть контракта находится в
`app2/src/music/identity.rs`: перечисления выше, `IdentityClaim::new`,
`normalize_mbid`, `normalize_isrc`, `normalize_upc`, `version_markers`,
`assess`, `claims_from_page`, `recording_identity` и `release_identity`.
`IdentitySubject` описывает пару для проверки без сети и читает существующие
`MusicPage`/`PlaylistTrack`; `catalog_identity` остаётся владельцем `CatalogId`
и привязок. Сохранения claims нет до миграции 68. Поля `MusicPage` пока не
расширены: `IdentitySubject` извлекает recording MBID только из claims,
которых в текущей модели нет.

Область применения уровней:

- `RecordingIdentity` не участвует в выборе издания.
- `ReleaseIdentity` не участвует в идентичности записи.
- `release_group_mbid` хранится как claim на release-сущности; отдельной
  сущности release group нет.
- Recording становится `CatalogEntity` kind `track` только после миграции 69.
  До неё ISRC и recording MBID не создают новых сущностей.

## Provenance и confidence

| Confidence | Сигналы | Правило |
| --- | --- | --- |
| `Decisive` | recording MBID, release MBID, artist MBID, точная каталожная ссылка | один уникальный кандидат подтверждает связь |
| `Strong` | ISRC, UPC/EAN + полный упорядоченный треклист, release-group MBID | подтверждает свой уровень; release group не сливает издания |
| `Supporting` | длительность, число треков, год, кредиты, метка | только согласованность; сам по себе связь не создаёт |
| `Candidate` | нормализованные название/исполнитель/версия, поиск MusicBrainz, AcoustID/Chromaprint | только кандидат для проверки |

Правила:

- Повторение одного и того же источника не повышает уверенность.
- Два независимых `Strong`-сигнала (например, ISRC и release MBID) могут
  подтвердить связь, если они не противоречат друг другу.
- `ProviderField` не становится `Confirmed` автоматически: провайдер мог
  положить внешний ID другого издания или версии. Нужна проверка
  совместимости уровня.
- Числовая оценка допустима только для ранжирования кандидатов
  (`AcoustID score`, similarity). Она не хранится как доказательство и не
  повышает `IdentityConfidence`.
- `source` — короткое имя источника (`spotify`, `yandex`, `musicbrainz`,
  `picard`, `local-tag`), `provenance` — класс источника.

## Aliases

Псевдонимы нужны для поиска и отображения, но не являются доказательством.

| Namespace | Пример | Использование |
| --- | --- | --- |
| `title` | локализованное название записи | расширение поискового запроса |
| `artist_credit` | вариант credited-имени | поиск исполнителя |
| `release_title` | локализованное название издания | поиск издания |
| `provider_title` | название в каталоге площадки | сопоставление подписи |
| `mbid_redirect` | старый MBID после объединения | переход к актуальному MBID |

- Псевдоним нормализуется тем же `normalized()` (`app2/src/model.rs`).
- Псевдоним никогда не создаёт связь и не участвует в `verify`/`same_object`.
- Локаль хранится отдельно; один и тот же текст на разных языках не
  считается конфликтом.
- `mbid_redirect` меняет только цель запроса, не идентичность сущности.

## Profile scope

- MBID и ISRC глобальны: они не зависят от профиля.
- `profile_scope` claim фиксирует, откуда пришло наблюдение, и не расширяет
  видимость объекта.
- Привязка площадки (`CatalogBinding`) остаётся областью профиля для Jellyfin
  и OpenSubsonic: `identity_scope` равен `profile_scope`
  (`app2/src/storage/catalog_identity.rs`).
- Claim из профиля A не создаёт привязку объекта профиля B. Для B нужны
  собственные доказательства: совпадение числового ID между серверами ничего
  не значит.
- Объединение записей глобально, но выбор предпочтительной привязки остаётся
  per-binding. Интерфейс не показывает объект чужого профиля без его
  собственной привязки.
- Проекция медиатеки применяет фильтр профиля до раскрытия объединённой
  записи: объединение не расширяет набор видимых объектов.
- `ProviderId::is_profile_scoped` — единственное место проверки области
  провайдера (`app2/src/model/provider.rs`). `IdentitySubject::from_page` и
  `claims_from_page` не создают субъект или claim для Jellyfin/OpenSubsonic без
  переданного непустого `profile_scope`; для глобальных провайдеров
  `profile_scope` нормализуется в `None`, поэтому глобальные MBID/ISRC не
  разделяются по профилю. `IdentitySubject::from_track` не знает провайдера:
  вызывающий слой передаёт `profile_scope` только для профильного источника, а
  для глобального — `None`; профильный claim не расширяется на другой профиль.

## Ambiguity и конфликты

| Состояние | Условие | Результат |
| --- | --- | --- |
| `Confirmed` | единственный кандидат с достаточным доказательством | связь создаётся |
| `Ambiguous` | два равных кандидата или несколько MBID одного уровня | связи нет; кандидаты сохраняются |
| `Conflict` | противоречие идентификаторов (MBID против ISRC, версия против MBID, издание против треклиста) | связи нет; оба claim сохраняются |
| `Rejected` | кандидат опровергнут | повторно не предлагается без новых данных |

- `Ambiguous` не равно `not_found`: нельзя кэшировать как отрицательный ответ.
- `Conflict` не разрешается большинством голосов; требуется внешнее
  доказательство более сильного уровня.
- У артиста допускается не более одного MBID; два MBID — `Ambiguous`
  (`app2/src/music/artist.rs`).
- Один публичный URL MusicBrainz не может указывать на два разных релиза;
  иначе `Missing` (`app2/src/music/links/musicbrainz.rs`).
- Неоднозначность запроса истекает через `identity_lookup`; claim-история
  сохраняется для аудита.
- `Confirmed` живёт до опровержения.

## Правила совпадений

### Нормализация

- Текст: `normalized()` — нижний регистр, `ё → е`, разделители схлопываются
  (`app2/src/model.rs`).
- MBID: без учёта регистра, all-zero UUID отклоняется (`valid_mbid`).
- ISRC: удалить дефисы, верхний регистр, проверить 12 символов
  (`app2/src/music.rs`).
- UPC/EAN: 12–14 цифр, ведущие нули удаляются (`barcode`).
- Длительность: ±2 с для ISRC-альтернативы (`app2/src/music/sound.rs`),
  ±3 с на трек для издания (`app2/src/music/service/release/evidence.rs`).

### Маркеры версии

Множество версий сравнивается как набор канонических токенов. Разные наборы
не сливаются, даже если название, исполнитель и длительность совпали.

```text
deluxe, expanded, live, remaster, remastered, clean, explicit,
instrumental, acoustic, unplugged, radio edit, edit, remix, mix,
extended, demo, mono, stereo, a cappella, karaoke, sped up, nightcore,
cover, tribute
```

Синонимы на русском (`делюкс`, `живой`, `ремастер`, `ремикс`, `инструментал`,
`акустика`, `радио-версия`, `чистая версия`) приводятся к тем же токенам.
Дискография карточки артиста и проверка издания разбирают исходный заголовок
до нормализации, а не все слова названия. Источники признака: отдельное поле
версии или конечное уточнение в круглых/квадратных скобках либо после тире с
пробелами. Учитываются известные маркеры и конечные подписи
`Live at/in/from <место>` и `Remaster(ed) by <участник>`; сами атрибуты не
удостоверяются. Неизвестное уточнение внутри цепочки пропускается,
но не скрывает предыдущий явный маркер: `(Clean) [Bonus Tracks]` и
`(Explicit) [Bonus Tracks]` несовместимы. Произвольный подзаголовок
`(Live Forever)` не считается признаком концертной версии. Для Deluxe,
Live и Remaster поддерживается также короткое традиционное окончание без скобок.
Оно снимается как один из элементов цепочки: `(Live) [Bonus Tracks] Deluxe`
сохраняет признак Live, а `(Clean) Deluxe` не смешивается с `(Explicit) Deluxe`.
Традиционный хвост не захватывает текст внутри предыдущих скобок.
После тире `— Live at Wembley Deluxe` сохраняет два признака: Live и Deluxe.
Окончание не отделяется, если оно единственный атрибут места: `— Live at Deluxe`
остаётся только Live. Полная подпись после тире по-прежнему подходит для
точного сравнения с явно заданной версией.

Различные явно указанные версии не объединяются даже при одинаковом
отображаемом названии. Если версия задана только с одной стороны, другая
должна иметь соответствующее окончание. Одновременные Clean и Explicit
неоднозначны. Равный набор маркеров не заменяет доказательство издания
и не устанавливает фактическую цензуру файла. Метод не распознаёт все
свободные текстовые описания; отсутствие признака не доказывает тождество.

Фикстура TIM-190 проверяет 36 пар релизов с общим release MBID: отличия
версий, локализованные названия, обычные слова Clean/Cover, конфликт явных
полей, составные окончания и сохранение профилей источников. Целевой
Rust-стенд проверил группировку в обоих направлениях с адаптированными
типами данных; это не приёмка нативной карточки, API или сохранённых записей.

- Обе стороны без маркеров: версия неизвестна, но это не доказательство
  совпадения.
- Одна сторона с маркером, другая без: автоматической связи нет (кандидат).
- Оба набора равны: версии совместимы.
- Наборы различаются: `NoLink`; при равном MBID/ISRC — `Conflict`.
- При общем recording MBID и непересекающихся ISRC конфликт ID сохраняется
  отдельно от результата сравнения записей: Explicit против Clean даёт
  `recording=different`, а метка только с одной стороны — `not_checked`.

### Точные совпадения

| Сигнал | Вердикт |
| --- | --- |
| Равный recording MBID, одинаковый набор версий | `SameRecording` |
| Равный ISRC (в любой записи с дефисами), те же название, исполнители, версия, длительность ±2 с | `SameRecording` |
| Равный release MBID и совместимые album credits, release group, year, release kind, count, UPC и tracklist | `SameRelease` |
| Равный UPC/EAN и полный упорядоченный треклист | `SameRelease` |
| Равный release-group MBID | `SameReleaseGroup`; издания остаются раздельными |
| Равный artist MBID в разных регистрах | `SameArtist` |
| Точная активная каталожная ссылка на издание | `SameRelease` |

При равном release MBID фактически проверяются доступные `track_count`,
UPC-множества, упорядоченный треклист, album artists/credits, release-group
MBID, year и release kind. Отсутствующее у одной стороны поле не блокирует
`SameRelease`; противоречие любого доступного поля даёт `Conflict`. Дополнительный
UPC при общем основном коде совместим; конфликт создаёт только отсутствие
общего UPC.

Если на месте дорожки источник вернул системную строку «Недоступный трек»
без метаданных записи, сравнение изданий проверяет остальные позиции и
сохраняет подтверждённую связь. Для новой связи по UPC/EAN требуется
треклист без таких строк. Автоматическое выравнивание дорожек для
воспроизведения по-прежнему требует проверяемых записей на всех позициях.

### Ложные совпадения

| Сигнал | Вердикт |
| --- | --- |
| Равный ISRC, но версия `Live`/`Remaster`/`Clean` | `NoLink`; при равном MBID — `Conflict` |
| Равный ISRC, разные recording MBID | `Conflict`; связь не создаётся |
| Разные recording MBID, равные название/исполнитель/длительность | `NoLink` |
| Равный release MBID, другой треклист/порядок/количество | `Conflict` |
| Равный release MBID, другие album credits, release group, year или kind | `Conflict` |
| Равный UPC, переставленный треклист | `NoLink` |
| Нет общего UPC при разных штрихкодах | `NoLink` |
| Одинаковое название, разные исполнители | `NoLink` |
| Один URL → два разных release MBID | `Ambiguous` (текущий код: `Missing`) |
| Совпали только название или только длительность | `NoLink` |
| Совпал fingerprint score без ISRC/MBID | `Candidate`, не `SameRecording` |
| Один и тот же числовой ID Jellyfin/OpenSubsonic в разных профилях | `NoLink` без независимого доказательства |

## Fixture matching rules

Правила проверяются табличными fixture-тестами: без сети, по одной записи на
пару. Реализованный набор — `app2/src/music/identity/fixtures/pairs.json`;
каждый элемент содержит пару `left`/`right` и ожидаемый вердикт по каждому
уровню. Fixture использует форму `IdentitySubject`, которая читает те же поля,
что `MusicPage`/`PlaylistTrack`.

```text
fixture: identity/pairs.json
left:  { kind, title, artists, duration, isrc?, version?, barcode?, claims[] }
right: { ... }
expected:
  artist?: same | different | ambiguous | not_checked
  recording: same | different | ambiguous | not_checked
  release: same | different | ambiguous | not_checked
  release_group: same | different | ambiguous | not_checked
  link: created | not_created
  state: confirmed | ambiguous | conflict | candidate
```

Набор включает 31 пару. Для общего recording MBID и непересекающихся ISRC
отдельно проверяются Explicit/Clean и односторонняя метка версии. Остальные
случаи включают переставленный треклист при
равном release MBID, несколько UPC, дополнительный UPC, конфликт release
MBID/UPC, разные album credits, release group, year и release kind, два artist
MBID, отклонённый claim и нулевую длительность. Каждая пара проверяется в обоих направлениях.

Обязательный набор пар:

| # | Левая сторона | Правая сторона | Ожидание |
| --- | --- | --- | --- |
| 1 | ISRC `US-ABC-24-00123`, 182 с | ISRC `USABC2400123`, 182 с, те же title/artists | `same recording`, `link created` |
| 2 | ISRC тот же, `version = Live` | без версии | `different`, `link not_created` |
| 3 | recording MBID `A`, ISRC `X` | recording MBID `A`, ISRC `Y` | `same recording`, `conflict`, оба ISRC сохранены |
| 4 | recording MBID `A` | recording MBID `B`, те же title/artists/duration | `different`, `link not_created` |
| 5 | нет MBID/ISRC, title/artists/duration | те же, `duration` отсутствует у одной стороны | `not_checked`, `link not_created` |
| 6 | release MBID `R`, 13 треков | release MBID `R`, 12 треков | `conflict`, `link not_created` |
| 7 | release MBID `R`, локализованные названия | release MBID `R`, тот же треклист | `same release` |
| 8 | release-group MBID `G`, `Deluxe` | release-group MBID `G`, без Deluxe | `same release_group`, `release different` |
| 9 | UPC `886443927087`, порядок 1–13 | тот же UPC, тот же порядок | `same release` |
| 10 | тот же UPC, порядок 2,1,3… | — | `different`, `link not_created` |
| 11 | artist MBID в нижнем регистре | тот же MBID в верхнем | `same artist` |
| 12 | один URL | два разных release MBID | `ambiguous` (текущий код: `Missing`) |
| 13 | fingerprint 0.97, нет ISRC/MBID | recording MBID `A` | `not_checked`, `link not_created` |
| 14 | `Remastered 2011` | без маркера | `not_checked`, `link not_created` |
| 15 | `Clean`, ISRC `X` | `Explicit`, ISRC `X` | `conflict`, `link not_created` |
| 16 | Jellyfin track `42`, профиль A | Jellyfin track `42`, профиль B, другой ISRC | `different`, `link not_created` |
| 17 | recording MBID `A`, профиль A | recording MBID `A`, профиль B | `same recording`; привязки остаются раздельными |
| 18 | release track MBID `T`, recording `A` | release track MBID `T`, recording `B` | позиция совпадает, запись `different` |

Существующие тесты, которые fixture-набор не должен ломать:
`equal_isrc_requires_compatible_recording_metadata`,
`equal_upc_does_not_hide_a_different_tracklist` (`app2/src/music/tests.rs`),
`release_needs_stable_evidence_and_rejects_edition_conflicts`,
`exact_musicbrainz_release_handles_localized_title_and_id_conflicts`
(`app2/src/music/service/release/tests.rs`),
`a_release_mbid_groups_localized_titles_but_deluxe_stays_separate`,
`musicbrainz_artist_url_is_exact_and_date_fullness_is_preserved`
(`app2/src/music/artist/tests.rs`).

## Fingerprint и similarity

Fingerprint и similarity — отдельные механизмы, а не идентичность.

- AcoustID/Chromaprint в зависимостях отсутствуют; `lofty` читает только теги
  (`app2/Cargo.toml`). До отдельного решения fingerprint не входит в рабочий
  путь.
- Fingerprint допустим только для локального файла, только при явном
  включении, только при отсутствии MBID/ISRC и только как кандидат.
- Fingerprint не подтверждает издание, версию или страну и не даёт права
  объединять remaster/live/clean/remix.
- Similarity (название, исполнитель, альбом, длительность) используется для
  ранжирования кандидатов и для существующего поиска альтернативного потока;
  она не повышает `IdentityConfidence` выше `Candidate`.
- Порог score калибруется отдельно; неподтверждённый порог — NOT VERIFIED.
- [TIM-147: proposed ADR-022](../decisions/ADR-022-local-fingerprint-candidates.md)
  оставляет подсказку вне `recording_mbid` и `claims`: действующий resolver
  читает также `Candidate` и может принять подсказку за независимый MBID.
  Офлайн-опыт не изменил код приложения, claims или схему.
- Отпечаток нельзя вычислять для сетевого потока до получения аудио.

## Cache

| Данные | Ключ | Срок | Хранение |
| --- | --- | --- | --- |
| Подтверждённый/отклонённый claim | `subject_kind, subject_id, scheme, normalized, source, profile_scope` | до опровержения | `identity_claim` |
| Псевдоним | `namespace, normalized, locale` | до вытеснения | `identity_alias` |
| Позиция издания | `release_mbid, medium, position` | живёт с изданием | `identity_release_track` |
| Положительный ответ MusicBrainz | `lookup_kind, query` | 30 суток | `identity_lookup` |
| Отрицательный ответ (404/`Missing`) | `lookup_kind, query` | 24 часа | `identity_lookup` |
| Неоднозначность | `lookup_kind, query` | 24 часа | `identity_lookup` как `ambiguous` |
| Временная ошибка | — | не кэшируется | применяется `Retry-After`/cooldown |
| Страница каталога | профиль, регион, `ObjectRef` | Track 1 сутки, Album 3 суток, Artist 1 час, Collection 15 мин, Playlist 5 мин, Station 3 мин | `music_snapshot` (`app2/src/music/page_cache.rs`) |
| Сопоставление объектов | `region, provider, kind, object_id` | 5 мин lease, 1 ч повтор, 24 ч пусто, завершено — `i64::MAX` | `music_match` (`app2/src/music/service.rs`) |
| Ошибка страницы | scope и поколение | 15 с сеть, 60 с отказ площадки, 64 записи | `app2/src/music/negative_cache.rs` |

- Отрицательный результат одной площадки не отменяет проверку другой.
- `Conflict` не кэшируется как `not_found`; он пересматривается при новом
  доказательстве.
- Регион входит в ключ только там, где влияет на выбор издания. `XW` не
  отбрасывается, `ZZ` не фильтрует страну.

## API budget и refresh

Официальные правила MusicBrainz
([Rate Limiting](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting),
проверено 2026-12-06):

- в среднем не более 1 запроса в секунду с IP; превышение даёт HTTP 503 на
  все запросы до снижения темпа;
- для «anonymous» User-Agent действует отдельный порог около 50 запросов/с;
- глобальный порог сервиса — около 300 запросов/с;
- User-Agent обязателен и содержит контакт:
  `Application name/<version> ( contact-url | contact-email )`;
- не опрашивать сервис для обнаружения изменений и не запускать пакетные
  задания в фиксированное время суток.

Текущая реализация:

- интервал 1,25 с и ожидание слота до 3 с
  (`app2/src/music/links/musicbrainz.rs`) — лимит 1 запрос/с соблюдается;
- общий бюджет `PublicLinks`: 4 параллельно, 1 фоновая, 8 токенов/с
  (`app2/src/providers/transport/budget.rs`, таблица в
  [HTTP-транспорте](../integrations/http-transport.md));
- 429/503 → `Retry-After`, иначе 60 с; пауза 1 с…7 суток
  (`app2/src/music/links/http.rs`);
- User-Agent — `Mediadeka/<version>` без контакта; это не соответствует
  официальному формату (`app2/src/music/links/http.rs`);
- не более 4 кандидатов на площадку
  (`MAX_CANDIDATES_TO_VERIFY`, `app2/src/music/service.rs`).

Бюджет обогащения:

| Уровень | Источник | Сеть MusicBrainz |
| --- | --- | --- |
| 0 | поля провайдера: ISRC, release MBID, artist MBID, треклист | нет |
| 1 | подтверждение точной каталожной ссылки | существующие `url` + `release`, recording MBID берётся из того же ответа |
| 2 | явная проверка записи или ISRC по запросу пользователя | предлагаемый предел: 4 кандидата на объект, 25 запросов на действие, 100 в час |
| 3 | фоновая массовая проверка | запрещена по умолчанию; только opt-in, случайные интервалы |

- Обогащение не входит в путь воспроизведения.
- Проход по всей медиатеке запрещён: треки обогащаются по требованию.
- Повторный запрос сущности — не раньше 30 суток и только для нового решения.
- При совпадении MBID после объединения записей выполняется один переход по
  redirect; поведение API для merge не проверено (NOT VERIFIED).

## Миграция

Номера слотов определяет [реестр БД](../persistence/database.md#резервирование-миграций).
До включения миграций TIM-73 действуют текущие привязки исполнителей и
изданий. Предложенное расширение сохраняет их идентификаторы.

1. Добавить таблицы claim/alias/release track/lookup/merge/backfill.
   Теневая запись для артистов и изданий сохраняет старый путь чтения.
2. Расширить `catalog_entity` типом `track`, лениво создавать сущности
   записей и их claims, переключить чтение.
3. После проверки совместимости удалить теневые копии и включить backfill.

Детали таблиц, порядка перестройки, backfill, флагов и rollback —
[ADR-014](../decisions/ADR-014-canonical-identity.md).

## Invariants

- `CatalogId` — единственный ключ сущности; MBID/ISRC не входят в маршруты и
  ключи кэша страниц.
- `subject_kind` claim совпадает с `kind` сущности; соответствие проверяет
  слой `Store`, потому что subject полиморфен.
- Recording MBID не подтверждает издание; release MBID не подтверждает
  запись; release-group MBID не склеивает издания.
- Release track MBID не равен recording MBID.
- Remaster, live, clean, remix, instrumental, acoustic, radio edit и другие
  версии не объединяются по сходству названия, исполнителя или длительности.
- ISRC подтверждает запись, но не версию релиза.
- При конфликте идентификаторов связь не создаётся; частичное совпадение не
  повышается до подтверждения.
- Объединение записывается в `identity_merge` с доказательством; объединение
  без журнала запрещено.
- Псевдоним и similarity не являются доказательством идентичности.
- Fingerprint не подтверждает издание и версию.
- Профильная привязка не расширяется на другой профиль без собственного
  доказательства.
- `Ambiguous` не кэшируется как `not_found`.
- Сеть не выполняется в UI-потоке; отмена проверяется до и после запроса;
  `Retry-After` соблюдается.
- Логи не содержат тел ответов и пользовательских секретов.

## Implementation

- `app2/src/model.rs`, `app2/src/model/page.rs`, `app2/src/model/playlist.rs`
- `app2/src/music.rs`
- `app2/src/music/catalog_identity.rs`
- `app2/src/music/identity.rs`
- `app2/src/music/identity/tests.rs`
- `app2/src/music/identity/fixtures/pairs.json`
- `app2/src/music/artist.rs`
- `app2/src/music/links/musicbrainz.rs`
- `app2/src/music/service.rs`
- `app2/src/music/service/release/evidence.rs`
- `app2/src/music/sound.rs`
- `app2/src/music/page_cache.rs`, `app2/src/music/negative_cache.rs`
- `app2/src/storage.rs`
- `app2/src/storage/catalog_identity.rs`
- `app2/src/storage/music.rs`
- `app2/src/providers/{spotify,jellyfin,opensubsonic,yandex,youtube,soundcloud}/catalog.rs`

## NOT VERIFIED

- Поведение MusicBrainz при lookup объединённого MBID (301/404) и сохранение
  `inc` после redirect.
- Полнота выдачи `/ws/2/recording?query=isrc:` и лимит результатов поиска.
- Наличие recording MBID и release-group MBID в неиспользуемых полях живых
  ответов Spotify, Яндекс Музыки, YouTube Music и SoundCloud.
- Уникальность ISRC в живых данных площадок (один ISRC на несколько записей).
- Поведение Jellyfin `ProviderIds.MusicBrainzReleaseGroup` на разных серверах.
- Реальный размер `catalog_entity`/`catalog_binding` у пользовательских
  профилей и длительность перестройки в миграции 69.
- Порог и калибровка AcoustID score.
- Фактическая блокировка текущего User-Agent без контакта.
- Живые ответы MusicBrainz, запись `media[].tracks[].recording.id`,
  release-group и merge-редиректы: реальные запросы не выполнялись.
- Независимое ревью TIM-55 не выполнялось: документ подготовлен Architect и
  требует отдельного Reviewer до реализации.

## Risks

- Ошибочный внешний ID от площадки может создать ложную связь, если
  `ProviderField` подтверждать без проверки совместимости.
- `barcode()` удаляет ведущие нули: разные коды могут сравниться как равные.
  Новый слой обязан использовать существующую функцию, а не свою нормализацию.
- Переиспользование ISRC лейблом или сборником делает ISRC недостаточным;
  при конфликте побеждает recording MBID, связь не создаётся.
- Немаркированный remaster неотличим по метаданным; исправление возможно
  только явным маркером или внешним ID.
- `PlaylistTrack` не имеет выделенных ISRC/MBID: массовое обогащение потребует
  запроса страницы на каждый трек и упрётся в бюджет.
- Spotify relink хранит исходный и играемый ID (`app2/src/music/recording.rs`);
  без учёта `original` одна запись распадётся на две.
- Перестройка `catalog_entity` в миграции 69 затрагивает таблицы маршрутов;
  ошибка порядка DROP/RENAME ломает существующие привязки.
- Глобальное объединение записей может скрыть легитимно разные версии, если
  маркеры версии неполны.
- Использование supplementary data MusicBrainz — `OWNER_REVIEW_REQUIRED`;
  применимые условия проверяет владелец. Граница core/supplementary в полях
  API не проверена.

## Verification

- Проверены пути и символы: `CatalogId`, `CatalogEntity`, `CatalogBinding`,
  `valid_mbid`, `isrc`, `barcode`, `same_object`, `verify`,
  `edition_qualifiers`, `MAX_CANDIDATES_TO_VERIFY`, `MIGRATIONS`,
  `NewerVersion`.
- Официальные страницы MusicBrainz (ISRC, Rate Limiting) прочитаны
  2026-12-06.
- TIM-73: `cargo test --locked --features capture --lib music::identity` —
  11 passed; `cargo fmt --all -- --check`; `cargo clippy --locked --features
  capture --lib -- -D warnings`; `cargo xtask quality --docs --comments` — граф
  документов согласован (79 на интеграционной ревизии), комментариев нет.
  Независимое ревью: первый раунд CHANGES_REQUESTED по release-match закрыт
  B2/B3/B4; семантический блокер release-match исправлен, ожидается повторное
  ревью. Полный CI и живая сеть не выполнялись.

### Проекция результатов публичных каталогов

Для первых двух точных совпадений имени артиста после нормализации поиск запрашивает действующие URL-связи MusicBrainz в пределах бюджета запроса. Имя выбирает кандидата для проверки. Объединение требует совпадения типизированного адреса или подтверждённого идентификатора. Конфликтующие владельцы адреса исключают эту связь. При отсутствии ответа исходная выдача остаётся доступной. Карточка сохраняет адреса источников и доступную обложку без вывода прав воспроизведения из метаданных.

Единственный общий ISRC допускает группировку при совпадении названия, основного исполнителя, альбома и маркеров версии без противоречий года или MBID. Группа релизов и издание остаются отдельными объектами.

В общем поиске подтверждённые группы библиотеки проецируются на сохранённые и сетевые результаты с приоритетом доступного действия. Профильные ID сохраняют область аккаунта. Плейлисты и позиции трек-листов не участвуют в такой группировке. Дискография и рекомендации различают версии. Обычная выдача скрывает провайдера и внешние ссылки, технические сведения карточки сохраняют адреса источников.
