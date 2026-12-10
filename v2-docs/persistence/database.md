---
id: persistence.database
status: implemented
type: architecture
sources:
  - app2/src/storage.rs
  - app2/src/storage/antislop.rs
  - app2/src/storage/appearance.rs
  - app2/src/storage/backup.rs
  - app2/src/storage/local_changes.rs
  - app2/src/storage/catalog_identity.rs
  - app2/src/music/catalog_identity.rs
  - app2/src/storage/credential_cleanup.rs
  - app2/src/storage/home_cache.rs
  - app2/src/storage/genius.rs
  - app2/src/storage/artwork_palette.rs
  - app2/src/storage/music/budget.rs
  - app2/src/storage/history.rs
  - app2/src/storage/interface_language.rs
  - app2/src/storage/library_projection.rs
  - app2/src/storage/listening_stats.rs
  - app2/src/storage/listening_integrations.rs
  - app2/src/integrations.rs
  - app2/src/music/library/index/recordings.rs
  - app2/src/storage/lyrics.rs
  - app2/src/storage/music.rs
  - app2/src/storage/mini_player_geometry.rs
  - app2/src/storage/playlists.rs
  - app2/src/storage/playlists/imports/cache.rs
  - app2/src/storage/queue_resume.rs
  - app2/src/storage/recommendations.rs
  - app2/src/storage/smart_playlists.rs
  - app2/src/storage/sound_cache.rs
  - app2/src/storage/sound_preferences.rs
  - app2/src/storage/space_view.rs
  - app2/src/storage/video_resume.rs
depends_on: []
used_by:
  - gui.desktop-controls
  - runtime.graceful-shutdown
  - media.local-library
  - media.smart-playlists
  - media.recommendations
  - media.listening-history
  - media.desktop-sound
  - media.local-video
  - media.video-library
  - gui.navigation
  - gui.interaction
  - gui.localization
  - cache.architecture
  - security.credentials
  - integrations.opensubsonic
  - persistence.profile-backup
---

# База данных

## Responsibility

Хранить аккаунты, маршрут, историю, плейлисты, избранное, панель, кэш аудио
и настройки оформления, языка, звука и Антислопа в одном профиле SQLite.

## Contracts

```rust
mod MIGRATIONS; // append-only, версия в PRAGMA user_version
busy_timeout = 3s;
foreign_keys = ON;
journal_mode = WAL;
```

Профиль: `%LOCALAPPDATA%\Mediadeka\app2\mediadeka.sqlite3`.
`MEDIADEKA_PROFILE_DIR` заменяет каталог.

## Invariants

- Схема append-only; более новая версия БД даёт `StoreError::NewerVersion`.
- Таблица `interface_language` хранит один языковой тег локального профиля.
  `LocalChange::InterfaceLanguage` проводит запись через журнал. Пустая
  таблица и неизвестный тег дают русский язык при чтении. Неизвестный тег
  остаётся в базе до явного выбора пользователя.
- Миграция оформления добавляет к `appearance` колонки `lyrics_font`
  (`default`, `system-sans`, `serif`) и `lyrics_size` (`small`,
  `standard`, `large`) с CHECK-ограничениями и значениями `default` и
  `standard` для существующих профилей. `LocalChange::LyricsTypography`
  входит в журнал локальных изменений и обновляет обе колонки одним UPSERT
  на исполнителе БД. Другие настройки оформления сохраняют свои значения.
- Таблица `mini_player_geometry` хранит один JSON-снимок в `STRICT`-схеме.
  Размеры должны быть конечными и положительными. Координаты, идентификатор
  дисплея, режим окна и флаг закрепления необязательны. Снимок без режима и
  флага читается как широкий режим без закрепления. Обновление целой записи
  идёт через `LocalChange::MiniPlayerGeometry` на исполнителе БД.
- Таблица `sound_preferences` содержит одну запись JSON в `STRICT`-схеме.
  До первой настройки действует профиль по умолчанию. Запись проходит
  валидацию и сохраняется целиком через `LocalChange::SoundPreferences` на
  исполнителе БД. Настройки входят в журнал локальных изменений и выполненные
  изменения сохраняются при штатном завершении приложения.
- Таблица `listening_preferences` хранит настройки интеграций одним JSON.
  Пустое или отсутствующее поле `discord_application_id` выбирает
  встроенный Application ID, а непустой корректный ID сохраняет выбор
  пользователя. Это правило применяется и к старым профилям в существующей
  схеме SQLite. `LocalChange::ListeningPreferences` сохраняет сброс как
  пустой override и сохраняет текущее значение `discord_enabled`.
- Миграция Антислопа создаёт две таблицы локального профиля. Пустая
  `antislop_setting` означает, что фильтр выключен. `antislop_track` хранит
  исключённые треки и их восстановление по точному ID Яндекс Музыки без
  суффикса альбома. ID содержит от 1 до 20 цифр ASCII и хотя бы одну ненулевую
  цифру. Повторное подтверждённое исключение обновляет подписи и порядок.
  В списке видны исключения от новых к старым, в том числе при выключенном
  фильтре. Восстановление убирает строку из списка и сохраняет разрешение с тем
  же ID при дальнейших проверках и переключении фильтра. Запись группы
  исключений сверяет флаг и учитывает разрешения в одной транзакции `Immediate`.
  Если задача отменена до получения блокировки или до фиксации, транзакция
  не публикуется. Метод возвращает ID исключённых кандидатов этой партии.
- Таблицы `STRICT` с CHECK-ограничениями; внешние ключи включены.
- Записи выполняются в транзакции `Immediate`.
- `account_source` допускает один подключённый профиль на площадку.
  При смене привязки или отключении SQLite удаляет только домашний снимок
  прежнего аккаунта. Гостевой снимок сохраняется.
- Для привязок каталога артистов и альбомов Jellyfin и OpenSubsonic
  `catalog_binding` требует непустой `profile_scope`, совпадающий с
  `identity_scope`. При миграции сохраняются сущности, ID привязок, адреса
  и предпочтительные привязки. Привязка OpenSubsonic хранится без адреса.
- `credential_staging` хранит цели незавершённых записей vault.
  `credential_cleanup` хранит цели для удаления после замены или отключения.
  Транзакция публикации удаляет новую цель из staging и добавляет
  заменённую цель в cleanup. Протокол описан в [спецификации vault](../security/credentials.md).
- `local_playlist.revision` растёт при изменении состава или порядка.
- `smart_playlist` содержит имя и версионированный набор правил без сохранённого
  состава. Выборка строится из текущей медиатеки. Миграция создаёт отдельную
  таблицу без преобразования ручных плейлистов.
- Статистика хранит отдельно воспроизведения, накопления по датам и кредиты
  исполнителей. Существующий журнал не участвует в заполнении новых таблиц.
  Строка воспроизведения хранит пары провайдера и профиля звука и метаданных.
  Чекпоинт сверяет обе действующие привязки внутри транзакции.
  `(play_id, day)` хранит наибольшее подтверждённое накопление. Покрытие,
  недельные итоги и рейтинги читают `visible_listening_stats_day`.
  Представление сверяет оба профиля с `listening_stats_active_profile`.
  Отключение аккаунта удаляет воспроизведения по обеим ролям, дневные
  накопления и кредиты удаляются каскадно.
- `recommendation_reaction` хранит последнее действие по известному
  идентификатору. `visible_hidden_recommendation` включает только скрытия
  без профиля и скрытия действующей привязки `account_source`. Пометка
  `music_revoked` для её текущих credentials скрывает строки и запрещает их
  отмену до восстановления доступа. Добавление скрытия сверяет привязку
  в самой SQL-записи. Миграция
  добавляет необязательные подписи трека и исполнителя; у старой строки
  без подписи виден ID. Выборка идёт от новых действий к старым по `ordinal`.
  Отмена по этому ключу удаляет только то скрытие, которое ещё входит
  в представление. Повторное скрытие получает новый ключ.
- `sound_cache_origin` хранит принадлежность файла provider/profile/playlist.
  Публикация с профилем требует существующей привязки к `account_source`
  в той же транзакции, которая изменяет индекс кэша.
- Восстановленная очередь отбрасывает недоступные аккаунты и отсутствующие
  локальные файлы.
- Для предстоящих записей из локальных плейлистов восстановление проверяет
  канонический путь в `local_playlist_track` и `liked_local_record`. Прошлый
  снимок очереди не возвращает в «Далее» файл, который остался на диске после
  удаления из медиатеки. Текущая и предыдущие позиции проходят обычную
  проверку доступности файла.
- Отключение аккаунта удаляет содержимое его позиций из снимка очереди.
  Номера позиций сохраняются до восстановления, поэтому поздний чекпоинт
  указывает на тот же трек. При восстановлении пропущенные позиции убираются,
  а курсор переназначается. Полный чекпоинт проверяет доступность источников
  в транзакции записи и сохраняет удалённые позиции при повторе той же сессии.
- Миграции сохраняют палитру, маршрут и пользовательские данные.
  Миграция бюджета перестраивает только восстанавливаемые снимки текстов
  по тем же ограничениям, что и обычная запись кэша. SQLite-триггеры
  защищают эти ограничения и для открытых связей прежней версии.
- `liked_remote_change.state`: `1` — подтверждено площадкой, `0` — намерение
  записано до сети и ждёт повтора. Чтения накладывают только `state=1`.
- `Store::open_default` кэширует открытый профиль на процесс: повторные
  вызовы не повторяют проверку схемы и очистку `.part`.
- SQLite защищает допуск и вытеснение производных снимков каталога и
  сопоставлений при записи из текущей и ранее открытой связи. Отдельные
  лимиты действуют для страниц, плейлистов, коллекций и попыток поиска
  вариантов. Бюджеты и области перечислены в [кэшах](../cache/architecture.md).
- Слоты `catalog-identity:` в `music_snapshot` сохраняют подтверждённые
  альтернативы релизов и исполнителей при удалении производных данных.
  Миграция копирует прежние слоты. SQLite зеркалит более поздние
  записи старой версии, поэтому удаление прежнего слота при вытеснении
  сохраняет актуальную связь. Опровержение связи в текущей версии
  сравнивает ожидаемое содержимое обоих слотов и проверяет поколение
  и привязку. Удаление области аккаунта затрагивает обе формы.
- `music_match.retry_at` задаёт срок защиты попытки и сравнивается при
  её завершении. Пустой результат сохраняет метку срока для старых
  версий. Очистка распознаёт безопасные производные строки прежнего
  формата и сохраняет действующий срок, проверенные ссылки и неизвестные
  формы.
- Вкладки медиатеки строят SQL-проекцию в отдельной базе в памяти.
  Снимок объединяет локальные и провайдерские строки по
  подтверждённым связям. В пользовательской коллекции музыкальных сервисов
  проекция также объединяет однозначные совпадения метаданных сохранённых
  треков. Такое объединение живёт в снимке в памяти.
  Позиции фиксируются в рамках одного снимка и набора фильтров. Индекс по
  ключу члена объединённой строки разрешает сохранённую позицию, первичный
  ключ ранга даёт диапазон без пропуска предшествующих строк. Видимый диапазон
  и запас прокрутки читаются блоками до 128 рангов. Уже полученные блоки
  переиспользуются при сдвиге окна, и широкая сетка может удерживать несколько
  блоков одновременно. Чтение и пересчёт выполняются на исполнителе БД.
  Последний владелец освобождает временное соединение, в том числе при
  закрытии вкладки в GUI. Проекция не добавляет миграцию в профиль.
  При открытии локальной группы в снимок входят объединённые строки с
  локальным участником этой группы. Таблица `query_scope` хранит выбранные
  пары площадки и профиля. При пустом наборе доступны все участники.
  Иначе ранжируются объединённые строки хотя бы с одним участником из
  набора. Представитель для отображения и сортировки берётся из выбранных
  участников. Очередь строится в том же порядке и при фильтре скачанных
  использует скачанную версию объединённого трека.
- `local_change` хранит намерения для маршрута, закреплений, панели, вида
  коллекции, вида пространства медиатеки и локальных настроек без секретов.
  Применение и удаление намерения составляют одну транзакцию.
- `space_view` хранит JSON вида медиатеки по ключу
  `(scope_kind, provider, profile_id, tab)`. `all` и `local` требуют пустую
  пару `provider`/`profile_id`, `profile` — непустую. `tab` ограничен
  `tracks`, `albums`, `artists`, `playlists`. Payload не содержит `sources`,
  прокрутку и очередь; повреждённый JSON при чтении заменяется значениями по
  умолчанию на стороне интерфейса. При чтении последнее намерение по полному
  ключу в `local_change` имеет приоритет над применённым видом.
- `space_selection` хранит одну строку `id = 1` с последним выбранным
  источником медиатеки и теми же CHECK-правилами, что `space_view`. Строка
  читается при запуске до `space_view`; отключение профиля, на который указывает
  выбор, сбрасывает её на `all` в транзакции отключения.
- Запись и повторное применение профильного вида, а также запись выбора
  требуют точной пары `(provider, profile_id)` в `account`. Транзакция
  отключения удаляет для этой пары применённые виды и намерения `space-view`.
- [Резервная копия профиля](profile-backup.md) не читает credentials, vault и
  аккаунтные секреты; `account`/`account_source` используются только в
  `EXISTS` для проверки действующей привязки. `startup`, `credential_*`,
  площадочные намерения лайков, производные кэши, очередь и журнал
  `local_change` не входят в копию. Импорт выполняется одной транзакцией
  `Immediate`, проверяет формат и SHA-256 до записи и откатывается целиком при
  ошибке; копия более новой схемы не применяется. Режим замены очищает
  пользовательские таблицы, `local_change` и `listening_stats_play`, не
  затрагивая привязки аккаунтов и credentials.
- `listening_history_space` индексирует `provider`, `profile_id`, `started DESC`
  для фильтра журнала по пространству. Фильтр использует существующие колонки,
  второй журнал не создаётся.
- Запись настроек асинхронна: намерение попадает в журнал и применяется на
  исполнителе БД, а интерфейс сразу показывает выбранное значение из памяти.
  Поэтому один обработчик на подсистему пишет намерения строго в порядке
  очереди, а повторное изменение того же вида заменяет ещё не записанное
  намерение. Незавершённая запись видна через флаг занятости писателя, и
  сценарии приёмки дожидаются конкретного сохранённого значения в пределах
  ограниченного срока, а не читают таблицу сразу после нажатия.
  Ошибка записи сохраняет последнее намерение в памяти подсистемы для повтора
  и не публикует «Сохранено». Штатное завершение ждёт занятые писатели, а
  прерванный процесс восстанавливает журнал при следующем открытии профиля.

## Tables

| Группа | Таблицы |
| --- | --- |
| Аккаунты | `account`, `startup`, `account_source`, `credential_staging`, `credential_cleanup`, `music_revoked` |
| Избранное | `liked_local_record`, `liked_remote_change`, `confirmed_track_link`, `like_destinations` |
| Каталог | `home_cache`, `music_snapshot`, `music_match`, `music_public_alias`, `catalog_entity`, `catalog_binding`, `catalog_address`, `catalog_preference` |
| Медиатека | `local_playlist`, `local_playlist_folder`, `local_playlist_track`, `favorite_track`, `local_tag_cache`, `local_tag_cache_budget`, `smart_playlist`, `space_view`, `space_selection` |
| История | `listening_history`, `collection_listening`, `queue_resume`, `local_video_resume` |
| Видео (TIM-80/TIM-95/TIM-110) | `video_source`, `video_title`, `video_external_id`, `video_season`, `video_episode`, `video_item`, `video_match`, `video_merge`, `video_playback_state`, `video_watch_event`, `video_collection`, `video_collection_item` |
| Статистика | `listening_stats_play`, `listening_stats_day`, `listening_stats_credit`, представления `visible_listening_stats_day` и `listening_stats_active_profile` |
| Рекомендации | `antislop_setting`, `antislop_track`, `recommendation_reaction`, представление `visible_hidden_recommendation` |
| Панель | `pinned_object`, `right_panel` |
| Восстановление записей интерфейса | `local_change`, `invalid_local_change` |
| Интеграции прослушивания | `listening_preferences`, `listening_connection` |
| Genius | `genius_connection`, `genius_access`, `genius_snapshot` |
| Палитры | `artwork_palette` |
| Звук | `sound_cache`, `sound_cache_garbage`, `sound_cache_origin` |
| Оформление | `appearance` |

## Резервирование миграций

Текущая длина `MIGRATIONS` — 68. Номера резервируются до реализации, чтобы
независимые контракты не занимали одну версию.

| Версия | Владелец | Изменение | Статус |
| --- | --- | --- | --- |
| 63 | `media.musicscope-scope` | `space_view` | implemented |
| 64 | `media.musicscope-scope` | `space_selection` (последний источник медиатеки) | implemented (TIM-67) |
| 65 | `media.musicscope-scope` | индекс `listening_history(provider, profile_id, started DESC)` | implemented (TIM-67) |
| 66 | `media.local-search` | FTS5 `local_track_search`, `local_track_search_fuzzy`, дедуплицирующая таблица `local_track_search_doc` и триггеры | implemented |
| 67 | `media.video-library` | `video_source`, `video_title`, `video_external_id`, `video_season`, `video_episode`, `video_item`, `video_match`, `video_merge`, `video_playback_state`, `video_watch_event`, `video_collection`, `video_collection_item` | implemented |
| 68 | `media.local-search` | пересборка `local_track_search_doc` и FTS, индекс `local_playlist_track_canonical`, модель метаданных дублирующегося пути (TIM-181) | implemented (wave G) |
| 69–71 | `domain.canonical-identity` | claims/aliases/release track, перестройка `catalog_entity` | proposed |
| 72 | `media.personalization` | `listening_outbox`, `listenbrainz_dispatch`, `listenbrainz_receipt`, `listenbrainz_remote_snapshot` | DDL подготовлен (TIM-71), не зарегистрирован |
| 73 | `media.madok-wave` | `track_audio`, `track_embedding`, `track_analysis_attempt`, `recommendation_event` | proposed |

Следующий незарезвированный номер — 74; 74–80 зарезервированы за
`media.device-sync` ([ADR-019](../decisions/ADR-019-device-sync.md), proposed).
Интеграционный шаг владельца реестра: после настоящих версий 69–71
добавить `&[crate::integrations::personalization::OUTBOX_MIGRATION]` на позицию 72
в `app2/src/storage.rs::MIGRATIONS` только в миграционной волне с
отдельным закрытым барьером отправки. Не переписывать применённые миграции
и не вводить пустые версии. Точный порядок, условия и список проверок —
[пакет активации ListenBrainz](../integrations/listenbrainz.md#пакет-активации-durable-outbox-tim-71).

Версия миграции — позиция в append-only реестре `MIGRATIONS`.

Раскладка 66–72 изменена 2026-12-07 волной `wave/integration-2026-12-07e`:
ни один номер из диапазона не был применён ни к одному сохранённому профилю
(максимальная версия — 65), обязательных технических зависимостей между
поиском, видео, canonical identity, personalization и аудиоанализом нет,
поэтому резервы перераспределены в порядке фактической готовности. Search и
Video получили 66 и 67 и добавлены в `MIGRATIONS`; остальные контракты
сдвинулись на 68–72 без изменения их DDL. Применённые версии 1–65 не
изменялись. Аудиоанализ TIM-56 использует таблицы `media.madok-wave` (72) и не
вводит отдельную миграцию; дополнительные поля согласуются с владельцем 72.
Конкретная раскладка внутри 68–70 фиксируется ADR-014 при реализации.
Изменение резервирования фиксируется здесь и в затронутой спецификации одним
коммитом.

2026-12-08 волна G заняла версию 68 корректностной миграцией поиска (TIM-181).
Миграция 66 к этому моменту была применена к профилям, поэтому её текст не
изменялся: 68 пересобирает `local_track_search_doc` и обе FTS-таблицы и
пересоздаёт триггеры с моделью метаданных представителя. Резервы canonical
identity, personalization и аудиоанализа сдвинуты на 69–73, диапазон
`media.device-sync` — на 74–80. Применённые версии 1–67 не изменялись;
технических зависимостей между этими контрактами и исправлением поиска нет.
Числа миграций в ADR-014/015/016/019 и их спецификациях, написанных до
2026-12-08, — исторические предложения; действующий номер при реализации
берётся из этой таблицы.

FTS5 компилируется в bundled-сборке `libsqlite3-sys`
(`SQLITE_ENABLE_FTS5` включён по умолчанию); миграция 66 наполняет индекс из
`local_playlist_track`, миграция 68 пересоздаёт триггеры и пересобирает индекс
для модели метаданных представителя, поэтому код поиска переключается на
`local_track_search` без изменения вызовов. Строка индекса адресуется `rowid`
из `local_track_search_doc` (`path` — первичный ключ), а не поиском по `path`:
удаление и обновление записи идут по `rowid`. Композитный индекс
`local_playlist_track_canonical(path, added, playlist_id, ordinal)` выбирает
представителя одним seek без временного B-tree, поэтому массовый импорт с
дублями одного пути не деградирует квадратично. Модель видео
реализована в `app2/src/video` (TIM-59); её таблицы и инварианты описаны в
[видеомедиатеке](../media/video-library.md).
`local_video_resume` не расширяется и не перестраивается: новый слой
использует тот же ключ возобновления.

## Implementation

- `app2/src/storage.rs`
- `app2/src/storage/library_projection.rs`
- `app2/src/storage/playlists.rs`
- `app2/src/storage/playlists/folders.rs`
- `app2/src/storage/sound_cache.rs`
- `app2/src/storage/space_view.rs`

## Constraints

- Не вводить ORM.
- Тяжёлые операции — вне foreground-потока.
