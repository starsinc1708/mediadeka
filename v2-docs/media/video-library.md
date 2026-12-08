---
id: media.video-library
status: active
type: architecture
sources:
  - app2/src/video.rs
  - app2/src/video/model.rs
  - app2/src/video/identity.rs
  - app2/src/video/progress.rs
  - app2/src/video/navigation.rs
  - app2/src/video/scan.rs
  - app2/src/video/schema.rs
  - app2/src/video/tests.rs
  - app2/src/playback/video.rs
  - app2/src/playback/video/source.rs
  - app2/src/playback/mpv.rs
  - app2/src/playback/mpv/video.rs
  - app2/src/storage/video_library.rs
  - app2/src/storage/video_resume.rs
  - app2/src/storage/video_playback.rs
  - app2/src/ui/video/library.rs
  - app2/examples/capture_window/video_library.rs
depends_on:
  - architecture.model
  - persistence.database
  - media.local-video
  - research.video-catalogs
related:
  - decision.video-library
  - gui.navigation
  - gui.future-surfaces-ux
  - cache.architecture
used_by:
  - gui.navigation
  - gui.future-surfaces-ux
---

# Видеомедиатека: модель и контракты

Статус: контракт действует; локальный срез TIM-80/TIM-95/TIM-110 и плеер
TIM-96 реализованы. За TIM-81 остаются провайдеры Jellyfin/TorrServer и
внешние метаданные; их живые сценарии отмечены ниже как NOT VERIFIED.

## Назначение

Зафиксировать единую модель фильмов, сериалов, сезонов, эпизодов,
видеофайлов, коллекций и источников, правила истории просмотров, состояния
воспроизведения, продолжения просмотра, идентичности видео и независимой
навигации. Модель обслуживает TIM-59 и является входом для TIM-80, TIM-81,
TIM-95, TIM-96, TIM-110, TIM-121 и TIM-160.

Границы этапа:

- TIM-59 владеет доменными типами, правилами сопоставления, политикой
  прогресса и ключами навигации. Он не создаёт таблицы профиля и не меняет
  `MIGRATIONS`.
- TIM-80 добавляет хранение, корни папок и инкрементальную индексацию.
  Схема ниже становится миграцией 67 после согласования слота с MAIN LEAD.
- TIM-81 добавляет Jellyfin и TorrServer как источники, TIM-110 — метаданные
  и списки, TIM-95/TIM-160 — экраны и карточки, TIM-96 — плеер.
- Музыкальная медиатека, её маршруты и таблицы не переиспользуются под видео
  и не меняются.

## Модель

| Сущность | Роль | Ключевые поля |
| --- | --- | --- |
| `Movie` | фильм как произведение | `id`, `name`, `year`, `overview`, `poster`, `backdrop`, `external_ids` |
| `Series` | сериал как произведение | те же поля и `seasons` |
| `Season` | сезон сериала | `id`, `series_id`, `number`, `episodes` |
| `Episode` | эпизод | `id`, `series_id`, `season_id`, `season_number`, `number`, `runtime_ms` |
| `Video` | конкретный воспроизводимый файл или поток | `id`, `source_id`, `title_id`, `season_id`, `episode_id`, `locator`, `resume_key`, `probe`, `availability` |
| `Collection` | пользовательский список произведений | `id`, `name`, `kind`, `items` |
| `Source` | корень папки, файл, сервер или ссылка | `id`, `kind`, `profile`, `location`, `enabled` |
| `PlaybackState` | последняя позиция одного `Video` в профиле | `profile`, `video`, `title`, `episode`, `position_ms`, `duration_ms`, `completed`, выбранные аудио/субтитровые дорожки |
| `WatchEvent` | запись истории просмотра профиля | `id`, `profile`, `video`, `title`, `episode`, интервалы и позиция |
| `Title` | объединённое представление фильма или сериала | `Movie` или `Series` |

`Title` существует только для операций, общих для фильма и сериала:
сопоставление, навигация, коллекции. Отдельные экраны продолжают работать с
конкретным вариантом.

### Идентификаторы

- Все публичные ID — 32 символа нижнего hexadecimal. `SourceId`, `TitleId`,
  `SeasonId`, `EpisodeId`, `VideoId`, `CollectionId` — разные типы, их нельзя
  перепутать.
- Типизированные `for_*` helpers (`TitleId::for_title`,
  `SeasonId::for_season`, `EpisodeId::for_episode`, `VideoId::for_video`,
  `CollectionId::for_collection`) выводят детерминированный ID из
  пространства имён и естественного ключа. TIM-80 использует их для
  повторной индексации: тот же файл в том же источнике получает тот же ID.
- `TitleId::for_title(kind, parts)` включает тип произведения, поэтому фильм и
  сериал с одинаковым названием не collide. `SeasonId::for_season(series,
  number)` и `EpisodeId::for_episode(series, season, number)` включают
  родителя; одинаковые номера у разных сериалов не collide.
- `Source::stable_id` строится из `dedup_key`, а не из отображаемого имени.
  Переименование источника не создаёт второй источник.
- `dedup_key` локального источника приводит компоненты пути, убирает
  завершающий разделитель и `.`/`..`, затем нормализует регистр на Windows.
  Серверный источник включает площадку, профиль и нормализованный базовый
  адрес без завершающего `/`.
- Профиль — `(provider, profile_id)`. Отсутствие профиля означает гостя;
  локальный источник и локальный файл профиля не имеют. Прогресс просмотра и
  история привязаны к активному профилю и для локальных файлов: гость пишет
  пустую пару, аккаунт — свою. Глобальная таблица `local_video_resume`
  остаётся совместимой с прежним плеером и заполняется только для гостя.

### Инварианты

- Фильм не имеет сезона и эпизода. Эпизод всегда имеет сериал, сезон и номер.
  `Video` с эпизодом обязан иметь `title_id` и `season_id`.
- Год произведения — `1870..=2200`. Пустой год допустим: он не выдумывается.
- Внешние ID проверяются по схеме: TMDb/TVDB — цифры, IMDb — `tt` и 7–10
  цифр. Повтор одной схемы и значения внутри произведения запрещён.
- Постер, кадр и ссылка не содержат управляющих символов и ограничены
  4096 байтами. Пустая ссылка отклоняется.
- `Collection` хранит уникальные произведения и уникальные позиции.
  Повторное добавление идемпотентно, удаление не трогает само произведение.
- `WatchEvent` не может закончиться раньше начала или иметь позицию больше
  длительности. История ограничена 10 000 записей на профиль. Фактически
  просмотренное время — не больше интервала события, поэтому возобновление с
  90-й минуты после 10 минут просмотра не даёт 100 минут.
- `PlaybackState` и `WatchEvent` без профиля относятся к гостю; состояние
  профиля не смешивается с гостевым и с другим профилем.
- Доменный модуль не выполняет ввод-вывод, не знает GPUI, SQLite и площадки.
  Он зависит только от `model` и стандартных типов. Чистый
  `file_resume_key` вычисляет ключ из переданных длины, времени и пути;
  чтение метаданных выполняет адаптер плеера.

## Идентичность и сопоставление источников

Сопоставление не сливает произведения по одному имени файла и не угадывает
сезон или эпизод.

| Доказательство | Решение | Уверенность |
| --- | --- | --- |
| Совпадает внешний ID (TMDb, TVDB, IMDb) | `SameWork` | 100 |
| Совпадает нормализованное название и год одного типа | `SameWork` | 90 |
| Совпадает только название, года нет хотя бы с одной стороны | `Possible` | 60 |
| Разный тип (фильм и сериал) | `Different` | — |
| Разные значения одного внешнего ID | `Different` | — |
| Одинаковое название, разные годы | `Different` (ремейк) | — |
| Разные названия | `Different` | — |

Правила:

- Конфликт внешнего ID проверяется раньше совпадения названия. Одно
  совпавшее значение не перекрывает конфликт другой схемы.
- `Possible` и `Ambiguous` не создают связь автоматически. Они показываются
  пользователю как кандидаты и не меняют `Video.title_id`.
- Группировка дубликатов требует попарного подтверждения. Транзитивное
  слияние через промежуточное произведение запрещено, иначе один фильм
  склеил бы два разных.
- Эпизод сравнивается только после подтверждённого сериала. Совпадение
  сезона и номера эпизода — `Same`; другой номер — `Different`. Название
  эпизода не является доказательством, потому что локализуется.
- Слияние произведений записывается с доказательством и временем и
  обратимо. Слияние файлов не удаляет ни один `Video`: несколько источников
  одного произведения остаются отдельными воспроизводимыми вариантами.
- Разные качества, кодеки и источники одного произведения не считаются
  дублями. Дубль — это два произведения или два эпизода с одним
  подтверждённым основанием.

## История, состояние и продолжение просмотра

- `PlaybackState` хранится на `(profile, video)`, а «Продолжить» строится по
  `(profile, title, episode)`. Если один эпизод доступен из двух источников,
  виден один элемент с последней позицией; выбор детерминирован по времени
  обновления, а при равенстве — по `video` ID. Если последняя запись
  завершена, эпизод не показывается, даже когда старая позиция другого
  источника не завершена. Профили не смешиваются: один и тот же эпизод,
  просмотренный двумя профилями, даёт два элемента.
- Политика по умолчанию: продолжение учитывается после 15 секунд, но не
  позже половины короткого ролика; завершением считаются последние 90 секунд
  при пройденных 90% или 95% длительности. Абсолютный хвост не завершает
  короткий ролик в начале. Политика конфигурируема и проверяется на
  конечность.
- `NotStarted`, `InProgress` и `Finished` — разные состояния. Завершённый
  эпизод не попадает в «Продолжить», но остаётся в истории.
- «Следующий эпизод» идёт по возрастанию сезона и номера. Спецвыпуски
  сезона 0 не пропускаются при переходе из спецвыпуска, но не выбираются
  вместо обычного следующего эпизода.
- История хранит фактические интервалы, позицию и профиль. Она не
  складывается с музыкальной историей и не влияет на статистику
  прослушивания. Удаление произведения удаляет его события; удаление
  источника оставляет историю.
- Достижение конца сбрасывает позицию возобновления, как в существующем
  плеере; `PlaybackState.completed` сохраняет факт завершения отдельно.
- Выбранные аудио- и субтитровая дорожки входят в состояние и «Продолжить» и
  применяются к libmpv плеером; пустой или слишком длинный идентификатор
  дорожки отклоняется, неизвестный — заменяется дорожкой по умолчанию.

## Независимая навигация

В левой колонке появляется самостоятельный раздел `Видео` после группы
`Медиатека`. Он не дублирует музыкальные пункты и не переиспользует
`Page`/`Route` музыки.

Вкладки: `Обзор`, `Фильмы`, `Сериалы`, `Продолжить`, `История`,
`Локальные файлы`.

Ключи маршрутов:

- `video` — обзор;
- `video/library/{section}` — вкладка;
- `video/movie/{id}`, `video/series/{id}` — карточка произведения;
- `video/collection/{id}` — коллекция;
- `video/play/{id}` — окно плеера.

Ключи стабильны для сохранения последнего маршрута и для командной палитры.
Неизвестный ключ отклоняется, а не открывает пустой экран. Музыкальные
маршруты не меняются. Реализация экранов — TIM-95/TIM-160, окно плеера
остаётся отдельным и использует существующий libmpv.

## Локальная папка и экраны (TIM-80, TIM-95, TIM-110)

Реализованный вертикальный срез:

- `app2/src/video/scan.rs` обходит локальную папку рекурсивно, пропускает
  скрытые записи и симлинки, принимает расширения `mkv`, `mp4`, `m4v`, `avi`,
  `mov`, `webm`, `wmv`, `ts`, `m2ts`, `flv`. Имя без расширения разбирается в
  фильм или сериал по маркерам `S01E02` и `1x02`; год `1870..=2200`
  отделяется, типовые теги релиза (`1080p`, `web-dl`, `x265` и подобные)
  отбрасываются. Остаток после маркера становится названием эпизода, иначе
  используется локализованная подпись «Эпизод N». Если название не извлекается,
  произведение получает локализованное «Без названия»; исходный стем
  (`S01E01`, `01`) в название не подставляется.
- Локальные fallback-метаданные берутся только из доступных источников:
  имени файла, затем ближайшей папки с осмысленным названием. Числовое или
  служебное имя файла (`01.mkv`, `S01E01.mkv`) не становится названием
  произведения. Служебные папки `Season`, `Сезон`, `Series`, `Сериалы`,
  `TV`, `Shows`, `Video`, `Видео`, `Movies`, `Фильмы`, `Кино`, `Films`,
  `Downloads`, `Загрузки`, `Media`, `Медиа`, `Медиатека` пропускаются. Год
  из имени папки используется, только когда в имени файла года нет. Название
  эпизода, год, сезон и номер не выдумываются: отсутствующее значение остаётся
  пустым.
- Разобранные метаданные сохраняются в `video_title`, `video_season` и
  `video_episode` и переиспользуются при повторной индексации: неизменённые
  файлы не перезаписываются. Это кэш локальных метаданных; внешние
  TMDb/TVDB-ответы здесь не запрашиваются и не подменяют локальные данные.
  Постер синхронизируется на уровне произведения даже для неизменённого
  файла, поэтому добавленный или заменённый `poster.*` подхватывается
  следующим сканированием.
- Постер ищется рядом с файлом и вверх по родительским папкам до корня
  источника: `<имя файла>.<ext>`, затем `poster.<ext>`, `folder.<ext>`,
  `cover.<ext>` для `jpg`, `jpeg`, `png`, `webp`. Учитываются только обычные
  файлы: симлинк не копируется. Файл ограничен 8 MiB; расширение должно
  совпадать с форматом изображения (JPEG/PNG/WebP), размеры — не больше
  12 000 px на сторону и 64 Мпикс. Найденный файл копируется в
  `<профиль>/video-posters/` под именем `SHA-256 содержимого.ext`, а в
  `video_title.poster_uri` остаётся переносимый ключ `video-poster://<ключ>`.
  Ключ проверяется как `[0-9a-f]{64}.(jpg|jpeg|png|webp)`, а путь остаётся
  внутри каталога профиля. При чтении `Store` разрешает ключ в абсолютный
  путь профиля и отдаёт его экрану. Оригинал можно переместить или удалить —
  постер остаётся. После индексации чистятся только hash-файлы кэша, на
  которые больше не ссылается ни одно произведение. Сетевые URL постеров
  сохраняются как есть и имеют приоритет над локальным кэшем.
- `app2/src/storage/video_library.rs` пишет только в существующие таблицы
  `video_*`: источник по `dedup_key`, произведение, сезон и эпизод по
  стабильным ID, файл по `(source_id, locator)`. Инкрементальная повторная
  индексация сравнивает `size_bytes` и `modified_at_ms` и производные
  `title_id`/`season_id`/`episode_id`: неизменённые файлы не перезаписываются,
  изменённые обновляются, исчезнувшие помечаются
  `availability='missing'` и исчезают из выдачи без удаления истории.
  `indexed_at_ms` источника обновляется в той же транзакции. При обновлении
  `video_item.title_id`/`episode_id` денормализованные ссылки в
  `video_playback_state` и `video_watch_event` синхронизируются в той же
  транзакции, а «Продолжить» читает текущую связь через `video_item`.
- Перемещение файла внутри источника создаёт новый `video_item` с новым
  `locator`; старый помечается `missing`. Если у старого файла было состояние
  воспроизведения и доступен ровно один файл того же произведения и эпизода,
  состояние переносится на него в той же транзакции. При двух и более
  доступных вариантах перенос не выполняется, чтобы не выбрать произвольную
  копию. При конфликте с уже существующим состоянием целевого файла старая
  строка не удаляется: `UPDATE OR IGNORE` оставляет оба состояния. Поэтому
  «Продолжить» сохраняет позицию после переименования или переноса в другую
  папку сериала, но не сливает варианты.
- Если корень источника временно недоступен (диск отключён, папка
  переименована, нет прав), сканирование возвращает `ScanError::RootUnavailable`
  вместо пустого результата. Доступные файлы источника переводятся в
  `availability='unreachable'`, каталог и история сохраняются, выдача
  «Продолжить» и списки произведений не показывают недоступные файлы.
  Следующее успешное сканирование возвращает файлы в `available`. Ошибка
  чтения отдельного вложенного файла не отменяет остальной каталог.
  При загрузке профиля локальные корни проверяются на дисковом пуле, поэтому
  недоступный источник виден и при нулевом числе файлов. Постоянный индикатор
  выводится во всех разделах по `sources.iter().any(|source| source.unreachable)`
  и не стирается успешной загрузкой каталога.
- «Продолжить» читается из `video_playback_state` текущего профиля (гость —
  пустые `provider`/`profile_id`). Дубликаты пары `(title, episode)`
  схлопываются по свежести, завершённое и позиция у конца исключаются.
  Состояние без доступного `video_item` не попадает в выдачу. Плеер TIM-96
  записывает состояние для текущего профиля. Старый прогресс из
  `local_video_resume` читается только как запасной вариант гостевого профиля.
- «История» читает `video_watch_event` текущего профиля: название, сезон,
  номер и название эпизода, позицию, признак завершения, новые записи первыми,
  предел 200 строк на экран. Плеер TIM-96 записывает события в область
  текущего профиля. Гость и аккаунты не смешиваются. При отсутствии событий
  экран показывает пустое состояние.
- Экраны живут в существующей оболочке: раздел `Видео` в левой колонке
  (`Page::Video`, оболочный маршрут `video`), вкладки
  `Обзор/Фильмы/Сериалы/Продолжить/История/Локальные файлы`, сетка карточек
  с постером 2:3, карточка фильма и сериала с сезонами и эпизодами,
  подключение папки и повторная индексация. Внутренняя навигация использует
  `VideoRoute` (`video/library/{section}`, `video/movie/{id}`,
  `video/series/{id}`) и не входит в музыкальные `Route`.
- «Локальные файлы» перечисляет корни-источники, путь и признак
  недоступности, повторную индексацию. Постер отображается из разрешённого
  локального файла кэша или http-ссылки; без него остаётся буквенная заглушка.
  Сетка и постеры используют существующие токены и Fluid Glass, второй UI
  framework не вводится.
- На минимальном окне 800×400 сетка переключается в компактный режим,
  когда измеренная высота прокрутки меньше 340 DIP: ширина карточки
  вычисляется из высоты области, постер остаётся 2:3, год под подписью
  скрывается, заголовок секции уменьшается. Резерв учитывает реальные
  line-box подписи (`1.25 × font size`), нижний отступ и зазор секции;
  проверка кадра требует, чтобы `caption.bottom` был выше нижней границы
  прокрутки. Карточка с подписью целиком помещается по вертикали и
  горизонтали; прокрутка показывает следующие секции. На больших окнах
  сохраняется ширина постера 150 DIP. Высота области берётся из
  `track_scroll`, а до первого layout — оценочно из высоты окна.

### Визуальная приёмка сетки и экранов

Сценарий `--video-library <каталог кадров> seeded|empty` в
`app2/examples/capture_window/video_library.rs` снимает раздел «Видео» на
1440×900 и 800×400 и пишет `video.json` рядом с кадрами. Профиль наполняется до
старта окна: `seed_video_folder_capture` индексирует временную папку с
`Дорога домой 2019.mkv`, `Северный ветер S01E01 Первый снег.mkv` и настоящим
`poster.png` 2×3 через тот же `scan_folder`, `cache_posters` и
`apply_video_scan`, что и кнопка «Добавить папку». Поэтому кадры проверяют не
только заглушку, но и локальный кэш и отрисовку постера.

Кадры `video-overview`, `video-overview-scrolled`, `video-movies`,
`video-folders`, `video-history`, `video-movie`, `video-series` проверяются
численно: на
`1440×900` при `96` DPI постер занимает `148×222` пикселя (отношение ширины к
высоте `0.667`, допуск `0.02`), ширина карточки `150` DIP, под постером не
меньше 20 пикселей подписи, левая и правая границы внутри области
содержимого, обе карточки объявлены в дереве доступности. На `800×400`
компактная карточка занимает `65×97` пикселей при том же отношении `2:3`:
постер и подпись целиком лежат внутри области прокрутки (`caption_bottom`
318 при нижней границе не ниже 320), по горизонтали карточка не выходит за
границы содержимого. Сценарий требует хотя бы одну полностью видимую карточку
в каждом окне; частично видимая карточка у нижней границы прокрутки не
считается дефектом.

Кадры выявили и зафиксировали два дефекта: карточки фильма и сериала в «Обзоре»
использовали один и тот же элемент `video-title` с индексом `0`, из-за чего
debug-сборка падала на дубликате узла доступности — теперь карточки разделены
`video-movie` и `video-series`; строка файла на экране фильма дублировала
«Смотреть» вместо имени файла — теперь показывает имя файла.

## Плеер (TIM-96)

Плеер остаётся одним окном и одним экземпляром libmpv. Окно
`app2/src/ui/video.rs` расширяет существующий worker
`app2/src/playback/video.rs`, а не создаёт второй медиадвижок.

### Владение аудиовыходом

- Перед открытием окна музыкальный тракт останавливается командой
  `Command::StopForVideo`; видеоплеер стартует только после подтверждения
  `Result<Option<f64>, String>` от воркера звука. Музыкальная очередь и
  позиция сохраняются, но движок и `mpv` освобождаются.
- Пока видео владеет звуком (`Playback::video_holds_audio`), громкость, выбор
  устройства, пауза и смена режима вывода музыкального тракта не действуют;
  после закрытия окна владение возвращается. Два звуковых тракта одновременно
  не работают; контракт описан в [аудиотракте](audio-pipeline.md#владение-выходом-при-видео).
- Натуральный сценарий `ui::video::tests::native_local_video_restores_after_close`
  запускает музыкальный файл, открывает видео и проверяет, что музыкальный
  плеер `dormant`, а позиция музыки не изменилась.
- Повторное открытие при уже открытом окне или незавершённом открытии
  блокируется единым guard: активируется существующее окно, музыка повторно не
  останавливается. Тест `ui::video::guard_tests`.
- Видео наследует внутреннее устройство вывода и громкость музыкального
  плеера; внешний рендерер не переносится.

### Дорожки, субтитры и главы

- `track-list` читается после загрузки файла и после смены дорожки:
  `id`, `type`, `title`, `lang`, `codec`, `selected`, `external`, `default`,
  `albumart` отбрасывается. Дорожки перечисляются типами `TrackInfo` и
  `TrackKind`, а не строками интерфейса.
- Выбор дорожки — `aid`/`sid` со значением `no` для отключения; выбранные
  встроенные дорожки сохраняются в `video_playback_state` и восстанавливаются
  после повторного открытия и перезапуска. Неизвестный сохранённый ID не
  роняет плеер: он пропускается, применяется дорожка по умолчанию.
- ID внешней субтитровой дорожки не сохраняется: после повторного открытия
  его уже нет, а совпавший числовой ID встроенной дорожки выбрал бы чужую
  субтитровую дорожку. Внешний файл добавляется заново пользователем;
  сохранение пути потребовало бы колонки в `video_playback_state` и отдельной
  миграции. Тест `selected_external_subtitle_is_not_persisted` и нативный
  сценарий reopen фиксируют это поведение.
- Внешние субтитры добавляются `sub-add <путь> select`. Whitelist lavf
  расширен текстовыми демуксерами (`srt`, `ass`, `webvtt`, `microdvd`, `mpl2`
  и родственные), иначе libmpv отклонял `sub-add` (`MPV_ERROR_COMMAND`).
  Ошибка добавления показывается в статусе и не останавливает воспроизведение;
  путь не в UTF-8 даёт сообщение, а не ошибку сессии.
- Для потокового видео (`TorrServer`) `sub-add` локального файла недоступен:
  protocol whitelist сетевого демуксера не открывает `file`. Интерфейс
  показывает пояснение и не завершает сессию.
- Главы читаются из `chapter-list` и показываются кнопками; переход выполняет
  подтверждённый seek на время главы через тот же `SeekPhase`, что и обычный
  seek. Заголовки глав необязательны, список прокручивается в пределах
  ограниченной высоты.

### Аппаратное декодирование

`hwdec=auto-safe` запрашивается при открытии локального и сетевого видео.
Отчёт строится только по фактическим свойствам libmpv: `hwdec-current` (имя
реально выбранного декодера) и `hwdec-interop`. До загрузки декодера
`hwdec-current` ещё не отражает фактический декодер и может быть пустым или
`no`, поэтому значение читается после первого отрисованного кадра и по
наблюдению свойства.
`HardwareDecode::Pending` означает «ещё не было кадра», `Unavailable` —
«аппаратное не включилось, работает программное декодирование», `Active` —
подтверждённый декодер. Строки `auto`, `auto-safe`, `auto-copy`, `yes` и
`copy` не считаются именем декодера: это запрос, а не подтверждение. Настройка
`auto-safe` не выдаётся за аппаратное измерение.

### Следующий эпизод, позиция и «Продолжить»

- При `eof-reached`/`End` worker ищет следующий эпизод по возрастанию сезона и
  номера (`video_item`, `video_episode`, `video_season`), пропускает
  недоступные файлы и не выбирает спецвыпуск сезона 0 вместо обычного
  следующего. Найденный файл загружается в тот же libmpv без закрытия окна.
  Переход выполняется только для текущего загруженного файла: `End` сверяется
  с `playlist_entry_id` из `start-file`, а `eof-reached` игнорируется, пока
  новый файл не загружен. Запоздалое событие прежнего файла не перескакивает
  через эпизод; тест `bundled_mpv_three_episodes_do_not_skip_after_stale_end_events`.
- Перед переключением завершённый эпизод сохраняется: для гостя
  `local_video_resume` получает позицию `0`, `video_playback_state` —
  фактическую позицию, `completed = 1` и выбранные дорожки. Новый эпизод
  открывается со своей сохранённой позиции.
- `Checkpoint` пишется в `video_playback_state` и `video_watch_event` в области
  профиля; `local_video_resume` обновляется только для гостя и остаётся
  совместимой с прежним плеером. `video_playback_state` наполняет «Продолжить»
  реальными `position_ms` и `duration_ms`. Завершённое состояние исключается из
  «Продолжить», остаётся в карточке произведения, а `video_watch_event`
  получает одну запись просмотра на сессию с фактической позицией,
  длительностью и завершением.
- Чтение позиции: сначала `video_playback_state` для найденного `video_item`
  в области профиля; если строки нет или позиция нулевая, для гостя
  используется совместимый `local_video_resume` по байтовому ключу файла, для
  аккаунта — старт с `0`. Завершённое состояние и позиция не меньше
  длительности дают старт с `0`. При переименовании или переносе файла
  индексация переносит состояние на новый `video_item`, поэтому «Продолжить»
  сохраняет позицию; устаревшая строка `local_video_resume` нового ключа не
  блокирует перенос.
- Область профиля — та же, что читает видеотека: активная пара
  `(provider, profile_id)` аккаунта, для гостя — пустая. Плеер получает
  область при открытии окна и пишет состояние и историю в неё, поэтому
  «Продолжить» и «История» видят прогресс в account-сессии. `local_video_resume`
  не имеет профиля, поэтому пишется только в гостевой области, а legacy-fallback
  «Продолжить» включается только для гостя: прогресс гостя и аккаунта не
  пересекается. Видео без записи в каталоге (открытое из проводника) сохраняет
  `local_video_resume` только для гостя.
- Видео наследует выбранное музыкальным плеером внутреннее устройство вывода и
  громкость; внешний рендерер (Soloist/DLNA) не переносится в libmpv видео.

### Полноэкранный режим и Ambilight

- Полноэкранный режим — свойство окна плеера: `Window::toggle_fullscreen`,
  выход по `Esc` возвращает оконный режим, повторный `Esc` закрывает окно и
  сохраняет позицию. Фокус окна и клавиатурная навигация сохраняются, другие
  окна Mediadeka не меняются.
- Ambilight — визуальный эффект: средний цвет кадра (выборка до 256 пикселей)
  окрашивает фон вокруг поверхности видео. Эффект включается кнопкой,
  отключается повторным нажатием и принудительно отключён при
  `cx.reduce_motion()`. Это не измерение аппаратных возможностей и не
  изменение видеокадра.

### Проверки плеера

Целевые проверки без ручных шагов:

- `storage::video_playback` — порядок эпизодов и сезонов, пропуск
  недоступных файлов, запись и чтение позиции, дорожек и завершения, область
  профиля, история просмотра, вытеснение по лимиту и идемпотентность
  повторной записи, перенос состояния при переименовании файла, запрет
  недопустимой области и слишком длинного идентификатора дорожки.
- `playback::video` — подтверждение seek, старт `HardwareDecode` с `Pending`
  и отчёт после кадра, приоритет `video_playback_state` над
  `local_video_resume` только в гостевой области, отсутствие cross-scope
  протечки через legacy и историю, сохранение файла без встроенных субтитров,
  отказ от сохранения ID внешней дорожки, отсутствие перескока по устаревшему
  `End`, запись `Checkpoint` в обе таблицы и один history-эвент на сессию.
- `ui::video::guard_tests` — второй клик не запускает вторую остановку музыки и
  второе окно; закрытие окна один раз освобождает аудиовыход.
- Игнорируемые нативные тесты требуют bundled libmpv и `ffmpeg`:
  `bundled_mpv_lists_tracks_chapters_and_adds_external_subtitles`,
  `bundled_mpv_adds_external_subtitles_without_embedded_tracks_and_drops_them_on_reopen`,
  `bundled_mpv_advances_to_the_next_episode_and_records_completion` и
  `bundled_mpv_three_episodes_do_not_skip_after_stale_end_events`.
  Fixtures генерируются во временном каталоге (`testsrc2`, две audio-дорожки,
  `srt`, две главы; сериал из трёх эпизодов) и не коммитятся.
- Реальный прогон Windows x64, libmpv `v0.42.0-169-gb7339522c`:
  Matroska/FFV1 с двумя audio-дорожками, встроенными `subrip`-субтитрами и
  двумя главами — 2 audio, 1 встроенная субтитровая дорожка, внешний `srt`
  добавлен и выбран, seek по главе подтверждён на `2000 мс`; файл без
  встроенных субтитров — внешний `srt` добавлен, после повторного открытия не
  выбран; сериал из двух эпизодов — восстановление с `3000 мс`, автопереход,
  `completed = 1` и `position = 0` у завершённого, ровно одно событие истории
  для завершённого эпизода и второе только после сохранения следующего; три
  эпизода — первый завершён, второй играет, третий не тронут. `hwdec` на этой
  машине честно отчитался как `Unavailable` после первого кадра.

## Хранение: миграция 67

Схема нормативна для TIM-80 и хранится как `video::MIGRATION` в
`app2/src/video/schema.rs`; копия ниже нужна для чтения контракта. Слот 67
подтверждён MAIN LEAD 2026-12-07 (волна `wave/integration-2026-12-07e`), схема
добавлена в `MIGRATIONS`: профиль на версии 65 получает таблицы видео при
переходе на 67. Тест `video_schema_enforces_identity_and_state_invariants`
исполняет этот SQL на чистой SQLite и проверяет ограничения.

```sql
CREATE TABLE video_source (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN
        ('local-folder','local-file','jellyfin','torrserver','direct-url')),
    provider TEXT,
    profile_id TEXT,
    dedup_key TEXT NOT NULL UNIQUE,
    location TEXT NOT NULL,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
    indexed_at_ms INTEGER CHECK (indexed_at_ms IS NULL OR indexed_at_ms >= 0),
    created_at_ms INTEGER NOT NULL DEFAULT 0,
    CHECK (trim(location) <> '' AND trim(name) <> '' AND trim(dedup_key) <> ''),
    CHECK ((kind = 'jellyfin' AND provider = 'jellyfin'
                AND profile_id IS NOT NULL AND profile_id <> '')
        OR (kind <> 'jellyfin' AND provider IS NULL AND profile_id IS NULL)),
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*')
) STRICT;

CREATE TABLE video_title (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('movie','series')),
    name TEXT NOT NULL,
    original_name TEXT,
    year INTEGER CHECK (year IS NULL OR year BETWEEN 1870 AND 2200),
    overview TEXT,
    poster_uri TEXT,
    poster_width INTEGER CHECK (poster_width IS NULL OR poster_width > 0),
    poster_height INTEGER CHECK (poster_height IS NULL OR poster_height > 0),
    backdrop_uri TEXT,
    backdrop_width INTEGER CHECK (backdrop_width IS NULL OR backdrop_width > 0),
    backdrop_height INTEGER CHECK (backdrop_height IS NULL OR backdrop_height > 0),
    added_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
    CHECK (trim(name) <> ''),
    CHECK (updated_at_ms >= added_at_ms),
    UNIQUE (id, kind)
) STRICT;

CREATE TABLE video_external_id (
    title_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('movie','series')),
    scheme TEXT NOT NULL CHECK (scheme IN ('tmdb','tvdb','imdb')),
    value TEXT NOT NULL,
    PRIMARY KEY (title_id, scheme, value),
    UNIQUE (scheme, kind, value),
    CHECK ((scheme = 'imdb' AND length(value) BETWEEN 9 AND 12
                AND substr(value, 1, 2) = 'tt'
                AND substr(value, 3) NOT GLOB '*[^0-9]*')
        OR (scheme IN ('tmdb','tvdb') AND length(value) BETWEEN 1 AND 12
                AND value NOT GLOB '*[^0-9]*')),
    FOREIGN KEY (title_id, kind) REFERENCES video_title(id, kind) ON DELETE CASCADE
) STRICT;

CREATE TABLE video_season (
    id TEXT PRIMARY KEY NOT NULL,
    series_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    number INTEGER NOT NULL CHECK (number >= 0),
    name TEXT,
    overview TEXT,
    poster_uri TEXT,
    poster_width INTEGER CHECK (poster_width IS NULL OR poster_width > 0),
    poster_height INTEGER CHECK (poster_height IS NULL OR poster_height > 0),
    UNIQUE (series_id, number),
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*')
) STRICT;

CREATE TABLE video_episode (
    id TEXT PRIMARY KEY NOT NULL,
    series_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    season_id TEXT NOT NULL REFERENCES video_season(id) ON DELETE CASCADE,
    number INTEGER NOT NULL CHECK (number >= 0),
    name TEXT NOT NULL,
    overview TEXT,
    runtime_ms INTEGER CHECK (runtime_ms IS NULL OR runtime_ms > 0),
    air_date TEXT,
    still_uri TEXT,
    still_width INTEGER CHECK (still_width IS NULL OR still_width > 0),
    still_height INTEGER CHECK (still_height IS NULL OR still_height > 0),
    UNIQUE (series_id, season_id, number),
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
    CHECK (trim(name) <> '')
) STRICT;

CREATE TABLE video_item (
    id TEXT PRIMARY KEY NOT NULL,
    source_id TEXT NOT NULL REFERENCES video_source(id) ON DELETE CASCADE,
    title_id TEXT REFERENCES video_title(id) ON DELETE SET NULL,
    season_id TEXT REFERENCES video_season(id) ON DELETE SET NULL,
    episode_id TEXT REFERENCES video_episode(id) ON DELETE SET NULL,
    locator TEXT NOT NULL,
    resume_key BLOB NOT NULL CHECK (length(resume_key) = 32),
    size_bytes INTEGER CHECK (size_bytes IS NULL OR size_bytes >= 0),
    modified_at_ms INTEGER CHECK (modified_at_ms IS NULL OR modified_at_ms >= 0),
    duration_ms INTEGER CHECK (duration_ms IS NULL OR duration_ms > 0),
    width INTEGER CHECK (width IS NULL OR width > 0),
    height INTEGER CHECK (height IS NULL OR height > 0),
    video_codec TEXT,
    audio_codec TEXT,
    container TEXT,
    probe TEXT NOT NULL CHECK (probe IN ('pending','complete','failed')),
    availability TEXT NOT NULL CHECK (availability IN
        ('available','missing','unreachable')),
    added_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    UNIQUE (source_id, locator),
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
    CHECK (trim(locator) <> ''),
    CHECK (title_id IS NOT NULL OR (season_id IS NULL AND episode_id IS NULL)),
    CHECK ((season_id IS NULL) = (episode_id IS NULL))
) STRICT;

CREATE INDEX video_item_title ON video_item (title_id);
CREATE INDEX video_item_episode ON video_item (episode_id);

CREATE TABLE video_match (
    video_id TEXT NOT NULL REFERENCES video_item(id) ON DELETE CASCADE,
    candidate_title_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK (state IN
        ('suggested','confirmed','rejected','conflict','ambiguous')),
    evidence TEXT NOT NULL,
    confidence INTEGER NOT NULL CHECK (confidence BETWEEN 0 AND 100),
    observed_at_ms INTEGER NOT NULL,
    PRIMARY KEY (video_id, candidate_title_id)
) STRICT;

CREATE TABLE video_merge (
    merge_id INTEGER PRIMARY KEY AUTOINCREMENT,
    from_title_id TEXT NOT NULL,
    into_title_id TEXT NOT NULL,
    evidence TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    reverted_at_ms INTEGER,
    CHECK (from_title_id <> into_title_id),
    CHECK (reverted_at_ms IS NULL OR reverted_at_ms >= created_at_ms)
) STRICT;

CREATE TABLE video_playback_state (
    video_id TEXT NOT NULL REFERENCES video_item(id) ON DELETE CASCADE,
    provider TEXT NOT NULL DEFAULT '',
    profile_id TEXT NOT NULL DEFAULT '',
    title_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    episode_id TEXT,
    audio_track TEXT CHECK (audio_track IS NULL OR length(audio_track) BETWEEN 1 AND 64),
    subtitle_track TEXT CHECK (subtitle_track IS NULL OR length(subtitle_track) BETWEEN 1 AND 64),
    position_ms INTEGER NOT NULL CHECK (position_ms >= 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    completed INTEGER NOT NULL CHECK (completed IN (0,1)),
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (video_id, provider, profile_id),
    CHECK ((provider = '' AND profile_id = '')
        OR (provider <> '' AND profile_id <> '')),
    CHECK (duration_ms = 0 OR position_ms <= duration_ms)
) STRICT;

CREATE INDEX video_playback_recent
    ON video_playback_state (provider, profile_id, updated_at_ms DESC);
CREATE INDEX video_playback_episode
    ON video_playback_state (provider, profile_id, title_id, episode_id);

CREATE TABLE video_watch_event (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    provider TEXT NOT NULL DEFAULT '',
    profile_id TEXT NOT NULL DEFAULT '',
    video_id TEXT NOT NULL,
    title_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    episode_id TEXT,
    started_at_ms INTEGER NOT NULL,
    ended_at_ms INTEGER NOT NULL,
    position_ms INTEGER NOT NULL CHECK (position_ms >= 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    completed INTEGER NOT NULL CHECK (completed IN (0,1)),
    CHECK ((provider = '' AND profile_id = '')
        OR (provider <> '' AND profile_id <> '')),
    CHECK (ended_at_ms >= started_at_ms),
    CHECK (duration_ms = 0 OR position_ms <= duration_ms)
) STRICT;

CREATE INDEX video_watch_event_recent
    ON video_watch_event (provider, profile_id, started_at_ms DESC);
CREATE INDEX video_watch_event_title
    ON video_watch_event (provider, profile_id, title_id, started_at_ms DESC);

CREATE TABLE video_collection (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('manual','smart')),
    created_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
    CHECK (trim(name) <> ''),
    CHECK (updated_at_ms >= created_at_ms)
) STRICT;

CREATE TABLE video_collection_item (
    collection_id TEXT NOT NULL REFERENCES video_collection(id) ON DELETE CASCADE,
    title_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    added_at_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (collection_id, title_id),
    UNIQUE (collection_id, position)
) STRICT;
```

`video_external_id.UNIQUE(scheme, kind, value)` не даёт двум произведениям
одного типа занять один внешний ID; числовые пространства TMDb/TVDB фильмов
и сериалов не смешиваются. Составной внешний ключ `(title_id, kind)` не даёт
записать внешний ID одного типа к произведению другого.
`video_item.UNIQUE(source_id, locator)` не даёт повторной индексации создать
второй файл. `video_source.dedup_key` не даёт повторно подключить тот же
корень или сервер. Профильная пара в ключе состояния и индексах истории
разделяет аккаунты; гость использует пустую пару.

История ограничивается 10 000 последними событиями на профиль; вытеснение
выполняется в той же транзакции, что и запись. Повторное сохранение одного
`Checkpoint` (закрытие окна и завершение приложения) не создаёт дубль:
событие идентифицируется профилем, файлом и временем начала сессии.
Состояния и история удаляются каскадно вместе с произведением. Удаление
источника не удаляет историю: строка `video_watch_event` не имеет внешнего
ключа на `video_item`.
Согласованность `video_item.title_id` с типом сезона/эпизода, а также
`episode_id` в состоянии и истории проверяет слой `Store` при записи;
SQL-ограничения не могут выразить это без триггеров. TIM-80 добавляет
Store-тесты на эти связи до регистрации миграции.

## Совместимость с существующими данными

- Чистое вычисление ключа возобновления — `video::file_resume_key`. Адаптер
  плеера читает длину, время изменения и канонический путь и передаёт их в
  домен. Байтовый порядок совпадает с прежним. Тест
  `resume_keys_stay_byte_compatible_with_the_existing_player` фиксирует это,
  а доменный модуль остаётся без ввода-вывода.
- `local_video_resume` остаётся без изменений. Старые позиции применяются к
  новому `Video` через тот же `resume_key`; перенос строк не требуется.
- TorrServer сохраняет собственный ключ из endpoint, infohash и индекса.
  Он попадает в `Video.resume_key` без изменения формата.
- TIM-96 при записи обновляет `video_playback_state`,
  `video_watch_event` и для гостя — существующую таблицу возобновления.
  Чтение позиции сначала использует `video_playback_state` в области профиля,
  а при отсутствии строки и только для гостя — `local_video_resume` по
  байтовому ключу файла.
- Музыкальные таблицы, очередь, история прослушивания и настройки не
  меняются. Новая миграция аддитивна и не перестраивает существующие
  таблицы.

## Программный интерфейс

```rust
pub struct Source { .. }
pub struct Movie { .. }
pub struct Series { .. }
pub struct Season { .. }
pub struct Episode { .. }
pub struct Video { .. }
pub struct Collection { .. }
pub struct PlaybackState { .. }
pub struct WatchHistory { .. }
pub enum TitleMatch { SameWork(MatchEvidence), Possible(u8), Ambiguous, Different(ConflictReason) }
pub enum EpisodeMatch { Same, Different, Ambiguous }
pub enum VideoRoute { Library(VideoSection), Movie(TitleId), Series(TitleId), Collection(CollectionId), Player(VideoId) }
pub fn compare_titles(left: &TitleKey<'_>, right: &TitleKey<'_>) -> TitleMatch;
pub fn compare_episodes(left: &EpisodeKey<'_>, right: &EpisodeKey<'_>) -> EpisodeMatch;
pub fn resolve_duplicates(keys: &[TitleKey<'_>]) -> DuplicateResolution;
pub fn progress(state: &PlaybackState, policy: &ProgressPolicy) -> Progress;
pub fn continue_watching(states: &[PlaybackState], policy: &ProgressPolicy) -> Vec<ContinueEntry>;
pub fn next_episode<'a>(series: &'a Series, current: &EpisodeId) -> Option<&'a Episode>;
pub fn file_resume_key(canonical: &Path, size: u64, modified_nanos: u128) -> ResumeKey;
```

`app2/src/video.rs` повторно экспортирует типы и функции; тесты лежат в
`app2/src/video/tests.rs`.

## Приёмка TIM-59

1. Модель содержит `Movie`, `Series`, `Season`, `Episode`, `Video`,
   `Collection`, `Source` с валидацией и стабильными ID.
2. Стабильные ID включают тип произведения и родителя: фильм и сериал с
   одним названием, одинаковые сезоны и эпизоды разных сериалов не collide.
3. Сопоставление не сливает фильм с сериалом, ремейк с оригиналом, разные
   эпизоды и произведения с конфликтом внешнего ID; слияние требует
   подтверждённого основания.
4. История просмотров и состояние воспроизведения представлены типами,
   ограничениями, профилем и детерминированной политикой.
5. «Продолжить» не дублирует эпизод из двух источников, не смешивает
   профили, исключает завершённое и сортируется по времени.
6. «Следующий эпизод» переходит между сезонами и не выбирает спецвыпуск
   вместо обычного эпизода.
7. Маршруты видео независимы от музыкальных и обратимы.
8. Ключ возобновления побайтово совместим с существующей таблицей.
9. `MIGRATIONS` не изменён; исполняемая схема миграции 67 проверена тестом.
10. `cargo xtask quality --docs --comments` и затронутые целевые тесты
    проходят.

## Приёмка TIM-96

1. Audio- и субтитровые дорожки перечислены и выбираются через `aid`/`sid`;
   внешние субтитры добавляются `sub-add`; главы читаются и открываются seek.
2. Завершение эпизода переходит к следующему по порядку сезона и номера,
   пишет `completed` и обнуляет позицию возобновления завершённого.
3. Полноэкранный режим выходит по `Esc`, сохраняет позицию и фокус, другие
   окна не затрагивает.
4. `hwdec` сообщает только подтверждённые `hwdec-current`/`hwdec-interop`
   после первого кадра; недоступное аппаратное декодирование отображается как
   программное.
5. Ambilight — визуальный эффект из цвета кадра, отключается и уважает
   `reduce_motion`.
6. Музыкальный тракт остановлен до открытия видео; второй клик не открывает
   второе окно и не запускает второй звук, закрытие освобождает выход.
7. `video_playback_state` получает реальные позицию, длительность, дорожки и
   завершение в области активного профиля; `video_watch_event` получает
   историю; «Продолжить» и повторное открытие после перезапуска работают, а
   `local_video_resume` остаётся совместимым fallback.
8. Fixtures генерируются локально и не коммитятся; тесты дорожек, субтитров,
   глав, seek, resume и следующего эпизода проходят на bundled libmpv.
9. Воспроизведение остаётся в отдельном потоке, UI-поток не блокируется.

## NOT VERIFIED

- Видимое нативное окно, системный fullscreen и DPI 150% для раздела
  «Видео» — TIM-95/TIM-121; hidden capture проверяет сетку, постер и подпись
  на 96 DPI. Кадры «Продолжить» и «История» с реальной записью плеера не
  сняты; чтение обоих экранов проверено интеграционными тестами хранилища.
- Видеоиндикатор «просмотрено» на карточке произведения не отрисовывается:
  `completed` уже приходит из состояния, экран эпизодов — отдельная задача.
- Аппаратное декодирование подтверждено только отчётом libmpv на Windows x64;
  включение на GPU, Linux и macOS, а также стоимость скачивания кадров не
  измерены.
- Ambilight не снят на кадрах: проверены вычисление среднего цвета и
  отключение при `reduce_motion()`.
- TorrServer-поток не проверялся на дорожках, главах и внешних субтитрах;
  проверки выполнены на локальном Matroska.
- Сетевые постеры, внешние TMDb/TVDB-метаданные и их кэш не запрашиваются;
  локальный постер — единственный источник изображения до решения по TIM-81.
- Фактические Jellyfin-видео DTO, `PlaybackInfo` и поток — TIM-81.
- TorrServer-каталог и управление раздачами — TIM-81.
- Обход 10 000 синтетических файлов измерен. Декодирование, чтение постеров
  и повторный скан с наполненной историей в этот замер не входят.
- Внешние TMDb/TVDB условия и коммерческая применимость —
  `OWNER_REVIEW_REQUIRED`, решение владельца.

## Проверки реализации

- `video::tests::local_folder_scan_upserts_incrementally_into_video_tables`
  проверяет инкрементальную индексацию, «Продолжить» и удаление файла.
- `cargo test --locked --features capture,embedded-dxbc --lib local_video_catalog_ten_thousand_files -- --ignored --nocapture`
  измеряет дисковый обход, разбор имён и запись в SQLite. На `1377049f`
  (Windows 11, Ryzen 7 9700X, debug) первый скан занял 3,25 с обхода и
  907 мс записи; повторный — 3,18 с и 58 мс, 10 000 прежних записей
  остались неизменными. Файлы-заглушки не проигрываются.
- `video::tests::local_name_parsing_uses_folder_fallback_without_inventing_metadata`
  проверяет production-форму стема: `S01E01` и `01` в служебной папке дают
  «Без названия», а не исходный стем или число; год и сезон не выдумываются.
- `video::tests::folder_scan_discovers_local_posters_and_caches_them_by_content`
  проверяет поиск постера вверх по папкам, кэш по содержимому и очистку только
  hash-имён.
- `video::tests::oversized_or_non_image_posters_are_not_cached` проверяет
  лимит 8 MiB, сигнатуру формата, несовпадение расширения и успешный JPEG.
- `video::tests::poster_symlinks_are_not_followed` проверяет, что симлинк
  не становится постером.
- `storage::video_library::tests::catalog_survives_move_delete_and_reopen_with_progress`
  проверяет реальные временные каталоги: перенос, удаление, перенос позиции,
  повторное открытие профиля.
- `storage::video_library::tests::progress_moves_only_to_a_single_available_copy`
  проверяет отказ от переноса при двух доступных копиях;
  `progress_conflict_keeps_the_existing_target_state_and_the_old_row` — что
  конфликт состояний не теряет старую строку.
- `storage::video_library::tests::poster_added_after_the_first_scan_is_synced_and_replaced`
  проверяет добавление и замену постера у неизменённого файла и выживание
  после `prune_posters`.
- `storage::video_library::tests::changed_title_derivation_updates_state_and_history_links`
  проверяет синхронизацию `title_id`/`episode_id` в состоянии и истории и
  корректное чтение «Продолжить».
- `storage::video_library::tests::unavailable_source_marks_items_unreachable_and_recovers`
  проверяет недоступный корень, сохранение каталога и восстановление;
  `history_survives_an_unreachable_empty_source` — пустой источник и историю.
- `storage::video_library::tests::local_poster_cache_is_resolved_after_reopen_and_original_removal`
  проверяет переносимый ключ постера и переживание удаления оригинала;
  `poster_cache_is_isolated_between_profiles` — два профиля;
  `poster_keys_reject_traversal` — отказ ключа `../../secret`.
- `storage::video_library::tests::watch_history_is_profile_scoped_and_ordered`
  проверяет разделение профилей и порядок истории;
  `history_is_limited_to_the_newest_two_hundred_events` — предел 200.
- `ui::video::library::tests::compact_cards_fit_the_scroll_viewport_without_clipping`
  проверяет расчёт карточки для высот 140–299 DIP, включая запас под
  `caption.bottom`; `source_reachability_uses_the_local_filesystem` — видимость
  недоступного локального корня.
- `--video-library <каталог> seeded` проверяет кадры `1440×900` и `800×400`
  с настоящим `poster.png`: карточки `2:3` целиком по постеру и подписи.

## Передача и открытые вопросы

- Слот 67 подтверждён и зарегистрирован. Локальный срез TIM-80/TIM-95/TIM-110
  реализован: инкрементальная индексация, локальные метаданные и постеры,
  экраны, «Продолжить», история, недоступный источник и компактная сетка.
- TIM-81: согласовать владение аудиовыходом и общий playback-контракт с
  Advanced Audio Engine Lead; не создавать второй медиадвижок.
- TIM-96 завершён: дорожки, субтитры, главы, fullscreen, `hwdec` и Ambilight
  расширяют существующий libmpv worker, а не новый плеер. Плеер пишет
  `video_playback_state` и `video_watch_event`; экраны «Продолжить» и
  «История» уже читают эти таблицы. Остаток — визуальная приёмка Ambilight,
  индикатор «просмотрено» на карточке и аппаратные проверки `hwdec` вне
  Windows x64.
