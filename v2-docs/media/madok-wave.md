---
id: media.madok-wave
status: proposed
type: architecture
sources:
  - app2/src/music/recommendations.rs
  - app2/src/music/recommendations/wave.rs
  - app2/src/music/recommendations/ranking.rs
  - app2/src/music/recommendations/antislop.rs
  - app2/src/music/station/recommendations.rs
  - app2/src/model/playlist.rs
  - app2/src/storage.rs
  - app2/src/storage/history.rs
  - app2/src/storage/listening_stats.rs
  - app2/src/storage/recommendations.rs
  - app2/src/storage/playlists.rs
  - app2/src/storage/playlists/imports/cache.rs
  - app2/src/runtime.rs
  - app2/src/ui/home/mix.rs
  - experiments/audio-analysis-read-contract/knn_proof.rs
depends_on:
  - media.recommendations
  - media.local-library
  - persistence.database
used_by: []
related:
  - media.listening-history
---

# Madok.Media: анализаторы и алгоритм волны

Исследование TIM-43. Фиксирует проверенные факты, переносимые идеи и решение
для локальной волны Mediadeka. Код Madok.Media не копируется: лицензия в
репозитории не указана, правовой статус — `OWNER_REVIEW_REQUIRED`.

## Изученная ревизия

Репозиторий `https://github.com/dok2d/Madok.Media`, ветка `master`.
Изучен commit `4b9b4c6cff233a975acb2e3c0ae277efa025fff2` (2026-12-02, последний
на 2026-12-06). Тегов нет. GitHub API отдаёт `license: null`, файла `LICENSE` в
дереве нет — код под режимом «все права защищены».

| Путь в Madok.Media | Что содержит |
| --- | --- |
| `docs/wave.md` | описание выбора трека, веса, исключения, режимы без ML |
| `internal/catalog/wave.go` | пулы кандидатов, `scoreMood`/`scoreSeeded`, розыгрыш |
| `internal/catalog/taste.go` | профиль вкуса, окна 90/180 дней, скипы 21 день |
| `internal/catalog/similarity.go` | in-memory cosine KNN, дубли записей, TTL 10 мин |
| `internal/metadata/bpm.go` | `aubiotrack` + `ffmpeg`, медиана межбитовых интервалов |
| `internal/metadata/essentia.go` | `streaming_extractor_music`, дескрипторы |
| `internal/metadata/mlembed.go` | bounded workers, внешний анализатор, JSON-контракт |
| `tools/madok-ml-analyze` | MusiCNN 200-d, mean-pooled, L2-норма, теги MSD-50 |
| `migrations/000035_wave_context.up.sql` | контекст `wave` в событиях прослушивания |
| `migrations/000054_track_audio_descriptors.up.sql` | аудиодескрипторы и `descriptors_analyzed_at` в `tracks` |
| `migrations/000055_track_embeddings.up.sql` | `track_embeddings`, `ml_tags`, `ml_analyzed_at` |
| `migrations/000009_listening_events.up.sql` | `played_seconds`, `completed`, `context_type` |
| `docs/config.md`, `README.md` | стоимость анализа и лицензии компонентов |

Madok использует PostgreSQL, UUID, партиционирование и Docker. Эти элементы не
переносятся.

## Проверенное состояние Mediadeka

Схема использует append-only `MIGRATIONS` в `app2/src/storage.rs` и версию
в `PRAGMA user_version`. По [реестру миграций](../persistence/database.md#резервирование-миграций)
версия 72 занята умными плейлистами. Для аудиоанализа предложена версия 77.
SQLite `rusqlite`
bundled, WAL, `STRICT`-таблицы,
транзакции `Immediate`, без ORM и без `sqlite-vec`.

- «Моя волна» Mediadeka — станция провайдера, а не локальный алгоритм:
  `app2/src/music/station/recommendations.rs` содержит `MY_WAVE` и rotor
  Яндекс Музыки. Локального KNN, профиля вкуса и анализаторов нет.
- Кандидаты микса собираются параллельно по провайдерам через `thread::scope` и
  `assemble_with`, затем чередуются (`app2/src/music/recommendations.rs`).
- Ранжирование бинарное: лайк/прослушано, реакция `more`/`hide`, нормализованный
  исполнитель; `MIX_LENGTH = 20`; детерминированная сортировка без весов,
  розыгрыша, recency и усталости (`app2/src/music/recommendations/ranking.rs`).
  Уже сыгранное отсекается только переданной очередью, не окном 12 часов.
- Обратная связь хранится в `recommendation_reaction` (`more`/`hide`, подписи
  трека и исполнителя, представление `visible_hidden_recommendation`) —
  `app2/src/storage/recommendations.rs`. Отдельного события «скип» нет.
- `listening_history` хранит `started`, ключ плейлиста и JSON трека, лимит 1000
  новых строк (`app2/src/storage/history.rs`). Доля прослушивания не хранится.
  `listening_stats_day.listened_ms` живёт отдельно по `play_id` и напрямую не
  связывается со строкой истории (`app2/src/storage/listening_stats.rs`).
- Локальная медиатека не содержит жанра, года и BPM:
  `local_playlist_track` и `local_tag_cache` хранят только путь, title, artist,
  album, duration (`app2/src/storage/playlists.rs`,
  `app2/src/storage/playlists/imports/cache.rs`); `PlaylistTrack` не имеет этих
  полей (`app2/src/model/playlist.rs`).
- Исполнители: `runtime::database()` — 1 поток, очередь 64; `runtime::disk()` —
  1 поток, очередь 32; `runtime::compute()` — 1–4 потока; долгие подсистемы
  имеют собственные потоки (`app2/src/runtime.rs`, `v2-docs/runtime/executors.md`).
- «Антислоп» уже ограничивает фоновую работу: 48 проверок на партию, 2
  одновременных запроса, бюджет 2 с, кэш 1024 на 30 минут
  (`app2/src/music/recommendations/antislop.rs`).

## Идеи Madok.Media

### Переносить

| Идея | Источник | Адаптация для Mediadeka |
| --- | --- | --- |
| Взвешенный профиль вкуса | `taste.go` | Завершено `+3`, частичное `+1`, скип волны `−1,5`, избранное `+2`, плейлист `2·√(10/n)` с полом `0,2`, дизлайк отдельным штрафом. Окно 180 дней, старше 90 — вдвое меньше; `ln(1+x)` и нормализация на максимум пользователя. |
| Bounded-пулы вместо полного скана | `wave.go` | `exploit` — случайные треки 60 сильных артистов в BPM-окне; `genre` — 4 жанра × 400; `cold` — 400 случайных; `explore` — только при эмбеддингах. Все выборки с `LIMIT` и индексом. |
| Лестница исключений | `wave.go`, `taste.go` | Текущая сессия, предыдущий трек, прослушанное за 12 ч (fallback 15 мин), скипы 21 день, скрытия, раскрытие на копии записи. |
| Скоринг и взвешенный розыгрыш | `wave.go` | Аффинити артиста ×3, жанра ×2, декады ×0,6; новизна `+0,6`; избранное `+0,35`; дизлайк `−1,5`; BPM/тональность; усталость; джиттер `0,5`. Топ-12, вес `0,72^ранг`, доля explore `0,35`, после скипа `0,5`, после полного прослушивания `0,3`. |
| Усталость и recency | `wave.go`, `taste.go` | Артист в последних 5 — `−2`; `−1,2·ln(1+n)` за n треков артиста в сессии; `−0,3` за повтор жанра в 5 последних. |
| Связность переходов | `wave.go` | Гладкость BPM, совместимость тональностей (та же, параллельная, квинта), удержание жанра и смена артиста. |
| Bounded analyzer worker | `mlembed.go`, `essentia.go`, `bpm.go` | Канал задач и N воркеров (по умолчанию 1), singleton-запуск, отметка попытки при ошибке, пропуск не-музыки, отмена по контексту, отсутствие бинаря — no-op. |
| Индекс в памяти с TTL | `similarity.go` | Перечитывание не чаще 10 мин, проверка `COUNT/MAX`, `TryLock` с выдачей старого индекса, проверка размерности, плоский `f32`. Без pgvector. |
| Cold start без ML | `wave.go`, `docs/wave.md` | `genre`/`cold`-пулы, окраска настроением; без истории — случайная выборка с антиповтором. |
| Причина выбора для отладки | `wave.go` | Поле `reason`: `explore`, `exploit`, `genre`, `cold`, `seed-*`. |

### Не переносить

| Элемент | Причина |
| --- | --- |
| MusiCNN 200-d и TensorFlow-анализатор | Модели MTG заявлены как CC BY-NC-SA 4.0; ~2 ГБ RAM, 5–15 с/трек, Python/TensorFlow-сайдкар. Технически тяжёлый и не входит в Stage 0; права — `OWNER_REVIEW_REQUIRED`. |
| Essentia `streaming_extractor_music` | Заявлено AGPLv3; даже вызов отдельным процессом требует внешнего бинаря и решения владельца по правам. Технически не входит в Stage 0. |
| `aubio`/`ffmpeg` как обязательные сайдкары | Mediadeka не вызывает ffmpeg; добавление внешних бинарников требует отдельного технического и продуктового решения. |
| PostgreSQL, UUID, партиции, pgvector, Docker | Архитектура Madok; Mediadeka — одиночный SQLite-профиль. |
| `ORDER BY random()` по всей таблице | Линейный скан на каждый выбор; нужен индекс/предвыборка. |
| Deezer/Last.fm похожие артисты | Внешние зависимости и лимиты; не нужны для первого этапа. |
| Админ-эндпоинты, HTTP-контракты, Go-код | Нет переносимого слоя; идеи реализуются заново на Rust. |
| Копирование весов и комментариев дословно | Лицензия не указана; перенос метода выполняется как самостоятельная реализация с собственными константами и тестами. Вопрос копирования — `OWNER_REVIEW_REQUIRED`. |

## Права и происхождение

- У Madok.Media не указана `LICENSE`. Копирование кода, комментариев и текстов
  не выполняется; перенос идеи оформляется как самостоятельная реализация.
  Допустимость копирования — `OWNER_REVIEW_REQUIRED`.
- Заявленные `essentia` AGPLv3 и `msd-musicnn-1`/MSD-50 CC BY-NC-SA 4.0 — это
  непроверенные upstream-факты. Правовой статус и допустимость поставки
  определяет владелец; агенты не выносят юридический вердикт.
- `AutoEq` заявлен как MIT, к волне отношения не имеет.
- Числовые веса и пороги — параметры метода, а не охраняемый текст; перед
  релизом владелец фиксирует происхождение и допустимость.
- Риск смешения: самостоятельная реализация не должна включать таблицы весов
  и комментарии Madok дословно.

## Предлагаемая модель SQLite

В БД профиля каждый результат привязан к точному каноническому пути
индексированного оригинала. Путь сравнивается побайтово, без приведения
регистра. Версия входа учитывает длину, время изменения и SHA-256 байтов.
Время хранится как каноничная десятичная строка знакового числа наносекунд
UTC, чтобы не сужать `i128`. Код чтения проверяет диапазон и формат.
В каждой таблице сохраняется последнее состояние для пути. Обновление
допускается только после сверки версии, профиля, поколения задания и отмены.
Отсутствие точного совпадения означает `Unknown`. Идентификаторы площадок
не принимаются вместо пути. Этот SQL служит проверяемым проектом для TIM-75,
его нет в реестре применённых миграций.

```sql
CREATE TABLE track_audio (
    track_key         BLOB PRIMARY KEY CHECK (length(track_key) > 0),
    file_bytes        INTEGER NOT NULL CHECK (file_bytes > 0),
    file_modified_ns  TEXT NOT NULL CHECK (length(file_modified_ns) > 0),
    input_sha256      BLOB NOT NULL CHECK (length(input_sha256) = 32),
    descriptor_version INTEGER NOT NULL CHECK (descriptor_version > 0),
    window_policy     INTEGER NOT NULL CHECK (window_policy > 0),
    coverage          TEXT NOT NULL CHECK (coverage IN ('excerpt', 'whole')),
    measured_seconds  INTEGER NOT NULL CHECK (measured_seconds BETWEEN 1 AND 30),
    bpm               REAL CHECK (bpm IS NULL OR bpm > 0),
    bpm_confidence    REAL CHECK (bpm_confidence BETWEEN 0 AND 1),
    music_key         INTEGER CHECK (music_key BETWEEN 0 AND 11),
    music_scale       TEXT CHECK (music_scale IN ('major', 'minor')),
    key_confidence    REAL CHECK (key_confidence BETWEEN 0 AND 1),
    danceability      REAL,
    danceability_confidence REAL CHECK (danceability_confidence BETWEEN 0 AND 1),
    energy            REAL,
    energy_confidence REAL CHECK (energy_confidence BETWEEN 0 AND 1),
    loudness_lufs     REAL CHECK (coverage = 'whole' OR loudness_lufs IS NULL),
    loudness_confidence REAL CHECK (loudness_confidence BETWEEN 0 AND 1),
    analyzer          TEXT NOT NULL CHECK (length(analyzer) > 0),
    analyzer_version  INTEGER NOT NULL CHECK (analyzer_version > 0),
    analyzed_at_ms    INTEGER NOT NULL CHECK (analyzed_at_ms >= 0),
    CHECK ((bpm IS NULL) = (bpm_confidence IS NULL)),
    CHECK ((music_key IS NULL) = (music_scale IS NULL)),
    CHECK ((music_key IS NULL) = (key_confidence IS NULL)),
    CHECK ((danceability IS NULL) = (danceability_confidence IS NULL)),
    CHECK ((energy IS NULL) = (energy_confidence IS NULL)),
    CHECK ((loudness_lufs IS NULL) = (loudness_confidence IS NULL)),
    CHECK (coalesce(bpm, music_key, danceability, energy, loudness_lufs) IS NOT NULL)
) STRICT;

CREATE TABLE track_embedding (
    track_key      BLOB PRIMARY KEY CHECK (length(track_key) > 0),
    file_bytes     INTEGER NOT NULL CHECK (file_bytes > 0),
    file_modified_ns TEXT NOT NULL CHECK (length(file_modified_ns) > 0),
    input_sha256   BLOB NOT NULL CHECK (length(input_sha256) = 32),
    window_policy  INTEGER NOT NULL CHECK (window_policy > 0),
    model          TEXT NOT NULL CHECK (length(model) > 0),
    model_version  TEXT NOT NULL CHECK (length(model_version) > 0),
    weights_sha256 BLOB NOT NULL CHECK (length(weights_sha256) = 32),
    dim            INTEGER NOT NULL CHECK (dim BETWEEN 1 AND 4096),
    vector         BLOB NOT NULL CHECK (length(vector) = dim * 4),
    created_at_ms  INTEGER NOT NULL CHECK (created_at_ms >= 0)
) STRICT;

CREATE TABLE track_analysis_attempt (
    track_key          BLOB NOT NULL CHECK (length(track_key) > 0),
    file_bytes         INTEGER NOT NULL CHECK (file_bytes > 0),
    file_modified_ns   TEXT NOT NULL CHECK (length(file_modified_ns) > 0),
    input_sha256       BLOB NOT NULL CHECK (length(input_sha256) = 32),
    stage              TEXT NOT NULL CHECK (stage IN ('basic', 'descriptors', 'embedding')),
    version_sha256     BLOB NOT NULL CHECK (length(version_sha256) = 32),
    attempts           INTEGER NOT NULL CHECK (attempts > 0),
    last_attempt_at_ms INTEGER NOT NULL CHECK (last_attempt_at_ms >= 0),
    PRIMARY KEY (track_key, stage)
) STRICT;

CREATE TABLE recommendation_event (
    ordinal     INTEGER PRIMARY KEY AUTOINCREMENT,
    identity    TEXT NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('complete', 'partial', 'skip', 'more', 'hide')),
    context     TEXT NOT NULL CHECK (context IN ('wave', 'mix', 'radio', 'manual')),
    at_ms       INTEGER NOT NULL CHECK (at_ms >= 0)
) STRICT;
CREATE INDEX recommendation_event_recent ON recommendation_event (at_ms DESC);
CREATE INDEX recommendation_event_identity ON recommendation_event (identity, at_ms DESC);

```

Правила:

- Фактический охват един для полей одного результата. `whole` требует
  подтверждения конца записи. Достижение лимита окна само по себе даёт
  только `excerpt`. У каждого значения собственная оценка уверенности.
  До записи и после чтения отбрасываются нечисловые, бесконечные и
  недопустимые значения. Если нет достоверного охвата или не осталось
  измерений, возвращается `Unknown`. Пустой результат не сохраняется.
- Путь кодируется без потерь в пределах платформы (байты Unix или UTF-16LE
  Windows). При переносе профиля между платформами путь проверяется заново.
  Пакетная выборка исключает только результат с совпадающими входом и
  версией измерения. При смене версии счётчик попыток начинается заново.
  `version_sha256` идентифицирует параметры этапа по SHA-256 канонической
  последовательности полей с префиксами длины. Для DSP это анализатор,
  версия реализации, форма дескрипторов и политика окна. Для ML это модель,
  версия, SHA-256 весов, размерность и политика окна. Идентификатор версии
  ML меняется также при смене препроцессинга, агрегации или нормализации.
- `track_embedding.vector` — `f32` little-endian, L2-норма при записи. При
  чтении проверяются профиль, модель, её версия, размерность и длина BLOB;
  ни одно совпадение только по размерности не доказывает совместимость.
  Вектор не индексируется SQLite: первый кандидат — KNN в памяти.
- `recommendation_event.identity` — JSON `LikeIdentity`. Таблица хранит окно
  180 дней с лимитом (предлагается 20 000 строк) и чистится на исполнителе БД.
  Это дополнение к `recommendation_reaction`, а не замена: реакция остаётся
  последним явным действием, а событие даёт recency и усталость.
- Для выдачи TIM-82 исключать исходную строку и копии с существующим
  подтверждённым ключом содержимого. Совпадение названия, исполнителя или
  косинус даже `1.0` не заменяют подтверждение и не создают объединение
  или новую таблицу идентичности. Две записи без ключа не считаются копиями.
- Миграция не переписывает существующие таблицы и не заполняет историю.

## Офлайн-проверка индекса TIM-82

**Proposed, не реализация.** Текущий DDL выше описывает ранний проект,
не подтверждённый ключ хранения для TIM-82. До регистрации номер и формат
хранилища согласуются с TIM-56/75; активная версия модели и допустимые веса
зависят от TIM-77/164. Без совместимого снимка не выдавать акустических причин.

В Rust-фикстуре изолирована одна партиция `(profile, model, version, dim)`:
отбрасываются другой раздел, неверная длина BLOB, нулевой, `NaN` и бесконечный
векторы. При чтении вектор нормализуется, скалярное произведение сравнивается
как cosine; top-k держит ограниченную кучу, при равном score меньший ID идёт
первым. Строки с одинаковыми векторами остаются отдельными, если одинаковое
содержимое не было подтверждено независимо. При отмене не возвращается
частичный результат. Два `Arc` доказывают, что замена активного снимка не
меняет уже полученный снимок читателя; это не многопоточная публикация и не
реализация восстановления или удаления в SQLite.

```sh
rustc --edition 2024 --test -D warnings -O experiments/audio-analysis-read-contract/knn_proof.rs -o /tmp/mediadeka-knn-proof
/tmp/mediadeka-knn-proof
/tmp/mediadeka-knn-proof --ignored --nocapture
```

### Контролируемый замер TIM-118

Linux x86-64, гостевой AMD EPYC 9V74, процесс с доступом к CPU 0–8,
Rust 1.100.0 с `-O`; нагрузка однониточная, без pinning. Одна и та же
синтетическая последовательность (seed 17), размерность 64, top-20. Меньший
набор — префикс большего. Два раунда в обратном порядке (10k→50k, 50k→10k),
10 прогревочных и 100 запросов после построения в каждой серии. Перцентили
nearest rank по каждой сотне; P99 здесь определяется одним из самых
медленных запросов и не считается стабильной хвостовой оценкой.

| Строки | N за серию (всего) | P50, мс | P95, мс | P99, мс | Построение, мс | Вектора / строки / вместимость, байт |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| 10 000 | 100 (200) | 0,497–0,527 | 0,598–0,615 | 0,666–0,804 | 2,55–3,20 | 2 560 000 / 240 000 / 4 587 520 |
| 50 000 | 100 (200) | 2,703–2,734 | 2,952–3,754 | 3,397–5,524 | 22,54–32,92 | 12 800 000 / 1 200 000 / 18 350 080 |

Прогон тестового бинаря занял 0,79 с. База `4e78866b`, SHA-256 исходника
и бинаря фиксируются с исходными замерами; их строки `raw_ns` печатаются
флагом `--ignored --nocapture`. Время построения включает генерацию,
декодирование little-endian и нормализацию. В память входят только массивы
векторов и строк; вместимость включает их незанятое место, но не allocator,
scratch, параллельные снимки и RSS. Нет чтения SQLite, inference, параллельной
работы или пользовательских данных. Сравнение при одной размерности
показывает влияние объёма данных, не измеряет 200-d/150k и не задаёт SLO.

Следующий этап проверяет SQLite BLOB, update/reload/delete, реальную
атомарную замену под конкуренцией, peak RSS с соседними снимками, очередь
анализа и влияние на звук/кадры интерфейса. Решение exact vs ANN и лимиты
продуктового воркера остаются открытыми: результаты этого замера не
обосновывают внедрение HNSW и не исключают его после полной приёмки.

## Bounded worker и стоимость

Применяется [контракт фонового анализа](audio-analysis.md#контракт-tim-56).
Планировщик допускает одну активную работу и до четырёх ожидающих на профиль.
Повтор того же входа и версии объединяется. Файловое чтение выполняет
`runtime::disk()`, DSP использует фоновый приоритет `runtime::compute()`,
а исполнитель БД принимает короткие транзакции. При отказе в допуске
задание не считается поставленным в очередь.
- Ошибка анализа увеличивает `attempts` в `track_analysis_attempt`; после 3
  попыток трек не ставится в очередь, битый файл не зацикливает проход.
- Пропуск не-музыки: длительность `< 60` с или `> 900` с, видео и секции
  аудиокниг — как в `wave.go`.
- Отмена: `AtomicBool` и поколение проверяются между треками; запись результата
  только для актуального поколения. Завершение приложения не ждёт анализ.
- Отсутствие анализатора — штатный no-op; волна работает на метаданных.

Стоимость:

- Дескрипторы: декодирование файла плюс спектральные признаки; для 5-минутного
  FLAC ожидается порядка 0,3–1 с на ядро — NOT VERIFIED на целевом железе.
- Эмбеддинги (если когда-либо включатся): 5–15 с/трек, ~2 ГБ RAM, ~5 КБ/трек
  (docs/config.md Madok). 10 000 треков — 14–42 часа одного ядра; поэтому по
  умолчанию выключены.
- Индекс KNN: 150 000 × 200 × 4 B ≈ 120 МБ и ~20 мс на линейный скан — оценка
  Madok для серверной библиотеки; для desktop-медиатеки заведомо меньше.

## Алгоритм волны (proposed)

1. Профиль вкуса строится при старте сессии, кэш 3 минуты. Источники:
   `listening_history`, `recommendation_event`, избранное, `recommendation_reaction`.
   Аффинити артиста нормализуется `ln(1+x)` на максимум пользователя.
2. Пулы:
   - `exploit`: до 1200 треков 60 сильнейших артистов в BPM-окне (если BPM есть);
   - `genre`: до 400 треков 4 любимых жанров (только при наличии жанра);
   - `cold`: до 400 случайных треков медиатеки;
   - `explore`: только при `track_embedding`, до 1500 «звучащих» треков
     незнакомых артистов.
3. Исключения: текущая сессия, предыдущий трек, 12 ч истории (fallback 15 мин),
   скипы 21 день, `hide`, дубли одной записи.
4. Скоринг: аффинити артиста ×3, жанра ×2, декады ×0,6, новизна +0,6,
   избранное +0,35, дизлайк −1,5, BPM/тональность, связность, усталость,
   джиттер 0,5. При отсутствии поля вклад равен нулю, а не ошибке.
5. Розыгрыш: топ-12, вес `0,72^ранг`; доля `explore` 0,35, после скипа 0,5,
   после полного прослушивания 0,3. RNG seeded на сессию, чтобы тесты были
   детерминированными.
6. Ответ содержит `reason` и счёт для диагностики; в UI причина не обязательна.

### Cold start

Без истории и без анализаторов: `cold`-пул 400 треков, антиповтор по очереди и
последним 12 часам, джиттер. Без жанра и BPM веса жанра/BPM не применяются;
волна остаётся непустой, пока в медиатеке есть хотя бы один трек. При наличии
жанров провайдера — `genre`-пул. ML не требуется.

### Обратная связь, recency, усталость

- Завершено (≥90 %) `+3`; частичное (≥30 %, в волне ≥50 %) `+1`; скип волны
  (<30 %) `−1,5` и исключение трека на 21 день; быстрый выход вне волны `0`.
- События старше 90 дней весят вдвое меньше, окно 180 дней.
- Избранное `+2`; трек в плейлисте `2·√(10/n)`, пол `0,2`; дизлайк артиста
  `−1,5`.
- Усталость: артист в последних 5 `−2`; `−1,2·ln(1+n)` за n треков артиста в
  сессии; `−0,3` за повтор жанра в 5 последних.
- Для скипа/завершения нужно хранить долю прослушивания. Сейчас её нет; первый
  этап добавляет `recommendation_event` из плеера, не меняя `listening_history`.

## Data Flow

```mermaid
flowchart LR
    Files[local_playlist_track] --> Worker[analysis worker]
    Worker --> Audio[track_audio]
    Worker --> Emb[track_embedding]
    Player[playback worker] --> Events[recommendation_event]
    Player --> History[listening_history]
    History --> Taste[taste profile]
    Events --> Taste
    Reactions[recommendation_reaction] --> Taste
    Audio --> Score[score + draw]
    Emb --> Score
    Taste --> Score
    Score --> Queue[queue entries]
```

## Invariants

- Ни один выбор волны не сканирует всю медиатеку; число кандидатов ограничено.
- Анализ не выполняется на foreground-, сетевом и БД-потоке.
- Отсутствие анализатора или эмбеддингов деградирует к метаданным и `cold`-пулу.
- Один проход анализа одновременно; ошибка файла не блокирует очередь.
- Результат анализа применяется только к актуальному поколению и отмене.
- RNG волны детерминирован при фиксированном seed; тесты не зависят от времени.
- Схема остаётся append-only. Миграция аудиоанализа сохраняет существующие строки.
- Дубли одной записи не занимают два места в очереди и не дают двойной скип.

## Constraints

- Не вводить ORM, `sqlite-vec`, TensorFlow и Python в поставку.
- Не копировать код, комментарии и таблицы Madok.Media.
- Не добавлять обязательные внешние бинарники.
- Не выполнять анализ при старте до первого кадра; запуск фоновый.
- Не ослаблять `STRICT`, `CHECK` и транзакции `Immediate`.

## ADR (proposed)

**Status: Proposed.** Формальный ADR в `v2-docs/decisions/` не создавался:
границы задачи TIM-43 разрешают только этот файл. LEAD выносит решение
отдельно.

### Context

Mediadeka не имеет локального алгоритма волны: «Моя волна» — станция Яндекс
Музыки, а микс сортируется бинарно. Madok.Media показывает рабочую структуру
(профиль вкуса, bounded-пулы, скоринг, розыгрыш, усталость), но использует
PostgreSQL, Go и внешние анализаторы с непроверенным статусом прав.

### Decision

1. Перенести структуру алгоритма и правила, но не код: профиль вкуса,
   bounded-пулы, лестницу исключений, скоринг, взвешенный розыгрыш, усталость,
   cold start и `reason`.
2. Первый этап работает на метаданных, истории, избранном и реакциях; жанр,
   BPM и эмбеддинги опциональны.
3. Хранить дескрипторы в `track_audio`, эмбеддинги — в `track_embedding`;
   KNN строить в памяти. Таблицы SQLite `STRICT`.
4. Фоновый анализ использует ограниченную очередь и отмену по ADR-016.
5. Эмбеддинги и внешние компоненты с непроверенным статусом прав не входят в
   поставку без отдельного решения владельца и явного opt-in.

### Alternatives

- Оставить только станцию Яндекс Музыки — нет локальной волны и контроля.
- Портировать MusiCNN целиком — ресурсный и правовой вопрос владельца.
- Чистый Rust-анализ BPM/энергии без дескрипторов — дешевле, но менее точен;
  допустим как первый анализатор.
- Без анализаторов, только история и реакции — минимальный риск, но нет
  BPM-связности и `explore`.

### Consequences

- Появляется локальная волна, работающая без сети и без ML.
- Качество на локальной медиатеке ниже, пока нет жанра/BPM; это осознанный
  компромисс.
- Нужны новые события плеера (доля прослушивания) и миграция аудиоанализа.
- CPU-бюджет desktop-а контролируется одним воркером и opt-in.
- Используются только идеи и собственные константы; происхождение и права
  фиксирует владелец.

### Related

- [Рекомендации](recommendations.md)
- [Локальная медиатека](local-library.md)
- [База данных](../persistence/database.md)
- [Журнал и статистика](../media/listening-history.md)

## NOT VERIFIED

- Реальная стоимость дескрипторного анализа на целевом железе и форматах.
- Возможность декодировать PCM через libmpv без второго процесса.
- Качество чистого Rust-детектора BPM/тональности на библиотеке пользователя.
- Поведение весов Madok на медиатеке Mediadeka: значения не калиброваны.
- Допустимость переноса числовых весов и порогов — `OWNER_REVIEW_REQUIRED`;
  решение принимает владелец, агент фиксирует происхождение и технические
  факты.
- Точное соответствие `play_id` статистики и строки `listening_history`.
- Влияние фонового анализа на температуру, батарею и отзывчивость GPUI.
