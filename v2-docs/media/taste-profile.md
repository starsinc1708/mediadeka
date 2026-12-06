---
id: media.taste-profile
status: implemented
type: architecture
sources:
  - app2/src/music/recommendations/taste.rs
  - app2/src/music/recommendations/taste/tests.rs
  - app2/src/music/recommendations/ranking.rs
  - app2/src/music/recommendations.rs
  - app2/src/storage/history.rs
  - app2/src/storage/listening_stats.rs
  - app2/src/storage/recommendations.rs
  - app2/src/music/likes.rs
  - app2/src/playback.rs
depends_on:
  - media.listening-history
  - persistence.database
used_by:
  - media.recommendations
related:
  - media.personalization
  - decision.personalization-consent
  - media.smart-playlists
---
# Taste Profile

## Ответственность

Локальный профиль вкуса и детерминированные базовые подборки из уже
существующих данных Mediadeka: журнала прослушивания, лайков, явных реакций и
переданных пропусков. Движок не ждёт ML, внешних рекомендаций и аудиоанализа
TIM-44/TIM-133, не выполняет сетевых вызовов и не пишет в SQLite.

`app2/src/music/recommendations/taste.rs` — чистая функция над снимком входных
событий. Адаптер к `listening_history`, `listening_stats_*`, лайкам и
`recommendation_reaction` остаётся отдельным proposed-шагом. Профиль не является
второй историей и не заменяет `listening_history` или `listening_stats_*`.

## Границы

| Возможность | Входит | Не входит |
|---|---|---|
| Профиль вкуса | Исполнители, жанры, записи, уверенность, похожие исполнители | Пользовательские настройки, аккаунт, сеть |
| Подборки | Similar artists, genre, repeat, discovery, cold start | Очередь плеера, станции, микширование источников |
| Объяснимость | `Reason` для каждого кандидата | Локализованный текст, экран, порядок показа |
| Вход | `TasteEvent` и `Candidate` | Прямое чтение БД и провайдеров внутри движка |
| Хранение | Нет | Новая таблица, миграция, outbox |
| Аудио | Нет | Поток, waveform, эмбеддинги, аудиоанализ |

Инварианты:

- Один и тот же набор событий даёт одинаковый профиль и одинаковый порядок
  рекомендаций независимо от порядка входного среза.
- Ни один кандидат без положительного объяснения или cold-start причины не
  попадает в результат.
- Скрытая запись и исполнитель с отрицательным сродством не возвращаются ни в
  одной подборке.
- Пустой срез не паникует: профиль пуст, `confidence = 0`, персональные
  подборки пусты, cold start остаётся детерминированным.
- `TasteEvent` не содержит URL, токенов, путей и профилей; идентичность записи
  передаётся строкой, а не аудиоданными.

## Входные события

```rust
pub(crate) enum TasteEventKind {
    Play,
    Like,
    Skip,
    Hide,
    PreferArtist,
}

pub(crate) struct TasteEvent {
    pub kind: TasteEventKind,
    pub recording: String,
    pub title: String,
    pub artist: String,
    pub artists: Vec<String>,
    pub genres: Vec<String>,
    pub at: i64,
    pub listened_ms: Option<u64>,
    pub duration_ms: Option<u64>,
}
```

Соответствие существующим данным:

| Источник | Событие | Примечание |
|---|---|---|
| `listening_history` | `Play` | `started`, `track.title`, `artist`, `artists`, `artist_credits` |
| `listening_stats_day` / `listening_stats_play` | `Play` с `listened_ms` | Нет прямого join к журналу; адаптер решает сопоставление |
| `local_like_identities`, `remote_liked_tracks` | `Like` | `LikeIdentity` уже является стабильной локальной ссылкой |
| `recommendation_reaction = 'more'` | `PreferArtist` | Усиливает исполнителя, не становится `love` во внешнем сервисе |
| `recommendation_reaction = 'hide'` | `Hide` | Скрывает запись и понижает исполнителя |
| `StationTrackEnded.skipped` | `Skip` | Сейчас живёт только в памяти и не переживает перезапуск |

`recording` — стабильный ключ записи из `Recording`/`LikeIdentity`. Если ключ
пуст, движок использует нормализованную пару `исполнитель|название`. Это
допустимо только как fallback: разные версии одной песни могут слиться.

`at` — unix-секунды. Для лайка без известного времени адаптер передаёт момент
чтения или текущее время; `0` даёт минимальный вес, а не «свежий» сигнал.

## Профиль

```rust
pub(crate) struct TasteProfile {
    pub artists: Vec<ArtistAffinity>,
    pub genres: Vec<GenreAffinity>,
    pub recordings: Vec<RecordingAffinity>,
    pub similar: BTreeMap<String, Vec<SimilarArtist>>,
    pub signal_mass: f32,
    pub confidence: f32,
}
```

- `artists`, `genres`, `recordings` отсортированы по убыванию сродства, затем по
  ключу; хранится не более 50 записей каждого вида.
- `signal_mass` — сумма положительных весов после затухания.
- `confidence` — `mass / (mass + 8) * (0.5 + 0.5 * diversity)`, где `diversity`
  учитывает число исполнителей с положительным сродством. Пустой профиль имеет
  `0`, разреженный — доли единицы.
- Сродство насыщается как `x / (|x| + 2)` и лежит в `(-1, 1)`. Один слабый
  дослушанный трек не становится максимальным сигналом.

### Веса и затухание

| Событие | Базовый вес |
|---|---|
| `Play` | `1.0 * completion`, где `completion` — доля прослушанного |
| `Play` короче половины | `0.1`, в `plays` не попадает |
| `Like` | `3.0` |
| `PreferArtist` | `2.5` |
| `Skip` | `-1.2` |
| `Hide` | `-4.0` |

Вес умножается на `0.5^(age / 30 дней)` с нижней границей `0.02`. Событие
старше нескольких месяцев сохраняет малое влияние, но не исчезает скачком.

Для трека с несколькими исполнителями вес делится на число кредитов; жанры
делятся так же. `Skip` и `Hide` понижают исполнителя и запись, но не жанр:
пропуск одного трека не означает неприязнь к жанру.

### Похожие исполнители

`similar` строится из совместного прослушивания: два разных положительных
события в пределах 30 минут образуют связь между исполнителями. Вес связи
нормируется по источнику и умножается на положительное сродство источника,
поэтому связь «похож на любимого исполнителя» сильнее, чем связь со случайным
соседом. Это локальный proxy, а не каталог похожих исполнителей.

## Кандидаты и подборки

```rust
pub(crate) struct Candidate {
    pub id: String,
    pub recording: String,
    pub title: String,
    pub artist: String,
    pub artists: Vec<String>,
    pub genres: Vec<String>,
}

pub(crate) enum Shelf {
    SimilarArtists,
    Genre,
    Repeat,
    Discovery,
}
```

Оценка кандидата складывается из сродства исполнителей, похожих исполнителей,
жанров, повторного прослушивания, лайка записи и штрафа за скрытие. Причины
собираются в `Reason` и сортируются; одинаковые причины удаляются.

| Подборка | Условие | Объяснение |
|---|---|---|
| `SimilarArtists` | Есть связь с любимым исполнителем, запись ещё не играла | `SimilarArtist` |
| `Genre` | Жанр кандидата совпал с положительным жанром профиля | `Genre` |
| `Repeat` | Запись уже играла или отмечена лайком | `Repeat`, `LikedRecording` |
| `Discovery` | `confidence >= 0.15`, запись не играла, есть знакомый исполнитель, похожая связь или жанр | `Discovery` |
| Cold start | Профиль пуст, вызывается `cold_start` отдельно | `ColdStart` |

`SimilarArtists`, `Genre` и `Discovery` не возвращают прослушанную запись;
`Repeat` возвращает только записи из профиля. Скрытая запись исключается из
всех подборок. Порядок — по убыванию оценки, затем по `id`; дубликаты `id`
схлопываются до лучшей оценки.

## Объяснимость

```rust
pub(crate) enum Reason {
    ColdStart,
    LikedArtist(String),
    KnownArtist(String),
    SimilarArtist(String),
    Genre(String),
    LikedRecording,
    Repeat(u32),
    Discovery,
}
```

`Reason` — данные, а не готовый текст. UI может показать «Потому что вы любите
X», «Похоже на X», «Жанр X», «Вы слушали это N раз» или «Новое у знакомого
исполнителя». Для каждого элемента подборки есть хотя бы одна причина.

## Выбор алгоритма (TIM-142)

Сравнение вариантов для локального baseline:

| Подход | Качество на локальных данных | Стоимость | Нужные данные | Детерминизм и объяснимость | Итог |
|---|---|---|---|---|---|
| Взвешенный профиль с затуханием и co-listening | Среднее, предсказуемое; хорошо работает на 1000 событиях | O(E log E + C) без зависимостей | История, лайки, реакции, опционально жанры | Полный; каждая оценка раскладывается на причины | Выбран baseline |
| Item-to-item CF по сессиям | Выше для discovery при плотных данных | Матрица и пересчёт; память растёт с каталогом | Длинные сессии, много пользователей или плотная история | Детерминирован при фиксированном срезе, объяснимость слабее | Следующий шаг после накопления данных |
| Контентные эмбеддинги аудио (TIM-44/133) | Потенциально выше для жанра и настроения | Модель, GPU/CPU, лицензии, версии | Аудио и обученная модель | Низкая без объяснения; версия модели меняет результат | Не baseline, зависит от аудиоанализа |
| MF/нейросетевые эмбеддинги | Высокое при большой истории | Обучение, хранение, нестабильность | Много пользователей и обратной связи | Ограниченная | Отклонено для локального offline-режима |
| Провайдерские рекомендации | Высокое на сервисе | Сеть, лимиты, согласие | Аккаунт и внешний API | Зависит от сервиса | Дополнение, не замена |

Решение: базовый профиль — детерминированная взвешенная модель с
co-listening. Она не блокируется внешними сервисами, не требует ML и объяснима.
Item-to-item CF и аудиоэмбеддинги остаются расширениями после появления
плотных данных и TIM-44/TIM-133. Провайдерские рекомендации не входят в
локальный baseline и не смешиваются с ним автоматически.

## Метрики проверки

Автоматические проверки модуля:

- `empty_input_builds_an_empty_profile_and_a_stable_fallback` — пустой профиль,
  пустые персональные подборки, стабильный cold start.
- `any_input_order_produces_the_same_profile_and_recommendations` — детерминизм
  при перестановке событий.
- `recent_plays_outrank_older_plays` — затухание.
- `likes_outweigh_plays_and_skips_reduce_affinity` — веса и отрицательный сигнал.
- `multi_artist_events_split_artist_and_genre_affinity` — деление кредитов.
- `similar_artists_come_from_co_listening_and_explain_their_source` — связь и
  причина `SimilarArtist`.
- `genre_shelf_matches_candidate_genres_without_a_known_artist` — жанровая полка
  без истории исполнителя.
- `repeat_shelf_returns_played_and_liked_recordings_only` — repeat и лайк.
- `discovery_needs_enough_signal_and_excludes_known_recordings` — порог
  уверенности и новизна.
- `sparse_signal_is_reported_without_panicking` — разреженные данные.
- `hidden_recordings_and_penalized_artists_are_excluded` — скрытие.
- `equal_scores_are_ordered_by_candidate_id` — стабильный tie-break.
- `a_short_play_is_weak_and_does_not_count_as_a_repeat` — короткое
  воспроизведение.
- `cold_start_uses_the_recording_key_when_the_candidate_has_no_id` — fallback
  идентичности.

Целевые метрики на реальном срезе после появления адаптера:

| Метрика | Цель | Как измерять |
|---|---|---|
| Детерминизм | 100 % | повторный расчёт на том же срезе и на перестановке |
| Объяснимость | 100 % элементов с `Reason` | проверка выхода |
| Скрытие | 0 скрытых записей | проверка выхода |
| Новизна discovery | 100 % записей вне истории | проверка выхода |
| Repeat precision | 100 % записей из профиля | проверка выхода |
| Cold start | непустой стабильный список | `cold_start` |
| Время профиля | до 5 мс на 1000 событий | замер на целевом железе; пока не измерено |
| Recall@20 | не ниже baseline после holdout | последние 20 % истории как отложенный набор; пока не измерено |

Последние два пункта требуют адаптера и реального среза, поэтому отмечены как
NOT VERIFIED.

## Хранение (proposal)

Фаза 1 не требует миграции: профиль вычисляется из существующих
`listening_history`, `listening_stats_*`, лайков и `recommendation_reaction`.
Материализованная таблица профиля не нужна при 1000 событиях и добавила бы
инвалидацию.

Пропуски не сохраняются. Если они понадобятся для качества, предлагается
отдельная таблица только для неderivable-сигнала, без второй истории:

```sql
CREATE TABLE taste_skip (
    recording TEXT NOT NULL CHECK (length(recording) > 0),
    artist TEXT NOT NULL CHECK (length(artist) > 0),
    at INTEGER NOT NULL CHECK (at >= 0),
    provider TEXT NOT NULL,
    profile_id TEXT NOT NULL,
    PRIMARY KEY (recording, artist, at, provider, profile_id),
    CHECK ((provider = '') = (profile_id = ''))
) STRICT;
```

Это proposal, а не реализованная схема. Миграция 67 зарезервирована за
`listening_outbox` (ADR-015) и не затрагивается. Номер для `taste_skip` не
назначен; DDL нельзя добавлять в `app2/src/storage.rs` до согласования с
владельцем personalization/ListenBrainz и фиксации в реестре миграций.

Будущие проверки схемы: повторная вставка того же события идемпотентна;
отзыв профиля скрывает строки; явное отключение удаляет строки; движок не
пишет в `listening_history` и `listening_stats_*`; пересборка профиля
детерминирована; сетевых вызовов нет.

## Согласование с ListenBrainz

- `TasteEvent` — локальная семантика Mediadeka. Это не второй контракт
  отправки: явная внешняя оценка остаётся `Personalization::Feedback`.
- Локальные `MoreLikeThis`/`Hide` не транслируются в `love`/`hate`
  автоматически; для внешней оценки нужно отдельное действие пользователя.
- Если появится общий `recording_mbid`, он используется как ключ, но MBID не
  синтезируется. Локальный `recording` и MBID не считаются взаимозаменяемыми
  без подтверждённого соответствия.
- Удалённая история и статистика не импортируются в локальные таблицы и не
  становятся входом профиля.
- Любая будущая таблица пропусков должна быть согласована с ADR-015 и не
  дублировать `listening_outbox`.

## Ограничения

- В `listening_history` нет жанров; жанровая полка работает только если адаптер
  передал жанры кандидата или события.
- Пропуски сейчас не durable; короткое воспроизведение понижает вес, но не
  заменяет явный `Skip`.
- `listening_stats_day` не соединяется напрямую с `listening_history`, поэтому
  точная доля дослушивания пока недоступна.
- Co-listening — proxy похожести, а не каталог похожих исполнителей; редкие
  исполнители почти не получают связей.
- Нет popularity prior, diversity/MMR, exploration, сессионного контекста сверх
  30 минут и учёта времени суток.
- История ограничена 1000 запусков; более старые запуски не влияют.
- Движок не знает о профилях площадок: идентичность и область записи задаёт
  адаптер.
- Движок не подключён к UI, волне или станциям. Базовые персональные подборки
  не зависят от аудиоанализа TIM-44/TIM-133 и работают без него.

## План интеграции

1. Адаптер `listening_history` + лайки + реакции -> `TasteEvent`; кандидаты из
   существующей медиатеки/микса. Proposed.
2. Прогон `TasteProfile::build` и одной из полок на фоновом исполнителе без
   сети; снимок не пишется в SQLite. Proposed.
3. Причины `Reason` в UI и выбор полки. Proposed.
4. Пропуски: либо из `StationTrackEnded.skipped`, либо из согласованной таблицы
   `taste_skip`. Proposed, зависит от согласования.
5. Offline-оценка recall@20 на holdout и замер времени. Proposed.

## Проверки

```text
cargo test --locked --features capture --lib music::recommendations::taste
cargo xtask quality --docs
cargo xtask quality --comments
```

Результат 14 модульных тестов на фикстурах: 14 passed. Сетевые и нативные
проверки неприменимы: модуль не выполняет I/O.
