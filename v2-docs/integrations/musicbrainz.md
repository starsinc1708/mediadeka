---
id: integrations.musicbrainz
status: proposed
type: architecture
sources:
  - app2/src/model.rs
  - app2/src/model/link.rs
  - app2/src/model/page.rs
  - app2/src/music.rs
  - app2/src/music/artist.rs
  - app2/src/music/catalog_identity.rs
  - app2/src/music/identity.rs
  - app2/src/music/identity/musicbrainz.rs
  - app2/src/music/identity/musicbrainz/entity.rs
  - app2/src/music/identity/musicbrainz/decision.rs
  - app2/src/music/links.rs
  - app2/src/music/links/http.rs
  - app2/src/music/links/metadata.rs
  - app2/src/music/links/musicbrainz.rs
  - app2/src/music/links/musicbrainz/catalog.rs
  - app2/src/music/links/musicbrainz/catalog/discogs.rs
  - app2/src/music/links/musicbrainz/catalog/rows.rs
  - app2/src/music/negative_cache.rs
  - app2/src/music/page_cache.rs
  - app2/src/music/recording.rs
  - app2/src/music/service.rs
  - app2/src/music/service/catalog.rs
  - app2/src/music/service/connected_matches.rs
  - app2/src/music/service/release/evidence.rs
  - app2/src/music/sound.rs
  - app2/src/providers/jellyfin/catalog.rs
  - app2/src/providers/opensubsonic/catalog.rs
  - app2/src/providers/soundcloud/catalog.rs
  - app2/src/providers/spotify/catalog.rs
  - app2/src/providers/yandex/catalog.rs
  - app2/src/providers/youtube/catalog.rs
  - app2/src/music/independent/native.rs
  - app2/src/music/links/musicbrainz/catalog/native.rs
  - app2/src/storage/native_catalog.rs
  - app2/src/storage/native_catalog/schema.sql
  - app2/src/storage/native_catalog/index.rs
  - app2/src/storage/catalog_identity.rs
  - app2/src/storage/music.rs
  - app2/src/storage/playlists/imports.rs
  - app2/src/ui/components/artwork/http/cover_art_archive.rs
  - app2/src/ui/music/source_links.rs
  - app2/Cargo.toml
depends_on:
  - integrations.provider-contract
  - integrations.http-transport
  - architecture.model
used_by: []
related:
  - integrations.lrc-red
  - cache.architecture
  - persistence.database
  - media.desktop-sound
  - media.local-library
  - domain.canonical-identity
---

# MusicBrainz: идентичность записей и обогащение

## Responsibility

Определяет, какие идентификаторы MusicBrainz и ISRC подтверждают идентичность
записи, исполнителя, издания и группы изданий; какие совпадения запрещены; как
кэшировать положительные, отрицательные и неоднозначные результаты. MusicBrainz
здесь — источник проверки и обогащения, а не замена канонических ID Mediadeka.
AcoustID/Chromaprint допускаются только как источник кандидатов для локальных
файлов.

## Модель идентичности MusicBrainz

| Сущность | ID | Что подтверждает | Что не подтверждает |
| --- | --- | --- | --- |
| Recording | recording MBID | конкретную звукозапись (один микс/версию) | издание, треклист, страну, номер трека |
| Track (release track) | track MBID | позицию записи внутри конкретного издания | идентичность записи между изданиями |
| Release | release MBID | конкретное издание; при полных данных — его треклист | принадлежность других изданий к тому же релизу |
| Release group | release-group MBID | группу изданий (album/single/EP + secondary types) | конкретное издание и конкретную запись |
| Artist | artist MBID | исполнителя | запись, издание, кредиты с другими именами |
| ISRC | 12 символов `CC-OOO-YY-SSSSS` | конкретную звукозапись; одинаков во всех странах | издание, треклист, страну, версию релиза |

Официально: ISRC идентифицирует sound recording, а не песню; разные записи,
edits, remix и remaster получают собственные ISRC, одна и та же запись должна
иметь один ISRC во всех странах. Источник: [MusicBrainz ISRC](https://musicbrainz.org/doc/ISRC),
проверено 2026-12-06.

Практическое следствие: равенство ISRC подтверждает запись, но не версию
релиза. Равенство release MBID подтверждает издание, но не даёт права
объединять другие издания. Release group MBID группирует, но не склеивает
deluxe/live/remaster/remix.

## Исходное состояние до адаптера TIM-73 (снимок исследования)

| Факт | Путь |
| --- | --- |
| `valid_mbid`: 36 символов, дефисы на позициях 8/13/18/23, хотя бы одна ненулевая hex-цифра | `app2/src/model/link.rs` |
| `musicbrainz_artist_from_url`: только `musicbrainz.org`/`www.musicbrainz.org`, путь `artist`, без credentials и порта, результат в нижнем регистре | `app2/src/model/link.rs` |
| `MusicPage` хранит `isrc`, `barcode`, `release_details.musicbrainz_release_id`, `artist_details.identity_ids` | `app2/src/model/page.rs` |
| Recording MBID и release-group MBID в модели отсутствуют | `app2/src/model/page.rs` |
| Spotify отдаёт release MBID из `external_ids` (`musicbrainz_release`, `musicbrainz_album`) и artist MBID из внешних ID и ссылок | `app2/src/providers/spotify/catalog.rs` |
| Jellyfin читает `ProviderIds.MusicBrainzAlbum` и `MusicBrainzArtist`; `MusicBrainzReleaseGroup` не читается | `app2/src/providers/jellyfin/catalog.rs` |
| OpenSubsonic читает `musicBrainzId` для релиза и исполнителя с проверкой `valid_mbid` | `app2/src/providers/opensubsonic/catalog.rs` |
| Яндекс Музыка, YouTube Music и SoundCloud дают artist MBID из профильных URL; Яндекс Музыка и SoundCloud дополнительно разбирают `isrc`, YouTube Music — нет | `app2/src/providers/yandex/catalog.rs`, `app2/src/providers/youtube/catalog.rs`, `app2/src/providers/soundcloud/catalog.rs` |
| Единственный прямой клиент MusicBrainz: `GET /ws/2/url` → связи `streaming`/`purchase for download` → `GET /ws/2/release/{id}`; поиск `/ws/2/recording`, `/ws/2/release`, `/ws/2/artist` не используется | `app2/src/music/links/musicbrainz.rs` |
| Клиент MusicBrainz требует ровно одну активную связь на URL; при нескольких разных release ID возвращает `Missing` | `app2/src/music/links/musicbrainz.rs` |
| Из ответа релиза берётся `media[].tracks[].id` (release track MBID) как `PlaylistTrack.id`; `tracks[].recording.id` отбрасывается | `app2/src/music/links/musicbrainz.rs` |
| Издание принимается только при наличии штрихкода 12–14 цифр, совпадении `track-count` с числом треков и активной ссылки в самом релизе | `app2/src/music/links/musicbrainz.rs` |
| Регион `MEDIADEKA_MUSIC_REGION` (2 латинские буквы, иначе системный, иначе `ZZ`); страна релиза `XW` не фильтруется | `app2/src/model.rs`, `app2/src/music/links/musicbrainz.rs` |
| Проверка издания: `MusicBrainzRelease` при равных release MBID; `Barcode` при равных UPC/EAN и совпадающем названии; затем точная каталожная ссылка | `app2/src/music/service/release/evidence.rs` |
| `compatible` требует разных провайдеров, совместимых kind/year/count/barcode/release MBID/credits/tracklist и отсутствия противоречащих ссылок | `app2/src/music/service/release/evidence.rs` |
| ISRC нормализуется (дефисы удаляются, верхний регистр); при равном ISRC дополнительно требуются название, исполнители и версия | `app2/src/music.rs` |
| ISRC-альтернатива для звука требует название, исполнителей, известный альбом, равный ISRC и длительность ±2 с | `app2/src/music/sound.rs` |
| Проверка издания по UPC допускает ±3 с на трек, но запрещает другой порядок, количество, год или штрихкод | `app2/src/music/service/release/evidence.rs`, `app2/src/music.rs` |
| Группировка релизов артиста по release MBID и явным версиям; делит deluxe/live/remaster по `edition_qualifiers` | `app2/src/music/artist.rs` |
| Канонические ID Mediadeka: `ObjectRef`, `CatalogId` (32 hex), `CatalogBinding`, `ConfirmedLink` | `app2/src/music/catalog_identity.rs`, `app2/src/music.rs` |
| Локальный импорт читает только title/artist/album/duration; MBID и ISRC из файлов не используются в рабочем пути | `app2/src/storage/playlists/imports.rs` |
| AcoustID/Chromaprint в зависимостях отсутствуют; есть только `lofty` для тегов | `app2/Cargo.toml` |

`CatalogId` — внутренний ID сущности Mediadeka (32 hex, генерируется SQLite),
связывается с одним или несколькими `ObjectRef` через `CatalogBinding`
(`app2/src/storage/catalog_identity.rs`). Он не заменяется MBID: MBID — внешний
идентификатор, который может подтверждать связь, но не становится ключом
маршрута или кэша.

## Контракт адаптера TIM-73

`music::identity::musicbrainz::Query` принимает recording/artist/release/release-group MBID
либо ISRC после общей нормализации. Нет поиска по тексту, пользовательским именам,
локальным путям или адресу домашнего сервера. Для ISRC запрос получает не более
четырёх строк: ответ с большим `count` остаётся неполным и неоднозначным даже при
единственной подходящей строке. Номер из запроса не присваивается найденной записи.
Некорректный JSON/ID/счётчик не означает, что сущность отсутствует. Для запроса по
конкретному MBID проверяются тип endpoint и возвращённый ID. Для издания сохраняются
позиции дисков, отдельные track/recording MBID, release group, локализованные
псевдонимы и исходные кредиты. Release group сам по себе не подтверждает издание.

`LookupBatch` принадлежит вызывающей операции, хранит только публичные данные
по нормализованному ключу и не хранит страницу, профиль или решение пользователя.
До 64 результатов по 64 КиБ; крупный результат возвращается без кэширования.
Положительная запись живёт до 30 суток, пустая или неоднозначная до суток, но
не дольше жизни batch. `CacheOnly` никогда не делает запрос. `UserRequested`
предназначен для явного действия, не для фонового сканирования или загрузки страниц.
Отмена, сетевые/структурные ошибки, отсутствие контакта и редирект не кэшируются.
Постоянный `identity_lookup` остаётся частью согласованной миграции, не дублируется.

`decision::review` сравнивает факты с исходным `IdentitySubject` через `assess`.
Для уже полученной выборки явные типы основания различают точный MBID,
ISRC с метаданными, штрихкод со сверенным треклистом, конфликт, различие
версии/длительности и недостаток доказательств. Причина выборки отдельно
показывает неполноту, отсутствие результатов и несколько кандидатов.
Дубликаты и расхождение ID строки с ID её сущности отклоняются.
Автоответ возможен только для полной выборки из одного совместимого кандидата;
сила основания для точного MBID выше, чем для ISRC с метаданными. Отличающиеся
версии, сильные противоречия и rejected claims не принимаются вручную. Если
Recording MBID есть только у одной стороны, но обе сообщают валидные ISRC
без пересечения, это конфликт, а не кандидат: совпавшие название, исполнитель
и длительность его не снимают. Отсутствие ISRC на одной стороне не считается
конфликтом. Псевдоним и отпечаток не являются автоматическим доказательством.
Ручной выбор называет конкретный MBID из показанной выборки и повторно
предъявляет исходный
`ObjectRef`, профиль и внутренний `CatalogId`. `Confirmation` сохраняет эти
ссылки, происхождение (`User` или `MusicBrainz`), время, confidence и отдельные
зависимые claims в состоянии candidate, а также псевдонимы и позиции.
Получение результата не объединяет записи и не записывает данные в базу.
MBID, ISRC и основания подтверждения используются при сопоставлении каталога.
В карточке видны музыкальные сведения и доступные ссылки на площадки.
Переход и копирование доступны в меню источников.
Чтение не вызывает MusicBrainz, не подтверждает связь и не предлагает сохранить
её без хранилища. Подключение ручного выбора в GUI и транзакционного writer
зависит от canonical persistence 73–75; writer обязан заново проверить активную
привязку и поколение аккаунта. До этого для просмотра кандидатов нужен отдельный
производственный вход, возвращающий настоящий `Candidates` для показанного
`ObjectRef` и профиля. Сейчас cache-only чтение опирается на пустой до lookup
`LookupBatch`; MBID из поля каталога не подменяет полученного кандидата. Регистрации
миграций здесь нет.

Отложенная приёмка: JSON lookup каждого вида и ISRC с неполной выдачей;
404 против 3xx/429/503; отсутствие/валидность контакта; cache-only и отмена;
две записи с одним ISRC; несовместимые remaster/live; дубликат позиции и track
vs recording MBID; ручное решение после смены профиля. Живые запросы только
после отдельного разрешения владельца.

## Матрица доказательств

Сила: A — решающая, B — сильная, C — поддерживающая, D — только кандидат.

| Сигнал | Сила | Подтверждает | Запрещает | Действие при конфликте |
| --- | --- | --- | --- | --- |
| Recording MBID равен | A | одну и ту же звукозапись во всех изданиях | издание, треклист, страну, версию релиза; подмену версии | Разные recording MBID — не сливать даже при равных title/artist/duration. Равный MBID и другой ISRC — сохранить оба ISRC, пометить конфликт данных, не сливать релизы |
| ISRC равен | B | конкретную запись; одинаков в странах | издание, треклист, страну; не доказывает, что это та же версия релиза | Разные ISRC — не сливать. Равный ISRC при явно другой версии (live/remaster/remix/clean) — отклонить. Равный ISRC при разных recording MBID — предпочесть MBID, связь не создавать |
| Release MBID равен | A | конкретное издание; при полных данных — его полный треклист | запись вне этого издания, другие издания, release group | Равный MBID при несовместимых kind/year/count/barcode/credits/tracklist — отклонить. Разные release MBID — не сливать даже при одинаковом названии |
| Release-group MBID равен | B | одну группу изданий | конкретное издание и конкретную запись; объединение deluxe/live/remaster в одно издание | Разные издания внутри группы остаются раздельными; связывать только группировку, не релизы |
| Artist MBID равен | A | одного исполнителя | запись, издание, кредиты с другими именами | Более одного MBID у артиста или разные MBID — неоднозначно, связи нет |
| UPC/EAN равен + полный упорядоченный треклист | B | конкретное издание | запись; издание при другом треклисте, количестве, годе или артистах | Равный штрихкод при другом треклисте/порядке/количестве — отклонить. Разные штрихкоды — отклонить |
| Длительность | C | согласованность записи | ничего не подтверждает сама; не различает remaster/live/clean/remix | Расхождение более 2 с для ISRC-альтернативы и более 3 с для издания — отклонить. Равной длительности недостаточно |
| Название + исполнители + версия + дата | D | кандидата для проверки | идентичность; запрещено сливать remaster/live/clean/remix по сходству названия | Только кандидат. Без MBID/ISRC/треклиста связи нет. Явное расхождение версии — отклонить |
| AcoustID/Chromaprint score | D | вероятную запись для локального файла | издание, версию, MBID; не даёт права объединять версии | Ниже порога или несколько записей — автоматической связи нет; требуется подтверждение тегом/ISRC/MBID |

### Правила неоднозначности

- Связь создаётся только при единственном кандидате. Два равных кандидата — нет связи.
- У артиста допускается не более одного MBID; иначе `identity` не подтверждается
  (`app2/src/music/artist.rs`).
- Один URL MusicBrainz не может указывать на два разных релиза; иначе `Missing`
  (`app2/src/music/links/musicbrainz.rs`).
- Проверяется не более четырёх кандидатов на площадку
  (`MAX_CANDIDATES_TO_VERIFY`, `app2/src/music/service.rs`).
- Название без маркировки не доказывает, что это исходная, концертная или
  ремастированная версия. Разные явные поля версии несовместимы даже при
  равном release MBID. Дискография и страница издания проверяют также
  известные конечные уточнения: `(Live at Wembley)`, `(Live in Berlin)`,
  `(Live from Paris)` и `(Remastered by Bob Ludwig)` отмечают версию;
  `(Live Forever)` и `(Remastered Life)` не трактуются как версии.
  Технический хвост либо традиционное окончание вроде Deluxe после
  `(Clean)` или `(Explicit)` не скрывает маркер.
  Это признак каталогизации, а не проверка содержимого аудиофайла
  (`app2/src/music/artist.rs`, `app2/src/music/identity.rs`).

### Точные совпадения

| Пример | Результат |
| --- | --- |
| ISRC `US-ABC-24-00123` и `USABC2400123`, те же название, исполнители, длительность ±0,5 с | подтверждено (`app2/src/music/tests.rs`) |
| Release MBID в нижнем и верхнем регистре, локализованные названия | `MusicBrainzRelease` (`app2/src/music/service/release/tests.rs`) |
| Artist MBID в разных регистрах | `IdentityEvidence::MusicBrainz` (`app2/src/music/artist/tests.rs`) |
| Qobuz-альбом → MusicBrainz URL lookup → release `5000a285-b67e-4cfc-b54b-2b98f1810d2e`, barcode `886443927087`, 13 треков в порядке | исследовательская проверка API 2026-12-06, не автоматический тест |

### Ложные совпадения

| Пример | Результат |
| --- | --- |
| Равный ISRC, но версия `Live` | отклонено (`app2/src/music/tests.rs`) |
| Равный UPC, но треклист переставлен | отклонено (`app2/src/music/tests.rs`) |
| Равный UPC, но другой штрихкод | отклонено (`app2/src/music/tests.rs`) |
| Равный release MBID, но конфликтующий альтернативный ID | отклонено (`app2/src/music/service/release/tests.rs`) |
| Один URL → два разных MusicBrainz release | `Missing` (`app2/src/music/links/musicbrainz.rs`) |
| Одинаковое название, разные исполнители | отклонено (`app2/src/music/tests.rs`) |
| Один release MBID, но `Deluxe` | две группы изданий (`app2/src/music/artist/tests.rs`) |
| Совпало только название или только длительность | связи нет |

## Кэш

### Существующие правила

| Данные | Ключ | Срок | Путь |
| --- | --- | --- | --- |
| Сопоставление объектов | `region, provider, kind, object_id` | `retry_at = i64::MAX` — завершено; 1 ч — повтор после сбоя/отмены; 24 ч — пустой результат; 5 мин — lease попытки | `app2/src/storage/music.rs`, `app2/src/music/service.rs` |
| Публичные псевдонимы | `region, platform, kind, object_id` | без TTL, живёт до вытеснения/отзыва | `app2/src/storage/music.rs` |
| Страницы каталога | профиль, регион, `ObjectRef` | Track 1 сутки, Album 3 суток, Artist 1 час, Collection 15 мин, Playlist 5 мин, Station 3 мин | `app2/src/music/page_cache.rs` |
| Ошибки страниц | scope и поколение | 15 с сеть, 60 с отказ площадки, 64 записи | `app2/src/music/negative_cache.rs` |
| Проверенные связи релизов/артистов | `catalog-identity:*` в `music_snapshot` | без TTL; удаляются при опровержении/отзыве | `v2-docs/cache/architecture.md`, `app2/src/music/service/catalog.rs` |

### Proposed правила для MusicBrainz

| Данные | Ключ | Срок | Примечание |
| --- | --- | --- | --- |
| Сущность по MBID | `entity, mbid` | 30 суток | MusicBrainz не рекомендует polling; ручное обновление сбрасывает запись |
| ISRC → записи | `isrc` | 30 суток | хранить все recording MBID, не схлопывать в один |
| Поиск | `kind, нормализованный запрос, limit` | 1 сутки | поиск даёт только кандидатов |
| Издание по региону | `release mbid, region` | 30 суток | выбор издания зависит от страны; сам MBID не региональный |
| Отрицательный ответ | `entity, mbid` или `isrc` | 24 часа | 404/`Missing`; не смешивать с временной ошибкой |
| Неоднозначность | `kind, запрос` | 24 часа | хранить как «ambiguous», не как «not found» |
| Перенаправление MBID | `old mbid` | 30 суток | нужен только если клиент начнёт следовать merge-редиректам |
| Временная ошибка | — | не кэшировать | применять `Retry-After`/cooldown, затем повтор |

Регион входит в ключ только там, где влияет на выбор издания. `XW` (Worldwide)
не отбрасывается; неизвестный регион `ZZ` не фильтрует страну. Отрицательный
результат одной площадки не отменяет проверку другой.

## Транспорт, User-Agent и лимиты

Официальные правила ([Rate Limiting](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting),
[API](https://musicbrainz.org/doc/MusicBrainz_API), проверено 2026-12-06):

- не более одного запроса в секунду на IP в среднем; превышение даёт HTTP 503
  на все запросы до снижения темпа;
- для «anonymous» User-Agent действует отдельный порог около 50 запросов/с;
- User-Agent обязателен и должен содержать контакт: `Application/version ( contact-url )`
  или `Application/version ( contact-email )`;
- глобальный порог сервиса — около 300 запросов/с;
- API-ключ не нужен, некоммерческое использование бесплатно; коммерческое —
  по соглашению с MetaBrainz.

Реализация транспорта:

- отдельный интервал 1,25 с (48 запросов/мин) и ожидание слота до 3 с в
  `app2/src/music/links/musicbrainz.rs`; ожидание слота MB не занимает
  публичный сетевой бюджет. После получения бюджета интервал проверяется и
  резервируется повторно непосредственно перед отправкой, чтобы скопившиеся
  запросы не ушли одновременно;
- общий публичный агент: connect 5 с, global 15 с, без редиректов,
  `http_status_as_error(false)` (`app2/src/music/links/http.rs`);
- бюджет `PublicLinks`: 4 параллельно, 8 токенов/с
  (`v2-docs/integrations/http-transport.md`);
- 429/503 → `Retry-After`, иначе 60 с; пауза 1 с…7 суток
  (`app2/src/music/links/http.rs`);
- только для запросов к MusicBrainz используется `Mediadeka/<version> (<контакт>)`.
  Контакт читает `MEDIADEKA_MUSICBRAINZ_CONTACT` при запросе: публичный HTTPS URL
  без логина, пароля, query и fragment либо адрес электронной почты. Значения по
  умолчанию для прежнего lookup идентичности и Qobuz нет; отсутствие валидного
  контакта блокирует эти запросы до занятия слота. Для явного гостевого поиска
  запасной контакт — публичный URL репозитория Mediadeka; ключ/аккаунт не нужен;
- 404 означает отсутствие. Редиректы не выполняются, 3xx и 401/403 не становятся
  отрицательными результатами. После HTTP 403 все чтения WS/2 в этом процессе
  на 5 минут возвращают «источник недоступен» без новых сетевых запросов:
  это локальная пауза, не `Retry-After` и не требование авторизации. Остальные
  каталоги не затрагиваются. Контакт не передаётся другим провайдерам;
- для Qobuz в `MusicPage.release_details` сохраняется подтверждённый MBID издания
  и число треков; ID Qobuz, адрес источника и MBID позиций не заменяются.

## Гостевой каталог: поиск → группа изданий → издание → записи

По явному запросу адаптер читает [WS/2 search](https://musicbrainz.org/doc/MusicBrainz_API/Search):
`artist`, `recording`, а для альбомов — отдельно `release-group` и `release`.
До 20 результатов каждого типа на запрос; слова экранируются как литералы Lucene.
Нет фонового обхода, ключей подписки или отдельного лимитера API.

Карточка артиста показывает первые 100 групп изданий, группа — первые 100 изданий.
Издание открывает собственный треклист с порядком дисков и позиций; MBID позиции
не выдаётся за MBID записи. Несовпадение числа треков или повтор позиции означает
неполный/некорректный треклист, а не успешно проверенное издание.
При ошибке одного носителя карточка сохраняет валидные треки остальных дисков
с исходными номерами. Носитель с повторяющимся номером отбрасывается целиком;
частичная выдача помечается и не используется как полный треклист для сопоставления.
Контакт, год,
страна, формат носителя и штрихкод не угадываются. Для связи с Discogs пригодна
только действующая однозначная типизированная URL-связь: артист ↔ artist,
группа ↔ master, издание ↔ release. Магазин или ссылка на покупку такой связью не являются.

Кандидат в обложки издания появляется только при `cover-art-archive.front=true`;
для группы адрес `front-250` по [CAA API](https://musicbrainz.org/doc/Cover_Art_Archive/API)
передаётся загрузчику изображений только как кандидат. Карточка и её издания
не ждут отдельного HEAD. При показе обложки загрузчик проверяет HTTPS-редиректы
и ответ; 307 ещё не подтверждает доступность файла. Допустимо не более двух
переходов, общий бюджет 8 с, независимо от количества узлов. После первого
перехода следующий узел обязан сохранить MBID издания и числовой ID миниатюры.
Для крупной карточки сначала проверяется `front-500` того же MBID и типа
объекта. Размер в каждом переходе должен совпадать с запрошенным. После
отказа допустим `front-250`, если хватает физических пикселей. Кэш хранит
изображение по исходному URL CAA с учётом `no-store`, без валидаторов CDN.
При отсутствии изображения карточка остаётся без обложки. По включению
сетевой диагностики записываются этап, статус, категория ошибки и размер
ответа, но не URL, `Location`, MBID, заголовки авторизации или тело ответа.
В каталог передаётся только canonical HTTPS URL CAA. Ссылка на музыку, обложка
или отношение Discogs не дают права на получение/раздачу аудиофайлов.

## Данные и лицензии

Заявленные условия ниже — непроверенные upstream-факты; правовой статус —
`OWNER_REVIEW_REQUIRED`.

- Заявлено: core data MusicBrainz — CC0.
- Заявлено: supplementary data — CC BY-NC-SA 3.0; live data feed — CC BY-NC-SA 3.0.
- Заявлено: server — GPLv2; документация — CC BY-NC-SA 3.0.
- Точная граница core/supplementary в полях API не проверена. Применимость
  условий к коммерческому использованию supplementary определяет владелец.
- Права на изображения Cover Art Archive не определяются лицензией метаданных MB.
  Отображение обложки не выдаёт разрешения на её экспорт, распространение или
  включение в дистрибутив: [CAA](https://coverartarchive.org/).

Источник: [Data License](https://musicbrainz.org/doc/About/Data_License),
проверено 2026-12-06.

## MusicBrainz Picard

Picard сопоставляет файл по AcoustID-отпечатку и метаданным MusicBrainz, затем
пишет теги. Для чтения локальных файлов важен смысл тегов, а не их имена:

| Тег Picard | Значение |
| --- | --- |
| `musicbrainz_recordingid`; Vorbis `MUSICBRAINZ_TRACKID`; MP4 `MusicBrainz Track Id` | recording MBID |
| `musicbrainz_trackid`; Vorbis `MUSICBRAINZ_RELEASETRACKID` | track MBID конкретного издания |
| `musicbrainz_albumid`; Vorbis `MUSICBRAINZ_ALBUMID` | release MBID |
| `musicbrainz_releasegroupid` | release-group MBID |
| `musicbrainz_artistid` / `musicbrainz_albumartistid` | artist MBID исполнителя записи / релиза |
| `isrc`, `acoustid_id` | ISRC и AcoustID |

Ловушка: `MUSICBRAINZ_TRACKID` в Vorbis/MP4 — это recording MBID, а не MBID
трека издания. `musicbrainz_trackid` как внутреннее имя Picard — наоборот,
release track MBID. Источник: [Picard Tag Mapping](https://picard-docs.musicbrainz.org/en/latest/appendices/tag_mapping.html),
проверено 2026-12-06.

## AcoustID и Chromaprint

- Роль: отпечаток локального аудио → AcoustID → кандидаты recording MBID.
- Заявлено, что Chromaprint распространяется по LGPL 2.1 и включает части
  FFmpeg. Это нативная зависимость; обязательства при распространении бинаря —
  `OWNER_REVIEW_REQUIRED`.
- Заявлено, что сервис AcoustID бесплатен только для некоммерческого
  использования, около 3 запросов/с на пользователя, нужен `client`-ключ
  приложения; с 2027-01-01 для lookup требуется пользовательский ключ.
  Применимость условий — `OWNER_REVIEW_REQUIRED`; технические лимиты
  сохраняются.
- Когда применять: только локальная медиатека, только при явном включении,
  только для файлов без MBID/ISRC и только как кандидат. Нельзя применять к
  сетевым потокам до получения аудио и нельзя подтверждать издание отпечатком.
- Отпечаток подтверждает только кандидата записи; он не подтверждает издание или
  версию и не даёт права объединять remaster/live/clean/remix.
- Правовой статус базы AcoustID — `OWNER_REVIEW_REQUIRED`; технически
  локальное использование не проверено.

Источники: [AcoustID Web Service](https://acoustid.org/webservice),
[Chromaprint](https://acoustid.org/chromaprint), проверено 2026-12-06.

## Canonical identity

Типы идентичности и правила совпадений определены в
[канонической идентичности](../domain/canonical-identity.md). Этот документ
фиксирует внешние сигналы MusicBrainz и не дублирует типы.

- Recording MBID и ISRC относятся к записи.
- Release MBID и release group MBID относятся к изданию и группировке.
- Fingerprint подтверждает только кандидата записи.
- Существующие `ConfirmedLink { platform, id, url, evidence, checked_at }` и
  `CatalogBinding` остаются каноническими связями Mediadeka.

## Data Flow

```mermaid
flowchart LR
    Catalog[Каталог площадки] --> Signals[MBID / ISRC / UPC / треклист]
    Signals --> Verify[Матрица доказательств]
    Verify -->|единственный кандидат| Link[ConfirmedLink]
    Verify -->|неоднозначно| NoLink[Связи нет]
    MB[MusicBrainz API] --> Verify
    AcoustID[AcoustID] -->|только кандидат| Verify
    Link --> Cache[SQLite: регион и evidence]
```

## Invariants

- ISRC подтверждает запись, но не версию релиза и не издание.
- Recording MBID не подтверждает издание; release MBID не подтверждает запись.
- Release-group MBID не склеивает издания и не заменяет release MBID.
- Remaster, live, clean, remix, instrumental, acoustic и radio edit не
  объединяются по сходству названия, исполнителя или длительности.
- MBID сравниваются без учёта регистра; all-zero UUID отклоняется.
- При конфликте идентификаторов связь не создаётся; частичное совпадение не
  повышается до подтверждения.
- MusicBrainz-поиск даёт кандидатов; подтверждение требует MBID, ISRC,
  UPC+треклиста или точной каталожной ссылки.
- Сеть не выполняется в UI-потоке; ошибки типизированы; `Retry-After`
  соблюдается.
- Логи не содержат тел ответов и пользовательских секретов.

## NOT VERIFIED

- Поведение MusicBrainz API при lookup объединённого MBID (301/404) и
  сохранение `inc` после редиректа.
- Точный состав core/supplementary полей в JSON-ответах API.
- Лицензия базы AcoustID и условия её локального использования.
- Наличие recording MBID в неиспользуемых полях провайдеров.
- Поведение `release` lookup для изданий с очень большим числом треков.
- Ответ самого MusicBrainz на гостевой поиск из сети без блокировки шлюзом.
- Порог и калибровка AcoustID score.
- Поведение Picard 3.x на реальных файлах (изучена документация, не запуск).
- `cargo xtask quality --docs` и `--comments` не запускались по условиям задачи.

## Риски

- Без явно заданного контакта недоступен прежний lookup идентичности/Qobuz;
  гостевой каталог использует URL проекта.
- При merge-редиректе старый MBID не подтверждается и не кэшируется как 404.
- Текущий fallback `same_object` при отсутствии ISRC у одной стороны опирается
  на название, исполнителей и длительность; немаркированный remaster может
  совпасть. Новое обогащение не должно расширять этот fallback на издание.
- Провайдеры без полного покрытия ISRC и recording MBID создают асимметрию
  доказательств: Яндекс Музыка разбирает `isrc`, но покрытие живых ответов не
  подтверждено, YouTube Music ISRC не разбирает.
- Релизы без штрихкода отклоняются текущим MusicBrainz-клиентом.
- AcoustID добавляет нативную зависимость с заявленной LGPL и условия сервиса,
  которые требуют проверки владельцем (`OWNER_REVIEW_REQUIRED`).
- Использование supplementary data MusicBrainz — `OWNER_REVIEW_REQUIRED`;
  применимые условия проверяет владелец.

## Verification

- 2026-12-10, облачный GET `/ws/2/artist?query=%22Radiohead%22&limit=1&fmt=json`
  c `Mediadeka/0.2.1 (https://github.com/starsinc1708/mediadeka)`: HTTP 403,
  HTML «Site Unavailable», `x-openai-site-blocked: true`, без `Retry-After`.
  Блокировку сообщил облачный шлюз; факт доставки запроса до MusicBrainz
  не установлен. Это не доказательство недопустимости User-Agent или превышения
  [лимита WS/2](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting).
  Проверка дискографии и треклиста живым WS/2 из этого облака не выполнена.
  Для примера группы `48140466-cff6-3222-bd55-63c27e43190d` CAA ответил
  307 на миниатюру выбранного издания `76df3287-6cda-33eb-8e9a-044b5e15ffdd`
  на archive.org; архив ответил 302 на свой узел хранения, соединение с узлом
  истекло по тайм-ауту. На следующей волне прямой запрос к CAA также истёк
  до ответа. Живая загрузка не подтверждена. Закрытая фикстура проверяет
  307 → 302 → JPEG и декодирование, запрет подмены ID, HTTP 403 и обрыв цепочки.
  Для приёмки нужны штатные сеть и Windows-окружение с доступом к сервисам;
  отказ облачного шлюза не обходится, компьютер владельца не используется.

- Проверены пути и символы: `valid_mbid`, `MusicPage`,
  `release::evidence::verify`, `ArtistProfile`, `CatalogBinding`, `isrc_matches`,
  `same_object`.
- Живой запрос MusicBrainz 2026-12-06: URL lookup Qobuz-альбома и release lookup
  дали один релиз, штрихкод и 13 треков; ответ использован только для проверки
  формы JSON, не как автоматический тест.
- Сборки и Quality Gates не запускались.

## Implementation

- `app2/src/model/link.rs`
- `app2/src/model/page.rs`
- `app2/src/music.rs`
- `app2/src/music/artist.rs`
- `app2/src/music/links/musicbrainz.rs`
- `app2/src/music/service/release/evidence.rs`
- `app2/src/music/sound.rs`
- `app2/src/storage/music.rs`

## Constraints

- Не добавлять recording MBID в ключи маршрутов и кэша страниц без миграции.
- Не использовать MusicBrainz как резолвер ссылок без проверки.
- Не вводить AcoustID в обязательный путь воспроизведения.
- Не ослаблять проверки ради покрытия каталога.

## Нативный каталог без аккаунта

Страницы каталога MusicBrainz не являются источниками аудио. В SQLite страницы
адресуются полным типизированным URL, а не только MBID: группа изданий и
конкретное издание не взаимозаменяемы. Сохранены связи исполнителя с группами,
группы с изданиями и издания с позициями диска. Позиция указывает на запись и
при наличии на собственный MBID трека релиза. Повтор записи на двух дисках
не удаляет вторую позицию. Авторство сверяется по ID в artist-credit. Другие
совпадения из browse без точного artist-credit не выдаются за основные альбомы.
Протокол гостевых участий выделен в отдельный запрос
`release?track_artist=MBID` со своим курсором и полной версией. В текущей
волне эта возможность проверяется тестами: отдельный экран гостевых участий
ещё не подключён, автоматически такие запросы не выполняются.
Это разделение соответствует [MusicBrainz API: browse](https://musicbrainz.org/doc/MusicBrainz_API#Browse).
Для сети используется [официальный лимит](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting).
Дата сохраняет доступную точность (год, месяц, день).

`independent::refresh_native_catalog` продолжает одну запрошенную страницу по
сохранённому курсору. Издание загружается по отдельному MBID с полным списком
позиций; автоматического обхода всего графа нет. Используются общий HTTP-клиент
MusicBrainz, его User-Agent, интервал 1250 мс, обработка Retry-After и отмены.
Чтение `Store::native_catalog_snapshot` и `Store::native_catalog_search`
не обращается в сеть. При обрыве обновления сохраняются последняя полная версия
и отдельная позиция незавершённого сканирования. В момент завершения страницы
заменяются одной транзакцией. Повтор ответа с устаревшим курсором не изменяет
данные. Изменение объявленного размера посреди прохода требует начать заново.
Публичные результаты поиска индексируются по нормализации Mediadeka в FTS5
(32 768 кратких карточек до 8 КиБ, сначала удаляются старые результаты);
пользовательские связи, лайки и настройки источников в этот кеш не записываются.
