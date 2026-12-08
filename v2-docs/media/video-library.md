---
id: media.video-library
status: proposed
type: architecture
sources:
  - app2/src/video.rs
  - app2/src/video/model.rs
  - app2/src/video/identity.rs
  - app2/src/video/progress.rs
  - app2/src/video/navigation.rs
  - app2/src/video/schema.rs
  - app2/src/video/tests.rs
  - app2/src/playback/video.rs
  - app2/src/playback/video/source.rs
  - app2/src/playback/mpv.rs
  - app2/src/playback/mpv/video.rs
  - app2/src/storage/video_resume.rs
  - app2/src/storage/video_playback.rs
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
  - gui.future-surfaces-ux
---

# Видеомедиатека: модель и контракты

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
- Профиль — `(provider, profile_id)` или отсутствие профиля для гостя и
  локальных данных. Профиль входит в ключ истории и состояния.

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

Вкладки: `Обзор`, `Фильмы`, `Сериалы`, `Продолжить`, `Папки`.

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

## Локальная папка и экраны (TIM-80, TIM-95)

Реализованный вертикальный срез:

- `app2/src/video/scan.rs` обходит локальную папку рекурсивно, пропускает
  скрытые записи и симлинки, принимает расширения `mkv`, `mp4`, `m4v`, `avi`,
  `mov`, `webm`, `wmv`, `ts`, `m2ts`, `flv`. Имя без расширения разбирается в
  фильм или сериал по маркерам `S01E02` и `1x02`; год `1870..=2200`
  отделяется, типовые теги релиза (`1080p`, `web-dl`, `x265` и подобные)
  отбрасываются. Остаток после маркера становится названием эпизода, иначе
  используется локализованная подпись «Эпизод N». Пустое название заменяется
  исходным именем файла, чтобы строка проходила `CHECK (trim(name) <> '')`.
- `app2/src/storage/video_library.rs` пишет только в существующие таблицы
  `video_*`: источник по `dedup_key`, произведение, сезон и эпизод по
  стабильным ID, файл по `(source_id, locator)`. Инкрементальная повторная
  индексация сравнивает `size_bytes` и `modified_at_ms`: неизменённые файлы не
  перезаписываются, изменённые обновляются, исчезнувшие помечаются
  `availability='missing'` и исчезают из выдачи без удаления истории.
  `indexed_at_ms` источника обновляется в той же транзакции.
- «Продолжить» читается из `video_playback_state` текущего профиля (гость —
  пустые `provider`/`profile_id`). Дубликаты пары `(title, episode)`
  схлопываются по свежести, завершённое и позиция у конца исключаются. Запись
  состояния остаётся за TIM-96.
- Экраны живут в существующей оболочке: раздел `Видео` в левой колонке
  (`Page::Video`, оболочный маршрут `video`), вкладки
  `Обзор/Фильмы/Сериалы/Продолжить/Папки`, сетка карточек с постером 2:3,
  карточка фильма и сериала с сезонами и эпизодами, подключение папки и
  повторная индексация. Внутренняя навигация использует `VideoRoute`
  (`video/library/{section}`, `video/movie/{id}`, `video/series/{id}`) и не
  входит в музыкальные `Route`.
- Постер отображается из `poster_uri`, только если это http-ссылка. Локальные
  файлы постеров пока не индексируются, поэтому показывается буквенная
  заглушка; TMDb-метаданные не запрашиваются.

### Визуальная приёмка сетки и экранов

Сценарий `--video-library <каталог кадров> seeded|empty` в
`app2/examples/capture_window/video_library.rs` снимает раздел «Видео» на
1440×900 и 800×400 и пишет `video.json` рядом с кадрами. Профиль наполняется до
старта окна: `seed_video_folder_capture` индексирует временную папку с
`Дорога домой 2019.mkv` и `Северный ветер S01E01 Первый снег.mkv` через тот же
`scan_folder` и `apply_video_scan`, что и кнопка «Добавить папку».

Кадры `video-overview`, `video-overview-scrolled`, `video-movies`,
`video-folders`, `video-movie`, `video-series` проверяются численно: постер
на `96` DPI занимает `148×222` пикселя (отношение ширины к высоте `0.667`,
допуск `0.02`), ширина карточки `150` DIP, под постером не меньше 20 пикселей
подписи, левая и правая границы внутри области содержимого, обе карточки
объявлены в дереве доступности. На 800×400 область прокрутки ниже постера
(`~160` DIP), поэтому постер проверяется по ширине и горизонтальным границам, а
вертикаль считается обрезкой прокруткой.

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

### Дорожки, субтитры и главы

- `track-list` читается после загрузки файла и после смены дорожки:
  `id`, `type`, `title`, `lang`, `codec`, `selected`, `external`, `default`,
  `albumart` отбрасывается. Дорожки перечисляются типами `TrackInfo` и
  `TrackKind`, а не строками интерфейса.
- Выбор дорожки — `aid`/`sid` со значением `no` для отключения; выбранные
  дорожки сохраняются в `video_playback_state` и восстанавливаются после
  повторного открытия и перезапуска. Неизвестный сохранённый ID не роняет
  плеер: он пропускается, применяется дорожка по умолчанию.
- Внешние субтитры добавляются `sub-add <путь> select`. Демонстрационный
  whitelist lavf расширен текстовыми демуксерами (`srt`, `ass`, `webvtt`,
  `microdvd`, `mpl2`, `stv`-семейство), иначе libmpv отклонял `sub-add`
  (`MPV_ERROR_COMMAND`). Ошибка добавления показывается в статусе и не
  останавливает воспроизведение.
- Главы читаются из `chapter-list` и показываются кнопками; переход выполняет
  подтверждённый seek на время главы через тот же `SeekPhase`, что и обычный
  seek. Заголовки глав необязательны.

### Аппаратное декодирование

`hwdec=auto-safe` запрашивается при открытии локального и сетевого видео.
Отчёт строится только по фактическим свойствам libmpv: `hwdec-current`
(имя декодера), `hwdec-active` и `hwdec-interop`. `HardwareDecode::Pending`
означает «ещё не загружено», `Unavailable` — «аппаратное не включилось,
работает программное декодирование», `Active` — подтверждённый декодер.
Настройка `auto-safe` не выдаётся за аппаратное измерение: если libmpv
сообщает `no`, интерфейс пишет «Программное декодирование».

### Следующий эпизод, позиция и «Продолжить»

- При `eof-reached`/`End` worker ищет следующий эпизод по возрастанию сезона и
  номера (`video_item`, `video_episode`, `video_season`), пропускает
  недоступные файлы и не выбирает спецвыпуск сезона 0 вместо обычного
  следующего. Найденный файл загружается в тот же libmpv без закрытия окна.
- Перед переключением завершённый эпизод сохраняется: `local_video_resume`
  получает позицию `0`, а `video_playback_state` — фактическую позицию,
  `completed = 1` и выбранные дорожки. Новый эпизод открывается со своей
  сохранённой позиции.
- `Checkpoint` пишется в обе таблицы: `local_video_resume` остаётся совместимой
  с прежним плеером, `video_playback_state` наполняет «Продолжить» реальными
  `position_ms` и `duration_ms`. Завершённое состояние исключается из
  «Продолжить» и остаётся в истории и карточке произведения.
- Область профиля — гость (`provider = ''`, `profile_id = ''`), потому что
  локальные папки индексируются без профиля. Видео без записи в каталоге
  (открытое из проводника) сохраняет только `local_video_resume`.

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
  недоступных файлов, запись и чтение позиции, дорожек и завершения, запрет
  недопустимой области и слишком длинного идентификатора дорожки.
- `playback::video` — подтверждение seek, отчёт `HardwareDecode`, запись
  `Checkpoint` в обе таблицы, исключение завершённого из «Продолжить».
- Игнорируемые нативные тесты требуют bundled libmpv и `ffmpeg`:
  `bundled_mpv_lists_tracks_chapters_and_adds_external_subtitles` и
  `bundled_mpv_advances_to_the_next_episode_and_records_completion`.
  Fixtures генерируются во временном каталоге (`testsrc2`, две audio-дорожки,
  `srt`, две главы) и не коммитятся.
- Реальный прогон Windows x64, libmpv `v0.42.0-169-gb7339522c`:
  Matroska/FFV1 с двумя audio-дорожками, встроенными `subrip`-субтитрами и
  двумя главами — 2 audio, 1 встроенная субтитровая дорожка, внешний `srt`
  добавлен и выбран, seek по главе подтверждён на `2000 мс`; сериал из двух
  эпизодов — восстановление с `3000 мс`, автопереход на второй эпизод,
  `completed = 1` и `position = 0` у завершённого. `hwdec` на этой машине
  честно отчитался как `Unavailable` (программное декодирование).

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
выполняется в той же транзакции, что и запись. Состояния и история удаляются
каскадно вместе с произведением. Удаление источника не удаляет историю:
строка `video_watch_event` не имеет внешнего ключа на `video_item`.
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
- TIM-96 при записи обновляет и `video_playback_state`, и существующую
  таблицу возобновления. Чтение позиции сначала использует
  `local_video_resume` (байтовый ключ файла), а `video_playback_state`
  наполняет «Продолжить», хранит выбранные дорожки и завершение.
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
4. `hwdec` сообщает только подтверждённые `hwdec-current`/`hwdec-active`;
   недоступное аппаратное декодирование отображается как программное.
5. Ambilight — визуальный эффект из цвета кадра, отключается и уважает
   `reduce_motion`.
6. Музыкальный тракт остановлен до открытия видео; параллельного звука нет.
7. `video_playback_state` получает реальные позицию, длительность, дорожки и
   завершение; «Продолжить» и повторное открытие после перезапуска работают.
8. Fixtures генерируются локально и не коммитятся; тесты дорожек, субтитров,
   глав, seek, resume и следующего эпизода проходят на bundled libmpv.
9. Воспроизведение остаётся в отдельном потоке, UI-поток не блокируется.

## NOT VERIFIED

- Нативная приёмка окна, постера и карточки — TIM-95/TIM-121. Кадры
  «Продолжить» с реальной записью плеера не сняты.
- Видеоиндикатор «просмотрено» на карточке произведения не отрисовывается:
  `completed` уже приходит из состояния, но экран эпизодов принадлежит
  параллельному направлению.
- Аппаратное декодирование подтверждено только отчётом libmpv на Windows x64;
  включение на GPU, Linux и macOS, а также стоимость скачивания кадров не
  измерены.
- Ambilight не снят на кадрах: проверены вычисление среднего цвета и
  отключение при `reduce_motion()`.
- TorrServer-поток не проверялся на дорожках, главах и внешних субтитрах;
  проверки выполнены на локальном Matroska.
- Локальные файлы постеров (`poster.jpg` рядом с видео) не индексируются.
- Фактические Jellyfin-видео DTO, `PlaybackInfo` и поток — TIM-81.
- TorrServer-каталог и управление раздачами — TIM-81.
- Стоимость probe 10 000 файлов — TIM-80.
- Внешние TMDb/TVDB условия и коммерческая применимость —
  `OWNER_REVIEW_REQUIRED`, решение владельца.

## Передача и открытые вопросы

- Слот 67 подтверждён и зарегистрирован; TIM-80 больше не заблокирован
  реестром миграций и начинает с реального индексирования папок.
- TIM-80: при регистрации миграции добавить `video::MIGRATION` в конец
  `MIGRATIONS`, не менять применённые записи и обновить
  [базу данных](../persistence/database.md#резервирование-миграций).
- TIM-81: согласовать владение аудиовыходом и общий playback-контракт с
  Advanced Audio Engine Lead; не создавать второй медиадвижок.
- TIM-96 завершён: дорожки, субтитры, главы, fullscreen, `hwdec` и Ambilight
  расширяют существующий libmpv worker, а не новый плеер. Остаток — визуальная
  приёмка Ambilight, индикатор «просмотрено» на карточке и аппаратные
  проверки `hwdec` вне Windows x64.
