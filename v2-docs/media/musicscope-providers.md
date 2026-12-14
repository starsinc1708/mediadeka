---
id: media.musicscope-providers
status: proposed
type: architecture
sources:
  - app2/src/model/provider.rs
  - app2/src/providers.rs
  - app2/src/providers/catalog.rs
  - app2/src/providers/collections.rs
  - app2/src/providers/likes.rs
  - app2/src/providers/playlists.rs
  - app2/src/providers/playlist_edit.rs
  - app2/src/providers/spotify.rs
  - app2/src/providers/spotify/catalog.rs
  - app2/src/providers/spotify/catalog_session.rs
  - app2/src/providers/spotify/catalog_session/flight.rs
  - app2/src/storage.rs
  - app2/src/storage/music.rs
  - app2/src/providers/spotify/librespot.rs
  - app2/src/telemetry/diagnostics/spotify.rs
  - app2/src/providers/spotify/collection.rs
  - app2/src/providers/spotify/playlist.rs
  - app2/src/providers/spotify/likes.rs
  - app2/src/providers/spotify/radio.rs
  - app2/src/providers/spotify/pathfinder.rs
  - app2/src/providers/spotify/pathfinder/feed.rs
  - app2/src/providers/yandex.rs
  - app2/src/providers/yandex/catalog.rs
  - app2/src/providers/yandex/collection.rs
  - app2/src/providers/yandex/playlists.rs
  - app2/src/providers/yandex/transfer.rs
  - app2/src/providers/yandex/likes.rs
  - app2/src/providers/live_tests/collections.rs
  - app2/src/providers/yandex/station.rs
  - app2/src/providers/yandex/landing.rs
  - app2/src/providers/youtube.rs
  - app2/src/providers/youtube/catalog.rs
  - app2/src/providers/youtube/collection.rs
  - app2/src/providers/youtube/feed.rs
  - app2/src/providers/youtube/likes.rs
  - app2/src/providers/soundcloud.rs
  - app2/src/providers/soundcloud/catalog.rs
  - app2/src/providers/soundcloud/collection.rs
  - app2/src/providers/soundcloud/home.rs
  - app2/src/providers/soundcloud/likes.rs
  - app2/src/providers/jellyfin.rs
  - app2/src/providers/jellyfin/catalog.rs
  - app2/src/providers/jellyfin/collection.rs
  - app2/src/providers/jellyfin/likes.rs
  - app2/src/providers/opensubsonic.rs
  - app2/src/providers/opensubsonic/catalog.rs
  - app2/src/music/library.rs
  - app2/src/music/library/local.rs
  - app2/src/music/library/index.rs
  - app2/src/music/search_cache.rs
  - app2/src/music/station.rs
  - app2/src/music/station/recommendations.rs
  - app2/src/music/recommendations.rs
  - app2/src/music/recommendations/radio.rs
  - app2/src/ui/home.rs
  - app2/src/ui/home/feeds.rs
  - app2/src/ui/home/for_you.rs
  - app2/src/ui/autoplay.rs
  - app2/src/ui/music/search.rs
  - app2/src/ui/music/collections.rs
  - app2/src/ui/music/collections/filters.rs
  - app2/src/ui/workspace/routes.rs
  - app2/src/ui/workspace/navigation/layout.rs
  - app2/src/ui/workspace/navigation/space_switcher.rs
  - app2/src/ui/workspace/search.rs
  - app2/src/ui/history.rs
  - app2/src/ui/likes.rs
  - app2/src/storage/history.rs
depends_on:
  - architecture.model
  - integrations.provider-contract
  - gui.navigation
  - media.local-library
  - media.recommendations
  - media.listening-history
  - gui.interaction
  - persistence.database
used_by: []
---

# MusicScope: провайдеры и пространства

## Responsibility

Инвентаризация фактических возможностей навигации, медиатеки, радио,
рекомендаций, лайков и истории по подключённым источникам. Документ фиксирует,
что MusicScope может переиспользовать без новых экранов, где текущий адаптер
даёт только чтение, а где функции нет. Он не проектирует новые API и не
обещает функции, которых нет в коде.

Границы: настольный клиент Windows, снимок `origin/main` `1276123f`. Живые
запросы к площадкам не выполнялись; проверены код, существующие спецификации
и официальная документация API.

## Пространства и статусы

- **Главная** — `Page::Home`: полки площадок, «Продолжить», «Для вас», волна.
- **Поиск** — `Page::Search { kind, query }`: глобальный поиск и разбор ссылок.
- **Медиатека** — `Page::Tracks | Albums | Artists | Playlists` с маршрутными фильтрами.
- **Радио** — `Page::Station`, радиокоманда трека/исполнителя и автопродолжение.
- **Рекомендации** — «Для вас», общая волна, персональный микс.
- **Лайки** — `LikeIdentity`, локальная отметка и площадочные назначения.
- **История площадки** — чтение серверной истории. Локальный журнал
  прослушивания общий для всех источников и описан отдельно в
  [истории](../media/listening-history.md).

Статусы: **Реализовано** — рабочий путь в коде; **Частично** — только часть
сценария или только полка; **Только чтение** — чтение без записи; **Нет** —
адаптера или вызова нет.

## Сводная матрица

| Источник | Главная | Поиск | Медиатека | Радио | Рекомендации | Лайки | История площадки |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Spotify | Реализовано | Реализовано | Реализовано | Реализовано | Реализовано | Реализовано | Нет |
| Яндекс Музыка | Реализовано | Реализовано | Реализовано | Реализовано | Реализовано | Реализовано | Нет |
| YouTube Music | Реализовано | Реализовано | Реализовано | Нет | Реализовано | Реализовано | Частично |
| SoundCloud | Реализовано | Реализовано | Реализовано | Реализовано | Реализовано | Реализовано | Частично |
| Jellyfin | Реализовано | Реализовано | Реализовано | Нет | Нет | Реализовано | Нет |
| OpenSubsonic | Реализовано | Реализовано | Реализовано | Нет | Нет | Только чтение | Нет |
| Локальные файлы | Общий локальный «Обзор» | Реализовано | Реализовано | Локальная Wave | Локальные миксы | Реализовано | Нет; общий локальный журнал |

Локальные файлы не являются `ProviderId`: они представлены `Scope::Local` в
`app2/src/music/library/index.rs`. Поэтому они участвуют в медиатеке и поиске,
но не в списке площадок главной и не в площадочных назначениях лайка.

### Контрольная матрица общих пространств (TIM-136)

База `4572259badbd11bc3945337d2b38c644f87f6fe0`, интеграционная ветка.
Ниже проверены офлайн границы ключей, поискового фильтра и доступных
действий. «Доступно» означает существующий маршрут и его гейт, а не
подтверждение прав, качества аудио или живого ответа.

| Пространство | Главная и поиск | Действия в своей области | Принятый срез |
| --- | --- | --- | --- |
| YouTube Music: гость / подключённый профиль | Единственная гостевая витрина площадки, без персональной медиатеки; подключённая версия использует точный ID канала | Запись лайка и добавление в проверенный плейлист с аккаунтом; нет нативного track radio и разрешённого оригинала | [TIM-166 / `496a5ccb`](https://github.com/starsinc1708/mediadeka/commit/496a5ccb9516d6e6a36d4cbf9343fefe5d334df1): подтверждение канала перед авторизованным поиском |
| SoundCloud: подключённый профиль | Только свой снимок; без подключения отдельной гостевой витрины нет. Авторизованные библиотека и поиск не делают отрывок полным потоком | Лайк, трек-радио, оригинал при подтверждении разрешения конкретного трека; нет добавления в площадочные плейлисты | [TIM-167 / `b65e88b5`](https://github.com/starsinc1708/mediadeka/commit/b65e88b5e7ad7af383344e041541f73ab96b24e7): частичный ответ не подмешивает устаревшие личные полки при потере входа |
| Local | Только локальные коллекции, поиск и журнал; нет внешней выборки и режима «Главная площадки» | Локальные лайки, ручные плейлисты, воспроизведение существующих файлов, локальные миксы и Wave | [TIM-168 / `6688ceaa`](https://github.com/starsinc1708/mediadeka/commit/6688ceaa186cee72f8d079ae266d0c250b68899d): неполный обход папки не удаляет старый индекс |
| Jellyfin | Главная, поиск и коллекции выбранного сервера; одинаковый ID на другом сервере не даёт доступ к его строкам | Лайк, writable-плейлист, оригинал по правам; нет серверной полки истории, нативного радио и рекомендаций | [TIM-169 / `c67c69a1`](https://github.com/starsinc1708/mediadeka/commit/c67c69a1bb6ce21968ff9f33168644a4dd2ce2e8): общий серверный scope и ограничение аудиообъектов OpenSubsonic |
| OpenSubsonic | Главная, поиск и коллекции выбранного сервера; тот же ключ `(provider, profile_id)` | Избранное и плейлисты только на чтение; авторизованный поток не является функцией скачивания оригинала. Нет серверной полки истории, нативного радио и рекомендаций | TIM-169, тот же срез |

Для повтора локальный
`cargo test --locked --lib history_sidebar_hands_off_its_own_scope_instead_of_home_scope`
содержит шесть случаев: четыре подключённых пространства, Local и All.
Независимый Rust-стенд на этой ревизии запустил тела
`sidebar_choice` / `sidebar_navigation_source`, `SearchSources`,
`FeedSource::available`, `ActiveSession::space_capabilities` и гейты
провайдеров на синтетических профилях. При Home=Jellyfin A и
History=YouTube Music базовый переход отдавал A; теперь выбирается
фактическая область истории. Проверены совпадающие ID разных площадок,
два ID одного сервера по отдельности, отсутствие профильной главной
без подключения и недоступные действия из таблицы.

Это проверка логики без запуска GPUI: тест полного приложения выше,
скриншоты, клавиатура и Back/Forward на Windows, реальный signed-out/cached
с серверным API и сквозной прогон двух установленных серверов остаются
за [TIM-112](https://linear.app/timofey-argus/issue/TIM-112) и дочерней
приёмкой. Документ не переводит дочерние задачи или TIM-136 в Done.

## Аккаунты, профили и маршрутные фильтры

- `Credentials` в `app2/src/providers.rs` содержит шесть вариантов: Spotify,
  YouTube Music, Яндекс Музыка, SoundCloud, Jellyfin, OpenSubsonic. Вход
  возвращает `Session` с `Profile`, `Capabilities` и credentials.
- Профили Jellyfin и OpenSubsonic ограничены сервером: ID включает адрес
  сервера и пользователя. Это же правило действует для доменных ссылок.
- Аккаунтов может быть несколько. Главная строит источники как все аккаунты
  плюс гостевую витрину площадки с `guest_home` (сейчас YouTube Music,
  `app2/src/ui/home/feeds.rs`). Чип площадки фильтрует полки, а не переключает
  оболочку.
- `Capabilities { home, profile_selection, device_code }` в
  `app2/src/providers.rs` описывает только вход и профиль. Статические
  возможности адаптера объявлены декларативно в
  `ProviderId::capabilities()` (`app2/src/model/provider.rs`): `home`, `search`,
  `collections`, `track_radio`, `station`, `recommendations`, `like_read`,
  `like_write`, `playlist_append`, `original_download`, `server_history`,
  `scrobble`, `guest_home`, `profile_selection`, `device_code`. Гейты
  `playlist_edit::supports_append`, `recommendations::radio::has_track_radio`,
  `likes::supports_like_write`, `downloads::providers()`, `music::station` и
  режим «Для вас» читают матрицу. `search`, `collections`, `like_read`,
  `server_history` и `scrobble` остаются декларативными метаданными, а не
  отдельными гейтами UI.
- Точечные перечисления площадок сохраняются в презентационных местах:
  подписи и порядок полок (`ui/home/content/shelf.rs`), распознавание
  персональных миксов (`providers::personal_mix`) и продуктовый порядок
  загрузок (`downloads::DOWNLOAD_ORDER`). Поэтому новая площадка требует
  адаптера и этих правок, а не только новой строки матрицы.
- Матрица не заменяет проверку действия: `writable`, `StreamOffer` и права
  конкретного плейлиста проверяются отдельно. `scrobble = false` для всех
  встроенных адаптеров: provider-native скробблинга нет; Last.fm и
  ListenBrainz работают отдельно в `integrations/scrobble.rs` и
  `submission.rs` и в матрицу не входят. `server_history` отмечает серверные
  полки истории, а не отдельный маршрут.
- Маршрутные фильтры хранятся в `LibraryLocation` (`app2/src/ui/workspace/routes.rs`):
  `query`, `sources: Vec<Scope>`, `sort`, `downloaded`, `group`. `Scope` — это
  `Local` либо `Provider { provider, profile }`. Состояние входит в `PageState`
  записи истории, поэтому «Назад/Вперёд» восстанавливают фильтры и прокрутку.
- `PlaylistLocation` хранит запрос, сортировку, позицию и выбранную строку.
  `Route::Search` хранит тип и запрос. Фильтры локальны для маршрута и не
  запускают каталог заново (`app2/src/ui/music/collections/filters.rs`).
- UI-фильтр медиатеки: независимые значки площадок, «Только скачанные»,
  сортировка, группировка. Пустой выбор площадок означает все источники.
  Общий трек показывается один раз; вкладка «Треки» объединяет подтверждённые
  соответствия.

## Фактическая матрица по провайдерам

### Spotify

| Пространство | Статус | Источник | Ограничение |
| --- | --- | --- | --- |
| Главная | Реализовано | `providers/spotify.rs::home`, `providers/spotify/pathfinder.rs` | Нужен librespot-сеанс в `Credentials::Spotify.librespot`; иначе `Expired`. Главная идёт через Pathfinder, не через публичный Web API. |
| Поиск | Реализовано | `providers/spotify/catalog.rs::search` | Pathfinder `searchDesktop`; обязателен librespot. Типы: трек, альбом, исполнитель, плейлист. |
| Медиатека | Реализовано | `providers/spotify/collection.rs::read_collection` | spclient `/collection/v2/paging`; избранное, альбомы, исполнители, плейлисты. Нужен librespot. |
| Радио | Реализовано | `providers/spotify/radio.rs`, `music/recommendations/radio.rs` | spclient `get_radio_for_track` для трека и исполнителя; подключение проверяется через `has_track_radio`. |
| Рекомендации | Реализовано | `providers/spotify/pathfinder/feed.rs`, `providers.rs::personal_mix` | Только персональные полки главной и «Made for you»; без librespot рекомендации недоступны. |
| Лайки | Реализовано | `providers/spotify/likes.rs` | Collection v2 через Soloist, Web API для сеанса без сохранённой привязки; намерение лайка переживает сбой сети. |
| История площадки | Нет | — | Официальный [Get Recently Played Tracks](https://developer.spotify.com/documentation/web-api/reference/get-recently-played) существует, но не вызывается. Воспроизведение попадает только в локальный журнал. |

Spotify — полноценный основной сервис, а не экспериментальная интеграция.
OAuth PKCE использует Client ID приложения Mediadeka
`65b708073fc0480ea92a077233ca87bd`; `MEDIADEKA_SPOTIFY_CLIENT_ID` и
`MEDIADEKA_SPOTIFY_REDIRECT_URI` остаются необязательными override. Пользователь
авторизует собственный аккаунт и не создаёт собственное приложение. Режим квоты
Client ID проверяется отдельно и не применяется автоматически; ограничения API
не понижают статус сервиса.

Переиспользуемый сеанс каталога получает каталог профиля, ID аккаунта,
непрозрачный отпечаток версии привязки и функцию проверки актуальности.
Ссылка на запись хранилища секретов остаётся в модуле хранения. Слоты
разделены по каталогу, профилю, версии и Client ID. Проверки перед
использованием, после подключения AP и перед выдачей ответа выполняются
в блокирующем пуле с общим лимитом в четыре проверки на движок каталога.
Отмена запроса прекращает ожидание, а место в лимите освобождается только
после завершения чтения SQLite. После смены привязки, отзыва или
отключения неактуальные слоты закрываются и будят ожидающие обращения.
Проверка читает состояние хранилища и обнаруживает смену привязки из
другого процесса.

При чтении состава плейлиста и любимых треков Spotify сохраняются позиции
удалённых записей. Временная ошибка строки в пакетном ответе метаданных
прерывает обновление. Уже подтверждённый снимок остаётся доступен, пока
повторное чтение не завершится успешно.

#### Граница полок Spotify Made for You (TIM-134)

При объединении нативной главной и Made for You совпадение заголовка
само по себе не делает обычную полку персональной. Существующая обычная
полка получает признак персональной только при том же заголовке и полном
совпадении набора ID карточек независимо от порядка. Иначе сохраняются
исходные роли полок, а новые карточки Made for You добавляются отдельной
персональной полкой без повторов карточек обычных полок. «Быстрый выбор»
никогда не переклассифицируется, даже при совпадении заголовков.

Синтетический JSON-тест `made_for_you_preserves_native_shelves_when_titles_collide`
проверяет коллизию с обычной полкой (частичное совпадение ID), коллизию
с «Быстрым выбором» и точный дубликат обычной полки в обратном порядке.
Живой Spotify-профиль, воспроизведение, сетевые/дисковые снимки,
нативная отрисовка и независимое ревью этим тестом не подтверждаются.

### Яндекс Музыка

| Пространство | Статус | Источник | Ограничение |
| --- | --- | --- | --- |
| Главная | Реализовано | `providers/yandex.rs::home`, `providers/yandex/landing.rs`, `providers/yandex/editorial.rs` | OAuth-токен; плейлисты пользователя, `/wheel/new`, редакционные полки. |
| Поиск | Реализовано | `providers/yandex/catalog.rs::search` | Неофициальный `api.music.yandex.net`; типы: трек, альбом, исполнитель, плейлист. |
| Медиатека | Реализовано | `providers/yandex/collection.rs::read_collection` | Избранное, альбомы, исполнители, плейлисты. |
| Радио | Реализовано | `providers/yandex/station.rs`, `music/station.rs` | «Моя волна», настроенческие станции, партии ротора и обратная связь. |
| Рекомендации | Реализовано | `providers.rs::personal_mix`, `providers/yandex/ai_credits.rs` | «Плейлист дня», «Дежавю», «Премьера», «Тайник»; «Антислоп» работает только по подтверждённой отметке ИИ. |
| Лайки | Реализовано | `providers/yandex/likes.rs` | Треки и исполнители; отдельные списки скрытий. |
| История площадки | Нет | — | Серверная история не читается; журнал локальный. |

Открытие и чтение состава для переноса используют один обход страниц плейлиста
Яндекс Музыки. При наличии счётчика сверяются количество позиций и границы
страниц. Счётчики принимаются в виде целых чисел и строк из цифр.
Повреждённые или противоречивые счётчики прерывают обновление до публикации
полного снимка. Для обхода нескольких страниц требуется одна ревизия.
Повторы и недоступные позиции сохраняются в исходном порядке. Экран может показать
полученный префикс до завершения, а полный снимок обновляется после успешного
обхода. Ошибка следующей страницы сохраняет показанные строки или ранее
загруженный полный снимок.

При повторе после ошибки сохраняется уже показанный префикс. Экран
добавляет непосредственно следующую страницу к этому префиксу, когда
площадка подтвердила ту же ревизию и тот же общий размер. После смены
ревизии или при отсутствии ревизии обновление заменяет префикс при
получении полного снимка.

Сохранённый чужой плейлист открывается по паре из владельца и номера
плейлиста либо по UUID, который вернула площадка. Подстановка текущего
владельца допустима для списка собственных плейлистов. Одинаковые названия
и номера у разных владельцев сохраняют отдельные карточки.

#### Граница нативных миксов (TIM-135)

Плейлист Яндекс Музыки попадает в нативные миксы, только если его ID
проходит существующий разбор `model::playlist_id` и название совпадает с
одним из четырёх известных названий. Это эвристика для корректных
плейлистов, а не доказательство назначения плейлиста. Одноимённые альбомы,
артисты и станции не становятся плейлистами. При отключении персонализации
фильтр главной больше не скрывает их на основании названия микса; для
«Моей волны» сохраняется отдельное правило. Нативная «Моя волна» и
«Волна Mediadeka» не подменяют друг друга.

На синтетических карточках тест
`providers::personal_mix_tests::yandex_mix_names_do_not_hide_non_playlist_home_items`
подтверждает эту границу: из шести карточек остаётся только корректный
«Плейлист дня», а названия альбома, артиста, станции и запись с непригодным
ID не дают ложных совпадений. Живая доступность нативных подборок и
воспроизведение в управляемом профиле, переключение профилей в GUI и
независимое ревью этим тестом не подтверждаются.

### YouTube Music

| Пространство | Статус | Источник | Ограничение |
| --- | --- | --- | --- |
| Главная | Реализовано | `providers/youtube/feed.rs::home` | Работает и гостем, и с аккаунтом. Внутренний `music.youtube.com/youtubei/v1` с `WEB_REMIX`; официального YouTube Music API для этих данных не подтверждено. |
| Поиск | Реализовано | `providers/youtube/catalog.rs::search` | Только при подключённом аккаунте: поиск идёт по списку аккаунтов. Гостевой поиск не предусмотрен. |
| Медиатека | Реализовано | `providers/youtube/collection.rs::read_collection` | Избранное — плейлист `LM`; альбомы, исполнители и плейлисты читаются через browse. Нужен восстановленный аккаунт. |
| Радио | Нет | — | `has_track_radio` не включает YouTube Music; трек-радио и станции отсутствуют. |
| Рекомендации | Реализовано | `providers/youtube/feed.rs::is_mix_shelf`, `providers.rs::personal_mix` | Только миксы и персональные полки главной; отдельного рекомендательного API нет. |
| Лайки | Реализовано | `providers/youtube/likes.rs` | Внутренние `like/like` и `like/removelike`; возможен ответ, требующий подтверждения. |
| История площадки | Частично | `providers/youtube/feed.rs` | Полки «Послушать ещё раз» и «Быстрый выбор» на главной; отдельного маршрута истории нет. |

При запросе поиска, который не обслужен готовым кэшем, YouTube Music
сначала подтверждает сохранённый канал аккаунта. Если селектор изменился,
запрос использует новый селектор только после проверки канала. Если канал
не подтверждён, запрос не выполняется и чужая выдача не попадает под ключ
этого профиля. Публичный browse для гостя не использует этот путь.

При обновлении избранного `LM` новый снимок заменяет предыдущий только
после распознанной конечной страницы. Повторный курсор, нераспознанная
страница или повреждённое продолжение возвращают ошибку обновления и
сохраняют предыдущий снимок, как отмена и HTTP 429. Обычные плейлисты
и миксы сохраняют прежнюю обработку повторного курсора.

### SoundCloud

| Пространство | Статус | Источник | Ограничение |
| --- | --- | --- | --- |
| Главная | Реализовано | `providers/soundcloud.rs::home`, `providers/soundcloud/home.rs` | `mixed-selections`, trending, buzzing, activity, недавние контексты, история, лайки, подписки. Официальный [SoundCloud API Guide](https://developers.soundcloud.com/docs/api/guide) описывает `/me`, поиск, лайки и плейлисты. |
| Поиск | Реализовано | `providers/soundcloud/catalog.rs::search` | Отдельного альбома нет: альбом — плейлист с `is_album`. Поиск tracks/users/playlists. |
| Медиатека | Реализовано | `providers/soundcloud/collection.rs::read_collection` | Лайки, плейлисты, альбомы из `playlist-like`, исполнители из followings. |
| Радио | Реализовано | `providers/soundcloud.rs::track_radio`, `music/recommendations/radio.rs`, `music/station.rs` | Трек-радио и артист-станция; станция читает плейлист SoundCloud. |
| Рекомендации | Реализовано | `providers.rs::personal_mix`, `providers/soundcloud/home/snapshot.rs` | Персональные миксы из главной. |
| Лайки | Реализовано | `providers/soundcloud/likes.rs` | Трек-лайк; лайк плейлиста не входит в текущий сценарий. |
| История площадки | Частично | `providers/soundcloud/home.rs` | `/me/play-history/*` на `api-v2.soundcloud.com`; отдельного маршрута нет, официальный API Guide этот путь не описывает. |

### Jellyfin

| Пространство | Статус | Источник | Ограничение |
| --- | --- | --- | --- |
| Главная | Реализовано | `providers/jellyfin.rs::home` | Недавние `Audio` и плейлисты; для плейлистов запрашивается `MediaType=Audio`. Официальная точка входа — [Jellyfin API](https://api.jellyfin.org/). |
| Поиск | Реализовано | `providers/jellyfin/catalog.rs::search` | `Items` с `IncludeItemTypes`; плейлисты дополнительно фильтруются по Audio. |
| Медиатека | Реализовано | `providers/jellyfin/collection.rs::read_collection` | Избранное (`IsFavorite`), альбомы, исполнители, плейлисты. Запись в плейлист — при `CanEdit`. |
| Радио | Нет | — | Адаптера станции и трек-радио нет. |
| Рекомендации | Нет | `providers.rs::personal_mix` | Для Jellyfin персональный микс всегда `false`. |
| Лайки | Реализовано | `providers/jellyfin/likes.rs` | Серверное избранное. |
| История площадки | Нет | — | Не читается. Наличие подходящих серверных методов не проверялось: NOT VERIFIED. |

### OpenSubsonic

| Пространство | Статус | Источник | Ограничение |
| --- | --- | --- | --- |
| Главная | Реализовано | `providers/opensubsonic/catalog.rs::home` | [getAlbumList2](https://opensubsonic.netlify.app/docs/endpoints/getalbumlist2/) с `type=newest` и список плейлистов. |
| Поиск | Реализовано | `providers/opensubsonic/catalog.rs::search` | [search3](https://opensubsonic.netlify.app/docs/endpoints/search3/) для песен, альбомов и исполнителей. Плейлисты ищутся фильтрацией `getPlaylists` по названию. |
| Медиатека | Реализовано | `providers/opensubsonic/catalog.rs::read_collection` | [getStarred2](https://opensubsonic.netlify.app/docs/endpoints/getstarred2/) для избранного, альбомов и исполнителей; плейлисты только для чтения. |
| Радио | Нет | — | [getSimilarSongs2](https://opensubsonic.netlify.app/docs/endpoints/getsimilarsongs2/) и [getRandomSongs](https://opensubsonic.netlify.app/docs/endpoints/getrandomsongs/) есть в API, но не подключены. |
| Рекомендации | Нет | `providers.rs::personal_mix` | Персональных полок и микса нет. |
| Лайки | Только чтение | `providers/likes.rs::set`, `music/likes.rs` | Чтение starred работает; запись возвращает `Unavailable`, OpenSubsonic исключён из назначений лайка, хотя API предлагает [star](https://opensubsonic.netlify.app/docs/endpoints/star/) и [unstar](https://opensubsonic.netlify.app/docs/endpoints/unstar/). |
| История площадки | Нет | — | [scrobble](https://opensubsonic.netlify.app/docs/endpoints/scrobble/) и `playCount` не используются; журнал локальный. |

### Локальные файлы

| Пространство | Статус | Источник | Ограничение |
| --- | --- | --- | --- |
| Главная | Реализовано | `ui/home.rs`, `ui/home/listening.rs` | Локальный «Обзор» и «Для вас» по гейтам, без «Главной площадки». |
| Поиск | Реализовано | `music/library.rs::search_saved`, `music/library/local.rs` | До 30 локальных совпадений на тип; нормализация и слова выполняются в SQLite. |
| Медиатека | Реализовано | `music/library/local.rs::read` | Вкладки «Треки», «Альбомы», «Исполнители», «Плейлисты»; локальные лайки и плейлисты. |
| Радио | Реализовано | `music/recommendations/wave.rs` | Локальная Wave, не нативное радио площадки. |
| Рекомендации | Реализовано | `music/recommendations/daily.rs` | Локальные подборки из данных профиля; внешний источник не требуется. |
| Лайки | Реализовано | `music/library/local.rs::like_change`, `app2/src/storage/likes.rs` | Локальная отметка в SQLite, без сети и без площадочного назначения. |
| История площадки | Реализовано | `storage/history.rs`, `ui/history.rs` | Локальный журнал и статистика; это и есть история для локальных файлов. |

## Решение о переиспользовании

1. **Маршруты и оболочка.** Переиспользовать `Route`, `Page`, `LibraryTab`,
   `MusicTarget`, `PlaylistKey` и `LibraryLocation`. Не создавать отдельные
   экраны «Музыка Spotify» или «Музыка Jellyfin»: площадка — фильтр и источник,
   а не раздел оболочки. Основание: `app2/src/ui/workspace/routes.rs`,
   `app2/src/ui/workspace/navigation/layout.rs`.
2. **Каталог и поиск.** Переиспользовать `providers::catalog::search`,
   `providers::catalog::read`, `providers::playlists::read_playlist` и
   `music::search_cache`. Экран каталога и поиска не требует отдельных правок:
   новый провайдер подключается адаптером, внешние DTO остаются внутри
   адаптера. Login-формы и presentation-перечисления требуют правок:
   `ui/home/content/shelf.rs`, `providers::personal_mix` и
   `downloads::DOWNLOAD_ORDER` перечисляют конкретные площадки.
3. **Медиатека.** Переиспользовать `providers::collections::{read, Collection,
   CollectionKind}` и проекцию `music::library::index`. Вкладки, сортировка,
   фильтр источников, «Только скачанные», группировка и восстановление позиции
   уже общие.
4. **Радио и рекомендации.** Переиспользовать `music::recommendations`,
   `music::station`, `music::recommendations::radio` и гейты
   `has_track_radio` / `personal_mix`. Не показывать «Радио Mediadeka», если
   адаптер его не умеет; кнопка скрывается или блокируется.
5. **Лайки.** Переиспользовать `LikeIdentity`, `likes::{contains, set}`,
   очередь намерений и подтверждённые соответствия. Площадка без записи
   (OpenSubsonic) остаётся только для чтения и не попадает в destinations.
6. **Плейлисты.** Переиспользовать `playlist_edit::supports_append` и
   `playlist_edit::writable`: запись уже разрешена Spotify, Яндекс Музыке,
   YouTube Music и Jellyfin; SoundCloud и OpenSubsonic — только чтение.
   Поиск назначений для пакетного добавления проверяет общий сигнал отмены
   до и после сопоставления записей и после чтения доступных плейлистов.
   Контракт отмены одинаков на Linux, Windows и macOS; отдельный тайм-аут
   входа для macOS не ограничивает доступ к этой проверке.
7. **История.** Единый источник — локальный журнал и статистика. Серверную
   историю подключать только как дополнительный адаптер, не создавая второй
   экран истории и не подменяя локальные измерения.

## Критерии пространств MusicScope

| Пространство | Критерий приёмки | Опорный код |
| --- | --- | --- |
| Главная | Подключённый аккаунт даёт чип и полки; гость видит YouTube Music. Ошибка одной площадки не скрывает остальные. Пустая полка не рисуется. Чип фильтрует, а не переключает оболочку. | `ui/home.rs`, `ui/home/feeds.rs`, `ui/home/for_you.rs` |
| Поиск | Глобальный поиск идёт по всем подключённым каталогам и локальным сохранённым записям; тип переключается; ссылка резолвится; устаревший ответ отбрасывается; фильтр списка не ходит в сеть. | `ui/music/search.rs`, `music/search_cache.rs`, `music/library.rs` |
| Медиатека | Четыре вкладки; источник — `Scope` (локальный или профиль площадки); «Только скачанные» только для треков; сортировка и группировка живут в `PageState`, а `space_view` сохраняет вид вкладки и фильтров; после перезапуска сам выбор источника не восстанавливается ([контракт](musicscope.md)); отозванный профиль исчезает. | `ui/music/collections.rs`, `ui/music/collections/filters.rs`, `music/library/index.rs` |
| Радио | Команда доступна, только если запись играбельна и `has_track_radio` истинно для подключённого профиля. Источник радио выбирается из доступных. Станция отменяема до первой партии. Автопродолжение не запускает несуществующее радио. | `ui/home/mix/radio.rs`, `ui/autoplay.rs`, `music/recommendations/radio.rs` |
| Рекомендации | В микс попадают только персональные плейлисты и станции подтверждённых источников. Недоступная площадка не ломает микс. «Антислоп» применяется только к подтверждённым отметкам Яндекс Музыки. | `music/recommendations.rs`, `music/station/recommendations.rs`, `providers/yandex/ai_credits.rs` |
| Лайки | Локальная отметка и площадочные назначения разделены. Площадочная запись требует подтверждённого трека и разрешения площадки. Ошибка откатывается, намерение повторяется. OpenSubsonic — только чтение. | `music/likes.rs`, `ui/likes.rs`, `providers/likes.rs` |
| История | Журнал хранит 1000 запусков и пишется при первом звуке; пауза и перемотка не создают запись. Статистика считает 4/12/52 недели. Источник звука и метаданные различаются. | `v2-docs/media/listening-history.md`, `app2/src/storage/history.rs`, `app2/src/ui/history.rs` |

## Пробелы

1. **Зависимость Spotify от внутренних интерфейсов.** Главная, поиск,
   медиатека, радио и лайки используют Pathfinder, spclient и
   `/v1/me/library`. Публичный Web API покрывает часть операций, но текущий
   код на него не опирается. Риск — изменение внутреннего контракта.
2. **YouTube Music без официального API.** Главная, поиск, медиатека и лайки
   работают через недокументированный `WEB_REMIX`. Нет трек-радио; история
   площадки существует только полками главной.
3. **Яндекс Музыка без подтверждённого официального API.** Код использует
   `api.music.yandex.net`. Нет чтения серверной истории.
4. **SoundCloud.** Альбом — это плейлист с флагом; запись в плейлисты не
   поддерживается; история читается только полками и через недокументированный
   `/me/play-history`.
5. **Jellyfin.** Нет радио, рекомендаций и чтения истории. Наличие серверных
   методов для этих сценариев не проверено.
6. **OpenSubsonic.** Лайки и плейлисты только для чтения; нет радио,
   рекомендаций и истории. `getSimilarSongs2`, `getRandomSongs`, `star`,
   `unstar`, `scrobble` в API есть, но не подключены.
7. **Локальные файлы.** Нет главной, радио и рекомендаций; поиск ограничен
   30 совпадениями на тип. Локальные лайки не синхронизируются.
8. **Серверная история не унифицирована.** Локальный журнал пишет все
   источники, но история площадки отдельно не читается ни у одного
   подключённого провайдера, кроме полок SoundCloud и YouTube Music.
9. **Расхождение SPEC и кода по радио.** `SPEC.md` называет источником радио
   Spotify и Яндекс Музыку, а `has_track_radio` допускает ещё SoundCloud.
   Формулировку продукта нужно согласовать с фактическим поведением.
10. **Поиск не гостевой.** YouTube Music даёт гостевую главную, но поиск,
    медиатека и лайки требуют подключённого аккаунта.

## Open Questions / Not verified

- Стабильность и допустимость внутренних интерфейсов Spotify (Pathfinder,
  spclient, `/v1/me/library`) вне публичного Web API — NOT VERIFIED.
- Долговечность cookies и внутреннего `WEB_REMIX` для YouTube Music —
  NOT VERIFIED.
- Наличие официального публичного API Яндекс Музыки для главной, поиска,
  лайков и истории — NOT VERIFIED; используется неофициальный хост.
- Серверные методы Jellyfin для истории, радио и рекомендаций — NOT VERIFIED.
- Поддержка `getSimilarSongs2`, `getRandomSongs`, `star`, `unstar` и
  `scrobble` конкретными серверами OpenSubsonic/Navidrome — NOT VERIFIED;
  спецификация OpenSubsonic их описывает.
- Наличие истории прослушивания в официальном SoundCloud API — NOT VERIFIED;
  Guide описывает `/me`, поиск, лайки и плейлисты, но не `/me/play-history`.
- Нужно ли импортировать серверную историю в локальный журнал или оставить
  локальные измерения единственным источником статистики.

## Verification boundary

Для живой сверки состава на Windows существующий профиль задаётся через
`MEDIADEKA_SPOTIFY_TEST_PROFILE` или `MEDIADEKA_YANDEX_TEST_PROFILE`.
Игнорируемый тест `providers::live_tests::collections::live_saved_playlist_completeness`
читает инвентарь, любимые треки и состав плейлистов через существующую
привязку из копии профиля. При истёкшей привязке запуск останавливается.
`MEDIADEKA_COLLECTION_AUDIT_PROVIDER` выбирает `spotify` или `yandex`.
Каждый запуск обрабатывает до 20 плейлистов по умолчанию. Следующий запуск
использует выведенное смещение через `MEDIADEKA_COLLECTION_AUDIT_START`.
`MEDIADEKA_COLLECTION_AUDIT_LIMIT` задаёт размер партии.

Отчёт использует порядковые метки плейлистов. Он фиксирует расхождения
по нативным ID карточек, количество позиций на обеих сторонах, повторы,
недоступные позиции и расхождения в порядке. Ошибка чтения, лимит запросов
или смена сессии видны в результатах. Первая партия также сверяет любимые
треки. Этот сценарий проверяет данные, которые получает экран.
Переключение MusicScope, прокрутка и фильтры проверяются в нативном окне.

- Проверен только код на базе `1276123f` и существующие спецификации.
- Живые запросы, OAuth-входы, rate limits и региональная доступность не
  проверялись. Отсутствие вызова в коде не доказывает отсутствие возможности
  у API; такие случаи помечены NOT VERIFIED.
- Внешние ссылки ведут на официальную документацию, прочитанную при
  подготовке: [Spotify Web API](https://developer.spotify.com/documentation/web-api),
  [SoundCloud API Guide](https://developers.soundcloud.com/docs/api/guide) и
  [OpenAPI](https://github.com/soundcloud/api/blob/master/openapi/api.yaml),
  [Jellyfin API](https://api.jellyfin.org/) и
  [музыкальную документацию](https://jellyfin.org/docs/general/server/media/music/),
  OpenSubsonic [search3](https://opensubsonic.netlify.app/docs/endpoints/search3/),
  [getStarred2](https://opensubsonic.netlify.app/docs/endpoints/getstarred2/),
  [getSimilarSongs2](https://opensubsonic.netlify.app/docs/endpoints/getsimilarsongs2/).
- Проверки `cargo xtask quality --docs` и `--comments` выполняет LEAD
  централизованно; в этом исследовании сборки не запускались.

### Жизненный цикл каталога Spotify

Каталог, плейлисты, радио с каталожными данными и Home используют один драйвер
Tokio с постоянно работающим потоком. Само чтение остаётся на вызывающем
provider executor: заимствованные параметры и callback прогресса не передаются
в фоновые задачи. Soloist, аудиотракт, OAuth и явная проверка сохранённых
учётных данных не используют каталожное соединение вместо проверки входа.

Ключ переиспользования: каталог локального профиля, текущая привязка
аккаунта и поколение vault, а также Client ID. Контекст привязки выдаёт Store,
он не сериализуется и не участвует в сравнении содержимого гранта. Грант
без подтверждённой привязки не помещается в реестр. На входе, перед публикацией
успешного подключения и на выходе учитывается текущая привязка SQLite.
Disconnect, отзыв и запись нового поколения закрывают локальную старую сессию.
Изменение из другого процесса определяется при следующем использовании, а не
путём непрерывного опроса диска.

Один незавершённый connect разделяется независимыми читателями. Отмена одного
не затрагивает остальных; последний ушедший подписчик прерывает незавершённый
connect. Если upstream инвалидировал Session, повторное подключение создаёт
новую Session; не выполняется повтор самого чтения. После сетевого отказа
действует короткая пауза между новыми попытками, а ошибочный грант не
перепробуется до замены привязки. Реестр ограничен четырьмя привязками;
до четырёх чтений всего и до одного prefetch, чтобы оставалось место открытой
странице. При завершении приложения прекращается приём новых чтений,
закрываются привязки и освобождается runtime. Общие HTTP retry/TTL и лимиты
транспортов не изменяются.

Закреплённая [Session](https://github.com/starsinc1708/mediadeka/blob/24495faf2d056b6eceb2949dcb98904c353d94cf/core/src/session.rs)
хранится в Arc и захватывает Handle::current(); connect запускает sender и
dispatch, shutdown инвалидирует сессию и службы очередей. Инвалидированный
экземпляр нельзя подключить повторно. В публичном connect разрешение адреса,
TCP/key exchange, внутренние AP-повторы и authentication представляют одно
измеримое окно: ap_connect_and_authenticate. Это счётчик вызовов connect,
не счётчик TCP-сокетов; отдельные времена handshake/аутентификации неизвестны.
События spotify_session_phase отделены от логических операций и HTTP. Время
ожидания лидера, ожидание общего результата, переиспользование, чтение,
Pathfinder и дополнительные данные могут пересекаться: их нельзя суммировать
как последовательные. Реальное ускорение требует одинакового живого маршрута.
