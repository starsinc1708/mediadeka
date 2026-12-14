---
id: media.musicscope-scope
status: draft
type: architecture
sources:
  - app2/src/model/provider.rs
  - app2/src/model/playlist.rs
  - app2/src/providers.rs
  - app2/src/providers/playlist_edit.rs
  - app2/src/providers/downloads.rs
  - app2/src/music/library.rs
  - app2/src/music/library/index.rs
  - app2/src/music/library/index/filters.rs
  - app2/src/storage/library_projection.rs
  - app2/src/music/likes.rs
  - app2/src/music/recommendations/radio.rs
  - app2/src/music/page_cache.rs
  - app2/src/state.rs
  - app2/src/state/transitions.rs
  - app2/src/state/recovery.rs
  - app2/src/ui/login.rs
  - app2/src/ui/home.rs
  - app2/src/ui/home/feeds.rs
  - app2/src/ui/home/sources.rs
  - app2/src/ui/workspace/routes.rs
  - app2/src/ui/workspace/startup.rs
  - app2/examples/capture_window/profile_resilience.rs
  - app2/src/ui/workspace/toolbar.rs
  - app2/src/ui/history.rs
  - app2/src/ui/history/jobs.rs
  - app2/src/ui/history/fluid.rs
  - app2/src/ui/music.rs
  - app2/src/ui/music/collections.rs
  - app2/src/ui/music/collections/filters.rs
  - app2/src/ui/components/overlay.rs
  - app2/src/storage.rs
  - app2/src/storage/history.rs
  - app2/src/storage/home_cache.rs
  - app2/src/storage/workspace.rs
  - app2/src/storage/collection_layout.rs
  - app2/src/storage/space_view.rs
  - app2/src/storage/collection_listening.rs
  - app2/src/storage/pins.rs
  - app2/src/storage/catalog_identity.rs
  - app2/src/storage/likes.rs
  - app2/src/storage/local_changes.rs
  - app2/src/storage/smart_playlists.rs
  - app2/src/playback.rs
  - app2/src/playback/queue_resume.rs
  - app2/src/playback/capabilities.rs
depends_on:
  - media.musicscope-providers
  - integrations.provider-contract
  - gui.navigation
  - architecture.model
  - media.recommendations
  - persistence.database
used_by: []
related:
  - decision.musicscope-scope
  - media.listening-history
  - media.smart-playlists
  - media.desktop-sound
  - media.local-library
---

# MusicScope: пространство, аккаунт и навигация

## Responsibility

Единый контракт пространства MusicScope: какие пространства существуют, что
является их долговечным ключом, чем пространство владеет и как оно меняется.
Документ не добавляет экраны и не описывает новые API площадок.

Разделяются четыре независимых понятия: пространство аккаунта (что показывает
главная), пространство контента (что выбрано в медиатеке), назначения записи
(метаданные, аудио, вывод, действие) и владелец фоновой задачи.

Построение очереди и списка локальной группы читает SQLite-ранги прежними
порциями, но обращается к строкам неизменяемого `LibraryGeneration` по
ссылке. Временная копия `LibraryRow` со всеми вариантами площадок нужна
только окну виртуального списка, которое владеет видимыми строками; при
создании очереди клонируется только выбранный вариант записи. Блокировка
SQL-проекции отпускается после чтения рангов, прежде чем подбирается
источник воспроизведения. SQL, фильтры, порядок, границы страниц и ключи
выделения не меняются. Последующей приёмке сравнить состав и стартовый ранг
очереди, локальные группы и отмену при большой коллекции.

## Пространства

**Пространство аккаунта** — одно на окно: `ActiveSession` в `app2/src/state.rs`.
Это независимый сеанс Mediadeka или один выбранный профиль площадки.
На новой установке без сохранённого источника сразу открывается рабочая
область «Вся музыка». Главная читает локальный профиль SQLite, инициализация
не ожидает OAuth или сетевую витрину. Витрина YouTube Music без аккаунта
доступна по явному выбору этого источника и использует отдельный гостевой кэш.
Подключение профиля YouTube Music заменяет гостевую витрину в списке
источников. Если выбрана исчезнувшая витрина, главная возвращается в All.

**Пространство контента** — долговечный ключ `Scope` в
`app2/src/music/library/index.rs`: `Local` или `Provider { provider, profile }`.
Он не равен пространству аккаунта: медиатека может показывать другой профиль
или локальные файлы, пока главная показывает выбранный аккаунт.

| Форма | Смысл | Представление в коде | Активное пространство | Назначение записи |
| --- | --- | --- | --- | --- |
| All | Объединение локальных файлов и всех профилей | пустой `Vec<Scope>` (`sources.is_empty()`) в `LibraryLocation`; отсутствие фильтра на главной | Нет | Нет |
| Provider | Все профили одной площадки как один вид | `Option<ProviderId>` чипа главной в `app2/src/ui/home/sources.rs`; `SmartSource::Provider` в `app2/src/storage/smart_playlists.rs` | Нет, разрешается в конкретный профиль или остаётся видом | Нет |
| Profile | Один профиль площадки | `Scope::Provider { provider, profile }`; `ActiveSession::Account`; `FeedSource` | Да | Да, только этот профиль |
| Local | Локальные файлы и локальные плейлисты | `Scope::Local`; `PlaylistKey::Local` | Да | Только локальное хранилище |
| Custom | Именованный набор источников | не вводится | — | — |

Правила:

- `All` — вид для чтения. Пустой список `Scope` означает все источники
  (`LibraryRow::entry` и SQL-проекция в `app2/src/music/library/index.rs`).
- Таблица треков может сузить проекцию по доступности, площадке, качеству,
  версии и дате добавления. Качество опирается на распознанный формат
  локального файла. Дисковый пул читает заголовки только при включённом
  фильтре качества. Нераспознанные контейнеры, отсутствующие файлы и
  потоковые источники без сведений относятся к варианту «Неизвестно».
  Из формата нельзя вывести происхождение мастера.
- Вариант записи берётся из обозначения в конце названия по общему разбору
  выпусков. Дата берётся из проекции записи. Отбор качества и версии
  проверяет одно подтверждённое вхождение и сохраняет всю группу источников
  строки. Воспроизведение учитывает настройку приоритета источников.
  `All` не может быть целью записи, лайка, потока или очереди.
- `Provider` — вид, а не ключ. Чип главной фильтрует полки по площадке и
  скрывает профили внутри одной площадки; это допустимо для отображения, но
  идентичность объектов остаётся профильной. `ProviderId::is_profile_scoped`
  в `app2/src/model/provider.rs` и правило `ObjectRef` из
  [доменной модели](../architecture/model.md) запрещают объединять объекты
  Jellyfin и OpenSubsonic между профилями.
- `Profile` — единственная форма, которая одновременно является пространством
  аккаунта и пространством контента.
- `Local` не является `ProviderId`: у него нет credentials, сети, площадочных
  лайков и назначений плейлистов.
- `Custom` не реализован. `Vec<Scope>` выражает список для проекции, но
  действующий `SpaceKey` распознаёт только `All` / `Local` / один профиль.
  [Правило источника](smart-playlists.md) допускает `Any`, `Local`,
  `Provider` и в версии v2 один точный `Account { provider, profile_id }`.
  Произвольный список профилей правило не хранит. Для повторяемого сценария
  [TIM-146](../research/musicscope-composition.md) рассматривает именованный
  фильтр медиатеки, не новый `Scope`; это только [proposed ADR-021](../decisions/ADR-021-library-source-presets.md).

## Contracts

Существующие типы:

```rust
pub(crate) enum ActiveSession {
    Guest,
    Account {
        provider: ProviderId,
        profile: Profile,
        capabilities: Capabilities,
    },
}

pub(crate) enum Scope {
    Local,
    Provider { provider: ProviderId, profile: String },
}

pub(crate) struct FeedSource {
    pub provider: ProviderId,
    pub profile: Option<String>,
}

pub(crate) struct Capabilities {
    pub home: bool,
    pub profile_selection: bool,
    pub device_code: bool,
}
```

Реализованные добавления:

```rust
impl ActiveSession {
    pub(crate) fn scope(&self) -> Option<Scope>;
    pub(crate) fn space_capabilities(&self) -> SpaceCapabilities;
}

pub(crate) enum SpaceSupport {
    Yes,
    No,
    Unknown,
}

pub(crate) struct SpaceCapabilities {
    pub home: SpaceSupport,
    pub track_radio: SpaceSupport,
    pub like_write: SpaceSupport,
    pub playlist_append: SpaceSupport,
    pub original_download: SpaceSupport,
    pub profile_selection: bool,
    pub device_code: bool,
}

pub(crate) enum SpaceKind {
    All,
    Local,
    Profile,
}

pub(crate) struct ProviderCapabilities {
    pub home: bool,
    pub search: bool,
    pub collections: bool,
    pub track_radio: bool,
    pub station: bool,
    pub recommendations: bool,
    pub like_read: bool,
    pub like_write: bool,
    pub playlist_append: bool,
    pub original_download: bool,
    pub server_history: bool,
    pub scrobble: bool,
    pub guest_home: bool,
    pub profile_selection: bool,
    pub device_code: bool,
}

impl ProviderId {
    pub(crate) const fn capabilities(self) -> ProviderCapabilities;
}
```

`SpaceKind` принадлежит слою хранения и отличает вид `All` от `Local` на
уровне ключа `space_view`; в UI выбор источника остаётся `Option<Scope>`.
`SpaceView` объявлен рядом с `LibraryLocation` в
`app2/src/ui/workspace/routes.rs` и сериализуется вместе с `LibrarySort` и
`LibraryGroup`. Типы реализованы; `SpaceKind` входит в слой хранения,
`SpaceCapabilities` не сохраняется.

`ActiveSession::scope` возвращает `None` для независимого сеанса. Локальные
файлы и плейлисты по-прежнему используют отдельный `Scope::Local`.

`ProviderCapabilities` — декларативная матрица возможностей адаптера в
`app2/src/model/provider.rs`. Она является единственным источником истины для
перечисленных ниже гейтов: `SpaceCapabilities` и `Session::Capabilities`
выводятся из неё, а функции `recommendations::radio::has_track_radio`,
`likes::supports_like_write`, `playlist_edit::supports_append`,
`downloads::providers()` и `music::station` делегируют в матрицу. Часть полей
(`search`, `collections`, `like_read`, `server_history`, `scrobble`) —
декларативные метаданные: они описывают фактическую возможность адаптера, но
не управляют отдельным UI-гейтом. `guest_home` подключён к выбору гостевой
витрины, `recommendations` — к режиму «Для вас», `station` — к станциям.
Точечные перечисления площадок остаются там, где важен не флаг, а конкретный
адаптер: подписи и порядок полок (`ui/home/content/shelf.rs`) и распознавание
персональных миксов (`providers::personal_mix`). Поэтому новая площадка
по-прежнему требует адаптера и этих презентационных правок, а не только строки
матрицы. `SpaceCapabilities` не сохраняется и вычисляется из матрицы и
действующих гейтов сеанса; сохранённые `Capabilities` в `account` описывают
только вход и профиль.

## Capabilities

| Поле | Источник истины | Текущее значение |
| --- | --- | --- |
| `home` | `ProviderCapabilities.home` + `Capabilities.home` сеанса | `true` для всех сессий |
| `track_radio` | `ProviderCapabilities.track_radio` | Spotify, Яндекс Музыка, SoundCloud |
| `like_write` | `ProviderCapabilities.like_write` | все профили, кроме OpenSubsonic |
| `playlist_append` | `ProviderCapabilities.playlist_append` | Spotify, Яндекс Музыка, YouTube Music, Jellyfin |
| `original_download` | `ProviderCapabilities.original_download` | Jellyfin, SoundCloud |
| `profile_selection` | `ProviderCapabilities.profile_selection` + сеанс | YouTube Music |
| `device_code` | `ProviderCapabilities.device_code` + сеанс | Яндекс Музыка, Jellyfin |

Матрица `ProviderCapabilities` также объявляет `search`, `collections`,
`station`, `recommendations`, `like_read`, `server_history`, `scrobble` и
`guest_home`. Из них гейтами сейчас являются `recommendations` (режим «Для
вас»), `station` (станции) и `guest_home` (гостевая витрина). Остальные поля —
декларативные метаданные адаптера; они не скрывают экраны и не заменяют
проверки конкретного действия.

Правила:

- `SpaceSupport::Yes` ставится только при наличии проверяющего гейта в коде.
  Возможность, не подтверждённая кодом, остаётся `Unknown`, а не `Yes`. Гость
  получает `Unknown` для `track_radio`: гостевой главной достаточно
  подтверждённой домашней ленты, отдельного гостевого радио в коде нет.
- `scrobble` объявлен `false` для всех встроенных адаптеров: provider-native
  скробблинга в них нет. Last.fm и ListenBrainz работают отдельно в
  `integrations/scrobble.rs` и `submission.rs` и в эту матрицу не входят.
  `server_history` отмечает чтение серверных полок истории (YouTube Music,
  SoundCloud), а не отдельный маршрут журнала.
- Фактическая доступность уточняется в момент действия: `writable` проверяет
  владельца и права плейлиста, `StreamOffer` — конкретный трек. Эти проверки не
  заменяются флагом пространства.
- Умный плейлист и рекомендации используют свои гейты
  ([рекомендации](recommendations.md), [умные плейлисты](smart-playlists.md)),
  а не `SpaceCapabilities`.
- Серверная история, радио и рекомендации Jellyfin/OpenSubsonic отсутствуют в
  коде и не объявляются возможными. Границы — в
  [матрице провайдеров](musicscope-providers.md).

## Назначения записи

Четыре привязки независимы и не выводятся одна из другой.

| Назначение | Ключ | Где в коде |
| --- | --- | --- |
| Метаданные | `PlaylistKey::{Source, Station}` и `LikeIdentity { provider, profile, id }` | `app2/src/model/playlist.rs`, `app2/src/music/likes.rs` |
| Аудио | `SoundSource`, `SoundStarted`, `CachedAudio.owner` | `app2/src/playback.rs`, `app2/src/storage/sound_cache.rs` |
| Вывод | `PlaybackMode::{Internal, External}`, `PlaybackCapabilities` | `app2/src/playback/capabilities.rs`, `app2/src/playback.rs` |
| Действие | Профиль и текущая привязка подключения в `likes::Destination`; `playlist_edit::writable` | `app2/src/music/likes.rs`, `app2/src/providers/playlist_edit.rs` |

- Метаданные очереди сохраняют исходную запись и профиль. Аудио может прийти из
  другого профиля или из кэша; `ListeningCheckpoint` хранит `account` и
  `metadata_account` раздельно (`app2/src/playback.rs`). Правило — ADR-009.
- Назначение действия всегда конкретно: локальное хранилище либо один профиль
  площадки. `All` и `Provider` не попадают в `Destination` и в `writable`.
- В меню лайка строка показывает площадку и имя профиля, когда оно известно.
  Площадка без поддержки записи не предлагается. Поиск совпадения, проверка и
  отправка используют привязку, с которой меню загрузило назначение; при её
  замене действие не переходит в другой профиль или в Mediadeka. При отправке
  Spotify может продолжить с новой привязкой, полученной через штатное
  обновление своего токена. Фоновая проверка отметки не меняет привязку меню;
  при отказе чтения отметка остаётся неизвестной. Выбор кандидата в меню
  подтверждает конкретную запись.
- Быстрый лайк использует только доступные выбранные назначения. Если ни одного
  не осталось, открывается меню «Куда сохранить лайк»: ни локальная отметка, ни
  обратная связь радио без выбора не меняются. То же правило действует, пока
  настройки читаются или их не удалось прочитать. При первом запуске **успешное**
  чтение хранилища без сохранённого правила возвращает назначение Mediadeka.
  Владелец подтвердил это поведение для TIM-70 13 декабря 2026 года.
  Смена пространства не меняет назначений и не даёт разрешения на запись
  лайка в профиль площадки. Сохранённый выбор пользователя сохраняет приоритет.
- Временный отказ показывается в строке конкретного назначения, не отменяя
  уже успешные записи. «Повторить» отправляет только то же значение отметки
  для той же записи; быстрый лайк при таком отказе открывает меню, не меняя
  остальные назначения. Если намерение уже сохранено, повтор использует его
  поколение: более новое намерение не перезаписывается. После смены
  подключения заново откройте меню и выберите назначение. Долговечное
  фоновое воспроизведение намерений остаётся привязано к профилю по
  [ADR-006](../decisions/ADR-006-pending-like-intent.md).
- «В плейлист» разрешает каталожные варианты записи отдельно от настроек
  лайка. Профиль выбирается до фонового поиска, неоднозначное совпадение не
  становится назначением, а выбранный плейлист хранит нативный ID и точную
  привязку подключения. Строка существующего меню показывает плейлист,
  площадку и имя профиля; её активация подтверждает запись. Перед записью
  адаптер повторно проверяет возможности/право и приложение сверяет привязку
  после разрешения нативных данных. Ошибка остаётся возле выбранной строки.
  Первое добавление и повтор сначала читают состав того же плейлиста: уже
  присутствующая запись не отправляется повторно, неизвестный состав не считается отсутствием. Для
  Spotify учитывается исходный и relinked ID, у Яндекса сравнивается нативный
  ID трека без суффикса альбома. Локальные ручные плейлисты сохраняют свой
  отдельный путь; автоматический fallback в них не применяется.
- Вывод принадлежит плееру, а не пространству: смена пространства не меняет
  устройство, громкость, эквалайзер и режим Soloist/DLNA.

## Ключи хранения

Долговечный ключ пространства — `(provider, profile_id)`. Локальное
пространство кодируется пустой парой `('', '')`, как уже принято в
`listening_history`, `pinned_object` и `collection_listening`.

| Данные | Ключ | Таблица |
| --- | --- | --- |
| Привязка профиля | `(provider, profile_id)` | `account` |
| Активный профиль площадки | `provider` | `account_source` |
| Активное пространство аккаунта | одна строка | `startup` |
| Снимок главной | `(kind, provider, profile_id)` | `home_cache` |
| Журнал прослушивания | `(provider, profile_id)` | `listening_history` |
| Прогресс коллекции | `(kind, provider, profile_id, collection_id)` | `collection_listening` |
| Закреплённые объекты | `(kind, provider, profile_id, object_id)` | `pinned_object` |
| Снимки каталога | `(provider, profile_id, region, slot)` | `music_snapshot` |
| Идентичность каталога | `provider` + `profile_scope` + `identity_scope` | `catalog_binding` |
| Владелец аудиокэша | `(provider, profile_id)` | `sound_cache_origin` |
| Вид медиатеки | `(scope_kind, provider, profile_id, tab)` | `space_view` |
| Последний выбранный источник | одна строка | `space_selection` |
| Последний маршрут | одна строка, без пространства | `workspace_route` |

Правила:

- Фильтры медиатеки (`query`, `sources`, `sort`, `downloaded`, `group`) входят
  в `LibraryLocation` и `PageState` записи истории навигации
  (`app2/src/ui/workspace/routes.rs`). Они восстанавливаются при «Назад/Вперёд»
  в пределах сеанса. Если запись истории уже содержит пользовательский вид, она
  остаётся авторитетной и не заменяется чтением `space_view`.
- Межсеансовый вид хранится в `space_view` по ключу `(scope_kind, provider,
  profile_id, tab)`. Payload — JSON `SpaceView`: `query`, `sort`,
  `downloaded`, `group`. `sources`, позиция прокрутки и очередь в payload не
  входят.
- Позиция прокрутки запоминается в памяти сеанса по `SpaceKey` при уходе из
  пространства и восстанавливается по якорю строки при возврате. Она не пишется
  в SQLite: после перезапуска действуют `space_selection` и `space_view`, а
  список открывается сверху. Счётчики пространства считаются по паре
  `(provider, profile)`, поэтому два профиля одной площадки не показывают общий
  счётчик.
- Все пространства читают одну медиатеку и одну проекцию. `All` объединяет
  строки по подтверждённой идентичности: общий трек двух профилей показывается
  один раз, а профильные площадки Jellyfin/OpenSubsonic не смешиваются.
  Отдельных копий таблиц, индексов или журналов на пространство не создаётся.
- Сводка медиатеки хранит `scope_counts` по `(provider, profile)` и отдельный
  `visible_providers`, который считает площадки, а не профили. Во вкладке это
  подпись «N площадок»; профильная детализация доступна в переключателе.
- Последний выбранный источник хранится отдельно в `space_selection` одной
  строкой по тем же CHECK-правилам, что `space_view`. Выбор сохраняется при
  смене источника и в общем пути сохранения `Route` при закрытии приложения,
  читается при запуске до чтения `space_view` и применяется к первому открытию
  медиатеки. Отключение профиля, на который указывает выбор, сбрасывает его на
  `All` в транзакции отключения. Удаляются сохранённый вид и ожидающие записи
  отключённой пары `(provider, profile_id)`; остальные профили сохраняются.
- Вид сохраняется при уходе с вкладки или маршрута, при смене источника и в
  общем пути сохранения `Route` при закрытии приложения. Запись проходит через
  `LocalChange::SpaceView`. Изменение запроса, сортировки или загрузок без
  ухода со страницы не порождает отдельную запись на каждый символ.
- Асинхронное чтение `space_view` применяется только при совпадении поколения,
  вкладки и ключа пространства; устаревший ответ после новой смены
  отбрасывается. При возврате сначала берётся последнее сохранение для того же
  ключа и вкладки из очереди записи, включая выполняемую запись. Если его нет,
  SQLite читается на фоне: `Pending` в `local_change` имеет приоритет перед
  применённым видом. До ответа и при отсутствии строки действуют значения по
  умолчанию для целевого пространства. Явное открытие локальной группы сразу
  применяет её со значениями по умолчанию для запроса, сортировки и загрузок,
  без восстановления сохранённых фильтров.
- История навигации (`Routes`) не привязана к пространству: смена пространства
  не очищает стек «Назад/Вперёд» и не подменяет записи.
  При подтверждённом отключении профиль убирается из сохранённых видов
  медиатеки в стеке. У затронутых видов сбрасываются фильтры и прокрутка;
  якорь отключённого профиля удаляется отдельно. Маршруты и снимки других
  профилей сохраняются.
- Журнал прослушивания уже привязан к профилю строкой. Фильтр журнала по
  пространству (`All`, `Local` или один профиль) — запрос по существующим
  колонкам `provider` и `profile_id`, а не второй журнал. Смена фильтра
  перезагружает список с нуля и отбрасывает ответы предыдущего фильтра.
  Профиль обозначается как «Площадка · Имя профиля» в видимой подписи и
  доступном имени; ID элемента включает площадку и ID профиля.
- Глобальными остаются настройки, не описывающие контент пространства:
  оформление (`appearance`), язык (`interface_language`), плотность и колонки
  (`track_density`), вид коллекций (`collection_layout`), звук
  (`sound_preferences`), правая панель (`right_panel`), значения лайка по
  умолчанию (`like_destinations`) и «Антислоп». Запрет загрузки звука
  (`sound_download_disabled`) задан по площадке, а не по профилю. Их не нужно
  переводить на ключ пространства без отдельного сценария.
- `LibraryLocation.sources` — список, но текущий выбор источника в интерфейсе
  одиночный (`sources.first()` в
  `app2/src/ui/music/collections/filters.rs`). Несколько `Scope` остаются
  допустимыми для проекции и будущего явного набора.

## Смена пространства

Состояния:

```text
Idle(space) --switch(target)--> Pending(target)   // space остаётся активным
Pending(target) --session ok + binding ok + commit--> Idle(target)
Pending(target) --failure/cancel--> Idle(space) + issue
```

Правила:

1. Новое пространство не устанавливается до успешной смены. При
   `Intent::SwitchAccount` показывается предварительное состояние прежней
   главной, а строка `startup` меняется только внутри финальной транзакции.
   Проверки: `State::home_view`/`set_home_preview` в `app2/src/state.rs`,
   `select_account_binding` и `commit_if_current` в `app2/src/storage.rs`.
2. Смена сначала восстанавливает сессию и проверяет привязку, затем активирует
   профиль. Ошибка, отмена или исчезнувший профиль оставляют прежнее
   пространство и показывают проблему (`switch_issue`).
3. Добавление подключения сохраняет текущий независимый сеанс или активный
   профиль. Вход в конкретное пространство требует явного выбора. Отключение
   активного профиля выбирает первый оставшийся аккаунт или независимый сеанс,
   если подключений больше нет. Выбор сохраняется в транзакции SQLite.
4. Смена пространства не меняет очередь и текущую запись. Очередь
   восстанавливается отдельно (`queue_resume` в
   `app2/src/storage/queue_resume.rs`), а удаление записей профиля выполняется
   только явным отключением (`Store::delete_queue_account`).
5. Смена не добавляет новый источник в фильтры медиатеки и не сбрасывает
   фильтры другого пространства. Фильтры, ссылающиеся на отозванный профиль,
   снимаются по правилам [навигации](../gui/navigation.md).
6. Во время ожидания нельзя писать настройки, кэш и историю от имени целевого
   пространства: у него ещё нет подтверждённой привязки.
7. Смена выбранного источника в медиатеке — локальное изменение вида. Она не
   трогает `startup`, credentials и очередь; перестраивается только проекция.
8. Переключатель пространства доступен в шапке главной, в шапке медиатеки, из
   панели инструментов рабочего пространства (на экранах без встроенного
   переключателя) и по `Ctrl+Shift+S`. Все точки входа открывают один и тот же
   `overlay::Select` текущего экрана; второй overlay не создаётся. На главной
   открывается `home-space-select`, на библиотечных маршрутах —
   `library-source-select`, на остальных экранах действие переходит в медиатеку
   и открывает её переключатель.

## Владение асинхронными задачами

| Поверхность | Владелец | Ключ | Смена пространства | Удаление или отзыв профиля |
| --- | --- | --- | --- | --- |
| Лента главной | `Feeds` | `FeedSource { provider, profile }` | Снимок и задача прежнего активного источника сохраняются; новый активный источник перезагружается | `Feeds::retain` удаляет источник и отменяет его задачу (`Drop for Job`) |
| Страница каталога | `PageQuery` | `Account` + `ObjectRef` + регион | Кэш страницы переиспользуется по ключу | Снимок и привязка профиля инвалидируются |
| Медиатека | `run_job` (`app2/src/ui/music.rs`) | одно задание над всеми аккаунтами и локальными файлами | Не отменяется: это агрегат, а не пространство | Отозванные строки снимаются после нового снимка |
| Поиск | `search_cache` | запрос и поколение | Не зависит от активного пространства | Инвалидация по аккаунту |
| Проигрывание | воркер плеера | очередь и поколение | Не отменяется | Отключение удаляет записи профиля; воспроизведение из отозванного источника завершается ошибкой |

Правила:

- Результат применяется, только если владелец задачи всё ещё актуален:
  совпадают источник, поколение или ключ отмены. Это уже действует для лент,
  страниц и поиска.
- Пакет фоновой проверки подключений привязан к поколению окна на момент
  начала опроса. Начало подключения, отключения или смены аккаунта делает
  предыдущий пакет непригодным для UI, даже если идентификатор профиля
  после переподключения тот же. Результат, полученный в ходе такой смены,
  также не применяется. Обычное обновление страницы не меняет поколение.
  Отзыв подключения очищает вид плейлистов только для всё ещё подключённого
  профиля; проверка и обновление учётных данных не зависят от этого UI-фильтра.
- Для ещё не подтверждённого целевого пространства задача не запускается.
- Отмена и устаревший результат не меняют состояние другого пространства.
- Пределы параллелизма остаются у пулов
  [исполнителей](../runtime/executors.md); пространство не создаёт свой пул.

## Сценарии

| Сценарий | Ожидаемое поведение | Основание в коде |
| --- | --- | --- |
| Переключение Spotify A → Яндекс Музыка | Показывается превью прежней главной; после восстановления и проверки привязки активируется Яндекс; до коммита `startup` не меняется | `State::begin_account`, `select_account_binding`, `select_existing_account` |
| Переключение на отсутствующий профиль | Прежняя главная остаётся, выставляется `switch_issue`; активное пространство не меняется | `app2/src/state/tests.rs` (сценарий отказа переключения) |
| Повторный вход в тот же профиль | Ротация гранта и повторная сверка привязки; смена пространства не нужна | [Авторизация](../integrations/authentication.md) |
| Независимый сеанс → аккаунт YouTube Music | Явный выбор сохраняет профиль, гостевой снимок витрины хранится отдельно | `CacheScope` в `app2/src/storage/home_cache.rs` |
| Аккаунт → гость | Активный профиль снимается в транзакции; очередь не очищается | `use_guest`, `home_after_account_change` |
| Отключение активного профиля | В той же транзакции выбирается первый оставшийся аккаунт или гость; записи очереди этого профиля удаляются | `disconnect_account`, `delete_queue_account` |
| Отзыв профиля во время работы | Строки, счётчики и ожидающие чтения прежнего снимка снимаются; профиль исключается из выбранных источников; позиция ждёт безопасной замены | [Навигация](../gui/navigation.md), `replace_connection_feed` |
| Переключение на `Local` в медиатеке | Сеть не вызывается; локальные строки доступны сразу; при выборе не-`Local` группировка сбрасывается | `app2/src/music/library/index.rs`, `filters.rs` |
| Изменение фильтра источника | Перестраивается локальная проекция без сетевой задачи; старые окна отбрасываются | `change_library_filters`, `LibraryGeneration` |

Восстановление:

| Ситуация | Поведение |
| --- | --- |
| Запуск приложения | `startup` задаёт пространство аккаунта, `workspace_route` — маршрут; очередь восстанавливается отдельно |
| Активный профиль отсутствует или отозван | `prepare_route` и `home_after_account_change` переводят на оставшийся аккаунт, гостя или приветствие |
| Фильтры после перезапуска | `Route` и `space_selection` восстанавливаются, затем `space_view` читается по ключу последнего источника и текущей вкладке; при отсутствии строки остаются значения по умолчанию. Источник, отключённый до запуска, даёт `All` |
| Смена пространства при играющем треке | Трек и очередь не меняются; новый источник влияет только на последующие запуски |

## Migration plan

Переиспользуется без изменения схемы:

- `account`, `account_source`, `startup` — идентичность и активное пространство.
- `home_cache`, `listening_history`, `collection_listening`, `pinned_object`,
  `music_snapshot`, `catalog_binding`, `sound_cache_origin` — уже содержат
  `provider` и `profile_id` в нужной форме.
- `workspace_route` остаётся маршрутом без фильтров.
- Глобальные таблицы настроек не переводятся на ключ пространства.

Добавляется:

`space_view` добавлена следующей записью реестра
[миграций](../persistence/database.md#резервирование-миграций): при 62
действующих миграциях это версия 63. `space_selection` и индекс журнала
добавлены следующими записями — версии 64 и 65. Версия миграции — это позиция
в append-only реестре `MIGRATIONS`, а не отдельный счётчик. Ранее
зарезервированные номера сдвигаются: 68–70 — canonical identity, 71 —
personalization, 72 — madok-wave, 66 — search, 67 — video. Миграции аддитивные,
backfill не нужен; откат — удалить новые таблицу и индекс и вернуть
`PRAGMA user_version` на 63.

```sql
CREATE TABLE space_view (
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('all', 'local', 'profile')),
    provider TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    tab TEXT NOT NULL CHECK (tab IN ('tracks', 'albums', 'artists', 'playlists')),
    payload TEXT NOT NULL,
    CHECK ((scope_kind IN ('all', 'local') AND provider = '' AND profile_id = '') OR
           (scope_kind = 'profile' AND provider <> '' AND profile_id <> '')),
    PRIMARY KEY (scope_kind, provider, profile_id, tab)
) STRICT;

CREATE TABLE space_selection (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    scope_kind TEXT NOT NULL CHECK (scope_kind IN ('all', 'local', 'profile')),
    provider TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    CHECK ((scope_kind IN ('all', 'local') AND provider = '' AND profile_id = '') OR
           (scope_kind = 'profile' AND provider <> '' AND profile_id <> ''))
) STRICT;

CREATE INDEX listening_history_space
    ON listening_history (provider, profile_id, started DESC);
```

- Ключ строки — текущий выбор источника медиатеки: `All` (`scope_kind = 'all'`),
  `Local` (`'local'`) или один профиль (`'profile'`). `All` и `Local` различаются
  `scope_kind`, а не пустой парой. В UI выбор уже выражается `Option<Scope>`:
  `None` — `All`, `Some(Local)`, `Some(Provider)`.
- `payload` — JSON `SpaceView`: `query`, `sort`, `downloaded`, `group`.
  `sources` не входит в payload: выбранный источник сам является ключом.
  Позиция строки (`LibraryScroll.row`) остаётся в памяти истории навигации.
- `SpaceView` объявляется рядом с `LibraryLocation` в
  `app2/src/ui/workspace/routes.rs`; `LibrarySort` и `LibraryGroup` получают
  стабильные serde-имена. `Scope` в payload не входит, поэтому serde для него не
  обязателен.
- Запись идёт через единый журнал
  `app2/src/storage/local_changes.rs::LocalChange`, чтобы закрытие приложения
  дожидалось пользовательской записи; одноимённый тип
  `app2/src/playlist/library.rs` к пространству не относится. Добавляется
  вариант
  `LocalChange::SpaceView { kind: SpaceKind, provider, profile_id, tab, payload }`;
  чтение — через
  `Store::space_view(kind, provider, profile_id, tab) -> Option<String>`
  без UI-типов в `storage`.
- Запись выполняется при уходе со страницы, смене источника, смене вкладки и
  при завершении; отдельной задержки после изменения фильтра нет. Запрос,
  сортировка и фильтр загрузок сохраняются на этих границах, а не на каждый
  символ поиска.
- `space_selection` пишется тем же обработчиком завершения и сохранения
  маршрута, что `space_view`, но остаётся одной строкой `id = 1`. Чтение
  выполняется в startup-задаче до `space_view`; строки нет — источник не
  восстанавливается, действует `All`.
- Индекс `listening_history(provider, profile_id, started DESC)` добавлен вместе
  с фильтром журнала по пространству.

Порядок без big-bang:

1. Контракт и ADR (этот документ). Выполнено.
2. Читающие помощники: `ActiveSession::scope` и `SpaceCapabilities`; гейт
   главной использует `space_capabilities().home`. Выполнено.
3. Явные ключи владельцев задач: лента — `FeedSource`, страница — `Account` и
   объект, агрегат — `All`; проверки устаревшего результата. Владельцы уже
   существуют, отдельные поколения на уровне пространства не добавлялись.
4. Таблица `space_view`, `LocalChange::SpaceView`, ключ по выбранному
   источнику и вкладке, сохранение и восстановление вида, отбрасывание
   устаревшего ответа. Выполнено. Последний выбранный источник хранится в
   `space_selection` и восстанавливается при запуске. Выполнено.
   Переключатель пространства в шапке медиатеки использует этот же ключ через
   `change_library_filters`; профили одной площадки различаются `profile_id`,
   а `Provider` остаётся видом и не получает собственного ключа. Пространство
   главной — сеансовое `HomeSpace` в `HomeUi`: оно фильтрует видимые ленты и не
   пишет `space_selection`, `startup` или очередь. Позиция прокрутки
   запоминается в памяти по `SpaceKey` и восстанавливается при возврате;
   счётчики строятся по паре `(provider, profile)`. Выполнено.
5. Очистка `space_view` и связанных строк при явном отключении профиля; при
   отзыве строки сохраняются для повторного входа того же профиля. Выполнено
   для явного отключения. Выбор источника, указывающий на отключённый профиль,
   сбрасывается на `All`.
6. Фильтр журнала по пространству поверх существующих колонок с индексом
   `(provider, profile_id, started DESC)`. Выполнено.
7. `Provider`-агрегат медиатеки и `Custom` не входят в эту миграцию. Not
   implemented.

Обратная совместимость:

- Миграции только добавляют таблицу `space_selection` и индекс журнала, а также
  вариант `LocalChange`; существующие колонки и ключи не меняются.
- `Scope` не входит в `SpaceView` и не сериализуется: ключ уже хранится парой
  `provider` и `profile_id`.
- Старые снимки, история и кэш читаются по прежним правилам.
- Откат ограничен удалением новых строк и таблицы; данные аккаунтов не
  затрагиваются.

## Invariants

- Активное пространство аккаунта — ровно один `ActiveSession`; активное
  пространство контента — `Local` или один `Scope::Provider`.
- `All`, `Provider` и `Custom` не являются целью записи, аудио, лайка или
  плейлиста.
- Смена пространства не меняет играющий трек и очередь. Очередь меняют только
  действия пользователя и явное отключение профиля.
- Новое пространство не устанавливается до успешного восстановления и коммита;
  при ошибке остаётся прежнее.
- Контентные кэши, снимки каталога, история и проекции принадлежат ключу
  `(provider, profile_id)`; локальные — пустой паре. Снимок главной использует
  `CacheScope` и для гостя хранит `kind = 'guest'`.
- Метаданные, аудио, вывод и действие имеют независимые привязки.
- `SpaceSupport::Yes` не обещает возможность без гейта в коде; `Unknown` не
  показывается как доступное.
- Задача применяет результат только к своему владельцу и поколению.
- `Provider`-вид не объединяет профильные идентичности Jellyfin и OpenSubsonic.

## Data Flow

```mermaid
flowchart LR
    Startup[startup] --> Active[ActiveSession]
    Account[account / account_source] --> Active
    Active --> Home[Главная]
    Accounts[accounts] --> FeedJob[Feeds по FeedSource]
    Filters[LibraryLocation · Vec Scope] --> Projection[SQL-проекция]
    Accounts[accounts] --> Projection
    Local[(Локальные файлы)] --> Projection
    Queue[Очередь] --> Resolve[Выбор аудио]
    Resolve --> Output[Вывод]
    Projection --> Queue
    History[(listening_history)] --> HistoryView[Журнал]
```

## Dependencies

- Провайдеры и профили — [контракт провайдеров](../integrations/provider-contract.md)
- Матрица источников — [провайдеры MusicScope](musicscope-providers.md)
- Маршруты и история — [навигация](../gui/navigation.md)
- Идентификаторы и `ObjectRef` — [доменная модель](../architecture/model.md)
- Хранение — [база данных](../persistence/database.md)
- Рекомендации — [рекомендации](recommendations.md)

## Consumers

Потребители контракта появятся при реализации шагов миграции: главная,
медиатека, поиск, настройки источников, журнал и задачи. Сейчас `used_by`
пуст, спецификация не подключена к графу как зависимость.

## Implementation

- `app2/src/music/library/index.rs` — `Scope`, проекция и `EntryKey`.
- `app2/src/state.rs` — `ActiveSession`, `HomeView`, `CacheScope`.
- `app2/src/storage.rs` — `startup`, `account_source`, транзакции смены.
- `app2/src/ui/workspace/routes.rs` — `Route`, `LibraryLocation`, `PageState`.
- `app2/src/ui/home/feeds.rs` — владение лентами и отмена.
- `app2/src/music/likes.rs`, `app2/src/providers/playlist_edit.rs` — назначения.
- `app2/src/playback.rs` — очередь и независимые привязки.

## Constraints

- Пространство не вводит отдельный экран или отдельный пул.
- Ключ пространства не включает пользовательское имя профиля: только
  `provider` и `profile_id`.
- `Provider`-вид не используется для записи, идентичности и аудио.
- Глобальные настройки не переименовываются в пространственные без сценария.
- `space_view` не хранит позицию прокрутки и содержимое очереди.

## Open Questions / Not verified

- Переключение на второй профиль той же площадки, отсутствующий в
  `account_source`, по коду завершается отказом `select_account_binding`;
  доступность такого выбора в интерфейсе — NOT VERIFIED.
- Метки источников медиатеки в списке показывают только название площадки
  (`scope_label`), поэтому два профиля Jellyfin неразличимы в строке трека;
  переключатель пространства различает их по имени профиля. Необходимость
  подписи профиля в каждой строке — NOT VERIFIED.
- Чтение каталога и плейлистов гостевым YouTube Music без аккаунта —
  NOT VERIFIED; подтверждена только гостевая главная.
- Восстановление позиции строки после перезапуска не реализовано; последний
  выбранный источник восстанавливается из `space_selection`, а позиция строки
  запоминается только в пределах сеанса.
- Серверная история и серверные рекомендации у Jellyfin, OpenSubsonic и
  Яндекс Музыки — NOT VERIFIED; в коде вызовов нет.

## Verification boundary

Типы, ключи, таблицы и журнал проверены модульными тестами:
`storage::space_view::tests` (включая `space_selection` и откат при отключении),
`storage::history::tests` (фильтр журнала), `state::tests`,
`ui::workspace::routes::tests`,
`ui::music::collections::views::tests::switching_library_space_keeps_current_track_and_queue`,
`ui::music::collections::views::tests::switching_space_restores_the_previous_scroll_position`,
`ui::music::collections::views::tests::the_global_space_action_opens_the_library_switcher`,
`ui::music::collections::views::tests::the_space_action_does_not_navigate_while_disconnecting`,
`ui::music::collections::views::tests::the_toolbar_space_button_focuses_the_history_filter`,
`ui::music::collections::views::tests::the_space_menu_handles_home_end_and_down_keys`,
`ui::music::collections::views::tests::a_restored_space_selection_opens_the_last_library_source_once`,
`ui::music::collections::views::tests::library_updates_from_an_unknown_profile_are_ignored`,
`ui::music::collections::filters::tests::the_all_space_uses_the_total_not_the_local_count`,
`music::library::tests::all_space_keeps_two_profiles_of_one_provider_apart`,
`music::library::tests::all_space_shows_a_shared_track_once_with_both_profiles`,
`model::provider::tests::declared_capabilities_match_the_gated_matrix`,
`providers::downloads::tests::download_providers_keep_the_product_order`,
`ui::components::overlay::tests::menu_typeahead_matches_a_profile_segment` и
`ui::components::overlay::tests::menu_typeahead_skips_disabled_rows_and_wraps`.
`ui::history::space_filter_tests` проверяет журнал по пространству. Очистка
`space_view` при отключении профиля покрыта
`disconnecting_a_profile_removes_only_its_space_views`. Нативное переключение
пространства и восстановление источника проверяются на Windows стендом
`capture-window --profile-resilience <каталог>` в окне 800 × 400 DIP и
`capture-window --profile-resilience-desktop <каталог>` в окне
1920 × 1080 DIP при 96 DPI. Временный профиль использует два последовательных аккаунта Jellyfin
и отдельный OpenSubsonic в loopback. Удержанный запрос A освобождается после
отключения A и входа B. Отчёт и A11y фиксируют маркеры только B в строках
коллекции. Отдельный процесс после `WM_CLOSE` сверяет с SQLite профильное
пространство, текущий индекс, состав очереди и сохранённую позицию.
Вывод libmpv направлен в `null`, тестовые ссылки на учётные данные удаляются.

На чистом `119bbc70` базовый стенд завершился с кодом 0. В
`before-close.json` указан профиль B, очередь с текущим индексом 1 и позиция
1,675976 с. В `sqlite-after-close.json` сохранено 1676 мс, а
`reopened.json` до действий в открытом окне фиксирует профиль B и 1,676 с.
`account-switched.json` сохраняет результат доставки удержанного ответа.
Доказательства и хеши находятся в локальном
`D:/md-1213/sol116/acceptance/tim67-baseline`. В изменённом стенде на
чистом `d760e7b3` при тех же 800 × 400 DIP проверены явный выбор A,
откат к All при отключении, отбрасывание его запоздавшего ответа,
выбор B и восстановление B при перезапуске до любого ручного выбора.
Позиция до закрытия — 1,235497 с, сохранено и восстановлено 1235 мс.
Парные кадры, результаты и provenance находятся в
`D:/md-1213/sol116/acceptance/d760e7b3`. На чистом `928c815c` тот же
сценарий при 1920 × 1080 подтверждает маркеры только B, неизменную
при переключении очередь и позицию, сохранение и восстановление 2110 мс.
Парные кадры, A11y и отчёты находятся в
`D:/md-1213/sol116/acceptance/928c815c/tim67-desktop`. Профильный сценарий при 150%,
компактный фильтр журнала и выбор одновременно подключённых профилей одной
площадки остаются открытыми. Provider является представлением для чтения.
Перезапуск сохраняет выбор и параметры вида, позиция прокрутки живёт в сеансе.
