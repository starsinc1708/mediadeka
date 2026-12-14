---
id: integrations.listenbrainz
status: proposed
type: architecture
sources:
  - app2/src/integrations/listenbrainz.rs
  - app2/src/integrations/personalization.rs
  - app2/src/integrations/scrobble/listenbrainz.rs
  - app2/src/integrations/scrobble.rs
  - app2/src/integrations/submission.rs
  - app2/src/integrations/submission/durable.rs
  - app2/src/integrations/listenbrainz_outbox.sql
  - app2/src/storage/listening_integrations/outbox.rs
  - app2/src/storage/listening_integrations/queue_status.rs
  - app2/src/storage/listening_integrations/remote_history.rs
  - app2/src/storage/listening_integrations/history_export.rs
  - app2/src/ui/integrations/history.rs
  - app2/src/integrations.rs
  - app2/src/integrations/scrobble/tests.rs
  - app2/src/integrations/tests/windows.rs
  - app2/src/storage/listening_integrations.rs
  - app2/src/storage/vault.rs
  - app2/src/providers/transport.rs
  - app2/src/providers/transport/budget.rs
  - app2/src/ui/settings/integrations.rs
  - app2/src/ui/settings/integrations/listening_history.rs
  - app2/src/ui/integrations.rs
  - app2/src/model/page.rs
  - app2/Cargo.toml
  - app2/Cargo.lock
depends_on:
  - integrations.provider-contract
  - integrations.http-transport
  - security.credentials
used_by: []
---

# ListenBrainz

## Ответственность

Отправка прослушиваний и now playing, чтение публичной истории, статистики,
похожих пользователей, collaborative filtering, плейлистов, LB Radio и
метаданных MusicBrainz. ListenBrainz не является источником аудио и не входит
в `ProviderId`: адаптер возвращает MBID и метаданные, воспроизведение
разрешается существующими провайдерами или локальной медиатекой.

## Пакет активации durable outbox (TIM-71)

Реестр
`app2/src/storage.rs::MIGRATIONS` заканчивается версией 74. Версия 73
добавляет встроенные обложки, 74 — предпочтения профиля. Это меняет
нумерацию прежнего предложения canonical identity. Нормативный порядок:
[реестр резервов](../persistence/database.md#резервирование-миграций).
Число 76 закреплено резервом. Для работы очереди нужны объекты
`OUTBOX_MIGRATION`; код сейчас распознаёт таблицу `listenbrainz_dispatch`.

| Слот | Вход и собственник контракта | Что необходимо перед регистрацией |
| --- | --- | --- |
| 73–74 | Встроенные обложки и предпочтения профиля | Применённые версии сохраняют свой порядок и содержимое. |
| 75 | Владелец реестра | Определить реальное изменение. Перенести прежний план [canonical identity](../decisions/ADR-014-canonical-identity.md) на актуальную схему отдельно. |
| 76 | TIM-71: `listening_outbox`, dispatch, receipts, read snapshot | DDL уже в `app2/src/integrations/listenbrainz_outbox.sql` и экспортирован как `OUTBOX_MIGRATION`. Регистрировать append-only после решения по 75, единой миграционной волной и с закрытым барьером отправки. |
| 77 | Отдельный предложенный контракт аудиоанализа | Не требуется для развёртывания 76; не резервировать его пустым SQL и не связывать с отправкой истории. |

### Барьер отправки

Сейчас `storage::listening_integrations::outbox::installed` распознаёт
`listenbrainz_dispatch`, а `integrations::submission::Account::load` ставит
`durable` из результата `prepare_listenbrainz_outbox`. Поэтому
**регистрация SQL сама по себе меняет рабочий путь** для существующего
подключения. Не публиковать одну строку регистрации без отдельного
запрета активации. Простая проверка одной таблицы не доказывает наличие
квитанций, очереди, снимка и нужных ограничений.

Порядок следующей волны:

1. После согласования 75 зарегистрировать существующий DDL append-only:
   `&[crate::integrations::personalization::OUTBOX_MIGRATION]` на позиции 76.
   В том же наборе отделить наличие всех объектов схемы от включения durable
   доставки. Пока барьер закрыт, не запускать фоновый dispatch, не прокидывать
   историческую публикацию через fallback, не ставить новые исторические
   записи на отправку. Отдельно проверять явное согласие для включения
   доставки на новой схеме.
2. На временной копии профиля, без реальных credentials, применить чистую
   установку и обновления из 74 и 75; проверить атомарность, версию схемы,
   все четыре таблицы, ограничители, индексы и сохранность остальных данных.
   Прогнать отказ в середине миграции и восстановление из резервной копии.
3. Только в разрешённой фазе проверки, на контролируемых ответах, сверить
   четыре независимых согласия, отзыв и повторную привязку, гонку двух
   воркеров, неопределённый исход, 429/5xx, 401/403, идемпотентность и
   отсутствие передачи в другой профиль. При смене аккаунта проверить,
   что старый снимок, квитанции и lease не дают отправить запись новому.
4. Лишь после успешной миграционной и интеграционной приёмки принять
   отдельное решение о включении. Шаг 77 остаётся независимым.

Этот пакет не меняет код, SQL, версии или сетевую активность, не регистрирует
миграцию и не является свидетельством её проверки.

Текущие in-memory пути обоих сервисов отправляют POST один раз на
прослушивание. Loopback проверяет обрыв соединения после чтения запроса:
следующие замеры и окончание той же записи повторный POST не создают.
SQLite-фикстура проверяет другую семантику будущей очереди. При потере
ответа повтор использует ту же строку, тот же замороженный payload и
идентификатор. После подтверждения квитанция блокирует повторную постановку.
Устранение дубля на стороне получателя при уже принятом запросе остаётся
критерием активации. Если гарантия получателя отсутствует, неоднозначный
исход требует сверки перед новой отправкой.

Для будущей долговечной доставки Last.fm отдельно согласовать привязку
к аккаунту и правила восстановления после сбоя. Повторять доставку можно
после подтверждённого отказа до приёма записи. Потеря ответа после отправки
требует подтверждённой идемпотентности либо сверки удалённой истории.

## Состояние TIM-71

- На базе схемы 70 сохраняется прежняя отправка. Подготовленный DDL
  `crate::integrations::personalization::OUTBOX_MIGRATION` предназначен для
  позиции **76** в реестре `MIGRATIONS`; без промежуточных реальных миграций
  не регистрировать его под другим номером. Приложение не создаёт таблицы при
  открытии экрана. Новый путь включается при наличии схемы 76.
- Один SQLite outbox обрабатывает только зачтённые локальные прослушивания
  ListenBrainz. Now playing не записывается и никогда не воспроизводится из
  очереди, Last.fm продолжает использовать прежний обработчик. Документация
  исходного протокола и ранних экспериментов ниже историческая; актуальное
  состояние исполнительного пути определяет этот раздел.
- Строка имеет неизменяемый снимок метаданных, время и происхождение
  (обычный скроббл / отдельная публикация истории). Реестр коротких хешированных
  квитанций не является второй историей. Лимит очереди и квитанций — по
  10 000. В настройках можно запросить счётчики и явно убрать ожидающие
  записи; аренда активной передачи при очистке не снимается. Несколько экземпляров приложения конкурируют за аренду строки;
  после выхода или неопределённого сетевого исхода повторяется тот же listen.
  Лимит сервера останавливает всю очередь, сеть и 5xx вызывают backoff,
  401/403 блокируют передачу до повторной привязки credential.
- Разрешения на будущие скробблы, now playing, чтение истории и публикацию
  прошлых зачтённых прослушиваний независимы. Токен остаётся в vault;
  в БД — ссылка, хеш идентичности и не-секретные данные. Отключение аккаунта
  удаляет очередь, квитанции и удалённый снимок; локальную историю не меняет.
  Отключение разрешения очищает соответствующие неотправленные строки.
  Аренда сама по себе не разрешает отправку (TIM-113). Непосредственно
  перед передачей в HTTP-клиент воркер отдельной SQLite-проверкой подтверждает
  ту же привязку, отсутствие незаписанного изменения разрешений, согласие для
  типа события, точную действующую аренду и отсутствие блокировки/backoff.
  При отказе воркер не вызывает транспорт; отмена освобождает только ту же аренду,
  не создаёт квитанцию и не откладывает очередь новой ошибкой. Ошибка чтения
  не разрешает отправку. Проверка не атомарна с началом HTTP: отзыв после
  последней проверки и уже начатый HTTP-запрос не могут быть гарантированно
  остановлены на стороне сервера.
- «Загрузить» обновляет отдельный локальный снимок максимум 100 записей.
  Успешный пустой массив заменяет предыдущий снимок. Отдельные записи без
  положительной метки времени, трека или артиста пропускаются. Если
  непустой массив состоит только из таких записей, клиент сообщает об
  ошибке ответа, а не об отсутствии прослушиваний. Отсутствие снимка в
  ответе или ошибка обновления не заменяют его и явно помечают показанные
  данные как не обновлённые. В настройках этот снимок принадлежит текущей
  ревизии связанного аккаунта ListenBrainz, а не выбранному музыкальному
  пространству. Восстановление локального кеша не сбрасывает уже видимый
  снимок той же ревизии; отсутствие кеша не считается пустой историей.
  Отключение отправки при сохранённом разрешении чтения не отменяет
  активное чтение в панели; снятие разрешения чтения отменяет его и скрывает
  снимок. Пока отзыв ожидает записи или повтора, панель не начинает
  новое чтение даже при старом сохранённом разрешении. Новое разрешение
  открывает чтение только после успешного сохранения. Те же условия действуют
  для отдельной кнопки и обработчика публикации старых прослушиваний: нужны
  и сохранённое разрешение, и отсутствие незаписанного отзыва. Настройки
  отображают редактируемый выбор; изменение другого переключателя после
  ошибки записи не отменяет этот отзыв. Если до повтора записи меняется
  привязка аккаунта, старый черновик может ограничить, но не расширить
  согласие, возвращённое хранилищем для нового аккаунта. Проверки действующей
  привязки и сохранённых разрешений прежние.
  Первая загрузка и обновление объявляют состояние рядом с кнопкой чтения,
  не скрывая видимый снимок и не дублируя сообщение в секции публикации.
  Постоянная в подгруппе чтения область `Status` с `Live::Polite` меняет
  сообщение при начале и результате загрузки, включая успешный пустой ответ
  и ошибку с сохранённым снимком. В превью до восьми последних записей
  трек и артист занимают по строке, а время остаётся в отдельной колонке.
  Длинные названия сокращаются только визуально: полные метаданные доступны
  в подсказке и экранному диктору.
  При смене привязки запоздавшие результаты чтения прежней ревизии не меняют
  список или его статус. Ошибки панели и очереди показывают локализованный
  результат без необработанных строк хранилища; ноль при исторической
  публикации означает, что новых подходящих записей не добавлено.
  Он не вызывает исходящих записей и не входит в статистику Mediadeka.
  «Добавить старые…» ставит в очередь только записи старше суток из
  ограниченного локального журнала с однозначным совпадением первого звука
  и измеренного времени активного профиля; неполные данные пропускаются.
  Повторная публикация сопоставляется также с уже загруженным снимком
  ListenBrainz, без скрытых сетевых чтений. Автоматического backfill, переноса Last.fm или публикации feedback нет.
  Нельзя гарантировать устранение дублей, отправленных сторонним скробблером.
- У TIM-113 есть офлайн-фикстура
  `pre_send_rechecks_authority_and_exact_lease_without_transferring_data`:
  разрешённая аренда, ожидающий записи отзыв, повтор, истёкшая аренда, 429
  и смена привязки проверяются на временной SQLite с тестовой установкой DDL.
  Транспорт не запускается. Продуктовый реестр миграций не менялся.
  В отложенной приёмке:
  регистрация 76 после 73–75, чистый/старый профиль, offline → restart → online,
  429/retry-after, 401 и смена токена/аккаунта, гонки отзыва, таймаут после
  принятия POST, явный импорт и отсутствие двойного учёта в локальной статистике.

## Границы: API и аудио

| Возможность | ListenBrainz | Mediadeka |
|---|---|---|
| Submit listens, now playing | Да, токен | Отправляет `single` и `playing_now` |
| История, статистика, CF, радио | Да, публично | Клиент читает; пользовательский снимок истории требует схему 76. Статистика, CF и радио не означают готовый путь UI |
| Плейлисты | JSPF из recording MBID | Читает как источник, не как аудио |
| Аудиопоток | Нет | Только выбранный провайдер или локальный файл |
| `origin_url` | Ссылка на страницу сервиса | Не разворачивать в аудиоресурс |

`POST /player/` и `POST /player/release/{mbid}/` возвращают JSPF с MBID, а не
файлы. `origin_url` в listen JSON — веб-страница; официальная документация
прямо запрещает разворачивать её в аудио. [Player](https://listenbrainz.readthedocs.io/en/latest/users/api/player.html),
[JSON](https://listenbrainz.readthedocs.io/en/latest/users/json.html).

## Аутентификация, User-Agent и лимиты

- База: `https://api.listenbrainz.org`, только HTTPS.
- Токен: `Authorization: Token <user token>`; токен выдаётся на
  `https://listenbrainz.org/settings/`, отзывается перевыпуском на той же
  странице. [Authentication](https://listenbrainz.readthedocs.io/en/latest/users/api/index.html#authentication).
- Требуется содержательный `User-Agent`:
  `Application name/<version> ( contact-url )` или `( contact-email )`.
  Запросы без него блокируются без предупреждения. [User-agent](https://listenbrainz.readthedocs.io/en/latest/users/api/index.html#user-agent),
  [инцидент 2026-08-24](https://blog.metabrainz.org/2026/08/24/blocked-listenbrainz-services-user-agent-strings/).
- Не более **одного вызова в секунду** на клиентское приложение. Ответы
  содержат `X-RateLimit-Limit`, `X-RateLimit-Remaining`,
  `X-RateLimit-Reset-In`, `X-RateLimit-Reset`; при превышении — `429`.
  [Rate limiting](https://listenbrainz.readthedocs.io/en/latest/users/api/index.html#rate-limiting).
- `Providers::Service::ListenBrainz` уже имеет бюджет `1` параллельно, `0`
  фоновых, `1` токен/с (`app2/src/providers/transport/budget.rs`). Все вызовы
  обязаны идти через `providers::request_external(Service::ListenBrainz, ..)`.
- Чтения идемпотентны и могут повторяться по правилам
  [HTTP-транспорта](http-transport.md); `submit-listens` —
  `Idempotency::NonIdempotent` и автоматически не повторяется.

### Дефект User-Agent: исправлено локально

`providers::transport::agent` (`app2/src/providers/transport.rs`) не задаёт
`User-Agent`; прежний `listenbrainz.rs` также не добавлял заголовок. `ureq
3.5.2` (`app2/Cargo.toml`) по умолчанию отправляет `ureq/<version>`, что не
соответствует требуемому формату и не содержит контакта. Официальный
инцидент показывает, что такие клиенты блокируются.

Общий клиент `integrations::listenbrainz::Client` задаёт на каждом запросе
`User-Agent: Mediadeka/<CARGO_PKG_VERSION> ( https://github.com/starsinc1708/mediadeka )`
и не меняет общий агент. Заголовок проверяется loopback-тестом
`validation_sends_explicit_user_agent_and_token`. Фактическая блокировка
Mediadeka на живом сервисе не воспроизводилась — **NOT VERIFIED**.

## Матрица endpoint

`Auth`: `—` — без токена; `T` — токен; `T owner` — токен владельца данных.
Лимиты — документированные, не измеренные.

| Endpoint | Контракт | Auth | Ограничения | Пример / fixture | Fallback |
|---|---|---|---|---|---|
| `GET /1/validate-token` | `{valid, user_name?}` | T | `200` и при неверном токене, смотреть `valid`; `400` без токена | `{"valid":true,"user_name":"listener"}`; `scrobble::tests` | Считать токен отклонённым, не сохранять |
| `POST /1/submit-listens` | `{listen_type, payload[]}` | T | `single`, `import`, `playing_now`; ≤1000 listens; ≤10 240 B/listen; ≤10 240 000 B/запрос | `{"listen_type":"single","payload":[..]}`; `listenbrainz_validates_and_sends_only_credited_listens_with_a_timestamp` | Без autoretry; durable outbox подготовлен, активация зависит от схемы 76 |
| `POST /1/latest-import` | `{ts}` | T | Только маркер импорта | `{"ts":0}` | Не считать источником истории |
| `GET /1/latest-import` | `{musicbrainz_id, latest_import}` | — | Только маркер импорта | `?user_name=rob` | Игнорировать |
| `GET /1/user/{u}/listens` | `{payload:{count, listens[]}}` | — | ≤1000; `min_ts` XOR `max_ts`; порядок desc | `?count=1` | Кэш; инкремент по `max_ts` |
| `GET /1/user/{u}/playing-now` | `{payload:{playing_now, listens[]}}` | — | Максимум один listen, без `listened_at` | `{"payload":{"count":0,"listens":[],"playing_now":true,..}}` | Не показывать устаревшее |
| `GET /1/user/{u}/listen-count` | `{payload:{count}}` | — | `404` для неизвестного пользователя | `{"payload":{"count":220287}}` | Локальный счётчик |
| `GET /1/user/{u}/similar-users` | `{payload:[{user_name, similarity}]}` | — | Похожесть по истории; расписание для пользователей не документировано | живая проба `200` | Скрыть блок |
| `GET /1/user/{u}/similar-to/{other}` | `{user_name, similarity}` | — | Только 25 ближайших; иначе `204` | `204` | «Нет данных», не ошибка |
| `GET /1/stats/user/{u}/{artists,releases,recordings,listening-activity,daily-activity,artist-map}` | `payload.range`, `last_updated`, список | — | Beta; `204` пока не посчитано; recordings: top-1000 `all_time`; диапазоны `week..all_time` | `200 all_time`, `204 week` | Показать «недоступно», не ноль |
| `GET /1/stats/sitewide/*` | Как user stats | — | Beta | — | Не использовать в v1 |
| `GET /1/cf/recommendation/user/{u}/recording` | `{payload:{mbids:[{recording_mbid,score}], model_id,last_updated}}` | — | **Experimental**; `artist_type` ∈ {top, similar, raw}; `204` без модели | живая проба `200` | Локальные рекомендации |
| `POST /1/recommendation/feedback/submit` | `{recording_mbid, rating}` | T | Одна оценка на запрос; `love`, `hate`, `bad_recommendation` | `{"recording_mbid":"..","rating":"love"}` | Не отправлять без явного действия |
| `GET /1/recommendation/feedback/user/{u}/recordings` | `{feedback[]}` | — | Список MBID; ~75 за запрос | `?mbids=..` | Считать отсутствие `score 0` |
| `POST /1/feedback/recording-feedback` | `{recording_mbid или recording_msid, score}` | T | `score` ±1; отдельно от CF feedback | `{"recording_mbid":"..","score":1}` | Локальный лайк |
| `GET /1/user/{u}/playlists`, `/playlists/createdfor`, `/playlists/collaborator` | JSPF metadata | — / T для private | Пагинация `count`, `offset`; `createdfor` публичны | `?count=25` | Импорт как снимок |
| `GET /1/playlist/{mbid}` | JSPF | — / T | `fetch_metadata=false` ускоряет | — | Разрешать MBID провайдером |
| `POST /1/playlist/create`, `/1/playlist/edit/{mbid}`, `/1/playlist/{mbid}/item/{add,move,delete}` | JSPF / JSON | T owner | `created_for` только для approved bot; лимит на add | — | Не входит в v1 |
| `GET /1/explore/lb-radio?prompt=&mode=` | JSPF | T | `mode` ∈ {easy, medium, hard}; prompt непрозрачен | без токена `401` | Отключить, если токена нет |
| `GET /1/lb-radio/artist/{mbid}` | `{mbid:[{recording_mbid,similar_artist_mbid,similar_artist_name,total_listen_count}]}` | — | Обязательны `mode`, `max_similar_artists`, `max_recordings_per_artist`, `pop_begin`, `pop_end` | полный набор → `200` | Локальное радио |
| `GET /1/lb-radio/tags` | `[{recording_mbid,percent,source,tag_count}]` | — | Обязательны `tag`, `pop_begin`, `pop_end`, `count`; `operator` ∈ {AND, OR} при нескольких тегах | полный набор → `200` | Локальное радио |
| `POST /1/export/`, `GET /1/export/list`, `/{id}`, `/{id}/download` | export object / ZIP | T owner | Один pending export; polling ≥30 с; архив ~30 дней | `{"status":"waiting",..}` | Только для массового импорта |
| `GET /1/metadata/recording`, `/1/metadata/lookup` | MusicBrainz metadata | — | `recording_mbids` списком; `inc=artist tag release` | `?recording_mbids=..` | Поиск у провайдера |
| `POST /1/player/`, `/player/release/{mbid}/` | JSPF | — по докам | Рекомендовано ≤50 MBID; только метаданные | — | Не использовать для звука |
| Labs `GET /similar-artists/json` | `[{artist_mbid,name,score}]` | — | Отдельный хост, experimental, без SLA | живая проба `200` | Только как подсказка |

Официальные источники строк: [Core](https://listenbrainz.readthedocs.io/en/latest/users/api/core.html),
[Statistics](https://listenbrainz.readthedocs.io/en/latest/users/api/statistics.html),
[Recommendations](https://listenbrainz.readthedocs.io/en/latest/users/api/recommendation.html),
[Recordings](https://listenbrainz.readthedocs.io/en/latest/users/api/recordings.html),
[Playlists](https://listenbrainz.readthedocs.io/en/latest/users/api/playlist.html),
[Social](https://listenbrainz.readthedocs.io/en/latest/users/api/social.html),
[Metadata](https://listenbrainz.readthedocs.io/en/latest/users/api/metadata.html),
[Exports](https://listenbrainz.readthedocs.io/en/latest/users/api/export.html),
[Labs](https://labs.api.listenbrainz.org/).

### Что доступно без токена

Публичная история и `playing-now` любого существующего пользователя,
`listen-count`, `similar-users`, статистика, CF-рекомендации, чтение
публичных плейлистов, оба `lb-radio` seed/tag endpoint, метаданные, `player`,
Labs. Это проверено живыми запросами, кроме `player`.

### Что требует токена

`validate-token`, `submit-listens`, `latest-import` (POST), удаление listen,
личные плейлисты и запись плейлистов, `explore/lb-radio`, export, запись
feedback. Токен даёт доступ только к данным своего аккаунта.

### Experimental / beta

- CF recommendations — experimental, модель и схема могут меняться.
- Статистика (user и sitewide) — beta; `204` означает «ещё не посчитано».
- Labs — отдельный хост, experimental, без SLA.
- `lb-radio/*` и `explore/lb-radio` не помечены experimental, но не имеют
  версионного контракта; считать их нестабильными.
- Официальная альтернативная OpenAPI-схема поддерживается сообществом:
  <https://github.com/rain0r/listenbrainz-openapi>.

## Формат listen и текущая отправка

Минимум: `track_metadata.artist_name`, `track_metadata.track_name`,
`listened_at` для `single`/`import`; `playing_now` без `listened_at`.
Опционально: `release_name`, `duration_ms`, `recording_mbid`, `artist_mbids`,
`release_mbid`, `release_group_mbid`, `track_mbid`, `isrc`, `tracknumber`,
`music_service`, `origin_url`, `media_player`, `submission_client` и версии.
[Payload JSON](https://listenbrainz.readthedocs.io/en/latest/users/json.html).

Текущий `integrations::scrobble::listenbrainz::listen` отправляет только
`artist_name`, `track_name`, `release_name` (если альбом непустой),
`duration_ms`, `media_player=Mediadeka`, `submission_client=Mediadeka`.
`listened_at` берётся из `Play::at` — времени начала воспроизведения.
`recording_mbid`, `artist_mbids`, `isrc`, `music_service`, `origin_url` и
версии клиента не отправляются. `Play` (`app2/src/integrations/scrobble.rs`)
не содержит ни MBID, ни провайдера, поэтому обогащение требует отдельного
протягивания данных, а не только правки сериализации.

`MusicPage::isrc` и `ReleaseDetails::musicbrainz_release_id`
(`app2/src/model/page.rs`) подтверждают, что часть метаданных в модели уже
есть; recording MBID в `PlaylistTrack` отсутствует.

## Карта реализации и условий доступности

| Факт | Путь и символ |
|---|---|
| База и имя клиента | `integrations/listenbrainz.rs`: `API`, `USER_AGENT`; `CLIENT = "Mediadeka"` в payload |
| Проверка токена | `connect_at`: trim, ASCII-graphic, `Client::validate_token`, `GET /1/validate-token`, `Authorization: Token ..`, `Validation { valid, user_name }` |
| Now playing | `ListenBrainzAccount::now_playing` → `Client::submit(Report::NowPlaying, ..)`; ровно один listen, без `listened_at` |
| Завершённое прослушивание | Без схемы 76: `ListenBrainzAccount::scrobble` → `Client::submit`. При доступной схеме 76: `submission::durable::Worker` → `Client::submit_frozen` |
| Отправка | `Client::submit`: `POST /1/submit-listens`, ровно один listen для `single`/`playing_now`, `Idempotency::NonIdempotent`, `User-Agent`, `Authorization` |
| Импорт | `Client::import` — низкоуровневый клиент батчей до 1000; при схеме 76 панель через outbox публикует отдельные строки из `history_export` с типом import |
| latest-import | `Client::latest_import` (public GET), `Client::set_latest_import` (token POST) |
| Чтение истории | `Client::lookup`: `GET /1/user/{u}/listens`, `count`, `min_ts`; MBID из `track_metadata.additional_info`; listen без положительного `listened_at` отбрасывается; полностью неразбираемый непустой ответ не считается пустой историей |
| Playing now / count | `Client::playing_now → Option<PlayingNow>`, `Client::listen_count`; публичные запросы без `Authorization` |
| Статистика | `Client::stats`: только `GET /1/stats/user/{u}/recordings`, `204 → None`, `200 → StatsSnapshot`; `artist_name` не подменяет `recording_name` |
| CF и радио | `Client::cf_recommendations`, `radio_by_artist`, `radio_by_tag`; `204 → None`, `200` пустой список — валидные данные |
| Feedback | `Client::feedback` → `POST /1/recommendation/feedback/submit`; `recording_feedback` → `POST /1/feedback/recording-feedback` |
| Лимиты | `Client`: `429` → `RateLimited { retry_at }` из `X-RateLimit-Reset-In`/`Retry-After` (число или HTTP-date); публичные чтения не шлют `Authorization` |
| Ошибки | `Client::status_error`: 401/403 → `Revoked`, 400 → `Rejected`, 429 → `RateLimited`, прочие non-2xx → `Status(u16)`; отсутствие токена → `NotConnected` |
| Согласие | `submission::Row` хранит `Consent`; `allows(NowPlaying/Scrobble)` гейтит отправку; scrobble не зависит от now playing |
| Порог прослушивания | `Play::earned`: ≥30 с и (≥240 с или половина) |
| Очередь | Без схемы 76: in-memory на 16 событий. При доступной схеме 76: `storage::listening_integrations::outbox`, `submission::durable`, отдельный видимый счётчик |
| Настройка | `Preferences.listenbrainz: Consent`, legacy ListenBrainz → только scrobble; `ui/settings/integrations.rs` управляет подключением и отправкой, `ui/settings/integrations/listening_history.rs` — отдельной историей при доступной схеме |
| Хранение | `listening_connection(service, credential_ref)`, JSON аккаунта в vault; `security.credentials` |
| UI | `settings-listenbrainz-token`, `settings-listenbrainz-enabled`, `settings-listenbrainz-now-playing`, ссылка на `https://listenbrainz.org/settings/`, `connect_listenbrainz` |
| Бюджет | `budget.rs`: `Service::ListenBrainz` — 1/0/1/1 |
| Тесты | `validation_sends_explicit_user_agent_and_token`, `not_computed_is_not_an_empty_taste`, `empty_public_page_is_valid_data_not_an_error`, `http_errors_are_typed`, `retry_after_accepts_seconds_and_http_date`, `latest_import_and_listen_count_use_public_reads`, `playing_now_returns_metadata_without_a_timestamp`, `import_requires_a_connection_and_honours_cancellation`, `submissions_accept_exactly_one_listen`, `debug_redacts_the_token`, `a_missing_token_is_not_connected_not_revoked`; `windows_shared_queue...` (`#[ignore]`) |

Продуктовая рамка уже зафиксирована: токен, отсутствие каталога,
скроббл/now playing, credentials в Windows Credential Manager
(`v2-docs/SPEC.md` §5.7; `docs/AUDIT-2026-12-01.md`, матрица площадок).
Наличие HTTP-фикстур и прежние публичные чтения от 2026-12-06 не являются
приёмкой панели истории, durable-очереди или живой отправки TIM-71.
Регистрация схемы 76, запуск и проверка нового маршрута отложены.

## Расхождения и решения

| № | Расхождение | Влияние | Решение |
|---|---|---|---|
| G1 | Нет `User-Agent` с контактом | Риск блокировки всего трафика LB | Исправлено: заголовок на каждом LB-запросе, тест на фикстуре |
| G2 | Очередь только в памяти | Потеря неотправленных записей в старом маршруте | SQLite-worker подготовлен; без схемы 76 остаётся старый маршрут |
| G3 | Нет import и latest-import | Нельзя перенести локальную историю | Клиент поддерживает оба; команда публикации использует outbox при наличии схемы 76 |
| G4 | Нет чтения истории, статистики, CF или радио | Нет удалённых персональных данных | Клиент реализован; снимок истории и его UI зависят от схемы 76, статистика/CF/радио остаются отдельной задачей |
| G5 | Нет раскрытия публичности | История публична | Пояснение есть в панели; дополнительные действия зависят от условий из раздела «Состояние TIM-71» |
| G6 | Нет MBID/`music_service`/версий | Хуже сопоставление, возможны дубли | Передавать доступные MBID и провайдера |
| G7 | Нет `return_msid`, нет удаления | Нельзя удалить конкретный listen из приложения | Хранить msid или искать по `listened_at` |
| G8 | `429` не использует `X-RateLimit-Reset-In` | Неточная пауза, плохой UX | `Client` читает `X-RateLimit-Reset-In`/`Retry-After`; outbox использует `retry_at` |
| G9 | Один переключатель на now playing и scrobble | Публикация «сейчас играет» не отделена | Два переключателя и `Consent`; legacy-флаг мигрирует только в `scrobble` |
| G10 | Живые тесты только `#[ignore]` | Нет доказательств на реальном сервисе | Разрешённый тестовый профиль |

## Решение адаптера (ADR-подобное)

`status: historical`. Обязательный контракт персонализации, очередь, согласие и
граница с MusicScope определены в [media.personalization](../media/personalization.md)
и [ADR-015](../decisions/ADR-015-personalization-consent.md). Этот раздел
сохраняет исследовательские основания и транспортные детали; при расхождении
приоритет у ADR-015.

### Context

ListenBrainz даёт публичное чтение и токенную запись, но не даёт аудио.
`integrations.provider-contract` описывает площадки с каталогом, потоком и
восстановлением сессии; LB не соответствует этой роли. Текущий код уже
отправляет прослушивания, поэтому решение не должно ломать write-путь.

### Decision

1. LB не добавляется в `ProviderId`; `provider-contract` не меняется.
2. Write-путь остаётся в `integrations::scrobble::listenbrainz`; read-клиент
   размещается в новом `integrations::listenbrainz` и переиспользует тот же
   аккаунт и транспорт. Возвращаемые значения — MBID и метаданные, не
   `PlaylistTrack` с потоком.
3. Все запросы — через `request_external(Service::ListenBrainz, ..)`;
   чтения `Idempotent`, записи `NonIdempotent`; бюджет 1 rps.
4. Публичные чтения не требуют токена. Токен используется только для
   `explore/lb-radio`, export, приватных плейлистов и feedback; чужие
   профили читаются только по публичному имени.
5. MBID разрешаются в треки через `/1/metadata/recording` или поиск
   провайдера; `origin_url` не используется как аудио.
6. Рекомендации и радио — вход в `media.recommendations`; при `204`, ошибке
   или пустой истории используется локальная волна/автопродолжение.
7. Кэш: неизменяемые метаданные записи — 7 дней; статистика и CF — 1 час;
   история — инкремент по `max_ts`; радио — 5 минут. Значения proposed.
8. Импорт и удаление — отдельные явные команды, не часть скробблинга.

### Alternatives

- **LB как `ProviderId`** — отклонено: нет потоков и каталога, контракт
  провайдера стал бы ложным.
- **Вызовы из UI** — отклонено: сеть и разбор не должны идти в UI-потоке.
- **Labs как основной источник похожести** — отклонено: отдельный хост,
  experimental, без SLA.
- **Export для всех чтений** — отклонено: асинхронный ZIP и polling ≥30 с
  не подходят для интерактивных экранов.

### Consequences

- Появляется зависимость от сопоставления MBID → провайдер; без него
  рекомендации остаются списком MBID.
- Публичность истории и нестабильность статистики становятся
  пользовательскими рисками, а не только сетевыми.
- Write-путь можно исправлять независимо от read-слоя.

## Приватность и согласие

ListenBrainz — публичное хранилище: официальная документация описывает
проект как сервис, который «publicly store a record of all of the songs that
you listen to» ([docs index](https://github.com/metabrainz/listenbrainz-server/blob/master/docs/index.rst)).
Публичные listens читаются без токена (проверено). Приватного режима
прослушиваний нет: команда заявляла это в 2019, а в 2025 пользователи
сообщают, что любая активность публична
([обсуждение](https://community.metabrainz.org/t/any-plans-to-give-listenbrainz-users-control-over-their-listen-data-privacy/421566)).
ToS указывает публикацию listen data под CC0; дословная проверка страницы —
**NOT VERIFIED** (страница рендерится JavaScript).

Правила Mediadeka:

1. Отправка по умолчанию выключена. До первого `submit-listens` показывается
   раскрытие: история и «сейчас играет» видны всем, хранятся постоянно,
   доступны без токена и в дампах; удаление отложенное.
2. Now playing и завершённые прослушивания — два независимых согласия.
   Проверка токена не включает отправку.
3. Отзыв доступа удаляет credential и останавливает очередь. Уже
   отправленные данные остаются у ListenBrainz; Mediadeka не обещает их
   удаление.
4. В listen не попадают локальные пути, имена профилей, токены провайдеров и
   другие секреты — только музыкальные метаданные, длительность и время.
5. Импорт истории — отдельное подтверждение с количеством, диапазоном дат и
   предупреждением, что статистика может отставать до двух недель.
6. Чтение чужого профиля — только публичное имя, без токена и без
   притязаний на приватность.
7. Удаление конкретного listen возможно только через `POST /1/delete-listen`
   с `recording_msid` и `listened_at`; удаление выполняется не сразу, а в
   начале следующего часа. Текущий `submit` не возвращает msid, поэтому
   приложение не может гарантировать удаление без дополнительного чтения.

## Дедупликация

- Сервер хранит уникальность `(user_id, listened_at, recording_msid)` и
  выполняет `ON CONFLICT DO NOTHING`
  ([SQL](https://github.com/metabrainz/listenbrainz-server/blob/master/listenbrainz/db/listens.py#L22-L30)).
  Повторная отправка той же записи с тем же временем и msid безопасна.
- `recording_msid` вычисляется из метаданных. Изменение artist/title между
  повторами может дать другой msid и создать дубль; канонические метаданные
  должны быть стабильны.
- Официально предупреждается, что отправка одних и тех же прослушиваний из
  двух источников (например, Last.fm и Spotify) создаёт дубли
  ([AddData](https://github.com/metabrainz/listenbrainz-server/blob/master/frontend/js/src/about/add-data/AddData.tsx)).
  Mediadeka не должна быть вторым источником для той же сессии.
- `playing_now` дедуплицируется только для текущей пары artist/title в Redis;
  повторная идентичная заявка не создаёт новую запись
  ([api_tools](https://github.com/metabrainz/listenbrainz-server/blob/master/listenbrainz/webserver/views/api_tools.py)).
- Клиентское правило: одна отправка на одно воспроизведение; повтор после
  неопределённого ответа — только с теми же `listened_at` и метаданными;
  при смене метаданных создаётся новая запись.

## Свежесть и cold start

| Данные | Задержка |
|---|---|
| Приём listens и listen count | Немедленно, кроме импорта из Spotify |
| Удаление listen | Начало следующего часа UTC |
| Статистика новых listens | Ежедневно |
| Статистика старых/импортированных listens | 1 и 15 числа месяца; до ~2 недель |
| Похожесть артистов/треков | Воскресенье |
| Похожесть пользователей | Не документирована; зависит от нестабильного Spark |
| Плейлисты | Понедельник (недельные) и утро (дневные) |
| Export | Асинхронно; архив ~30 дней |

Источник: [Data Update Intervals](https://github.com/metabrainz/listenbrainz-server/blob/master/docs/general/data-update-intervals.rst).
На 2026-12-06 сам сайт предупреждает, что статистика и недельные плейлисты
нестабильны ([Growing pains, 2026-08-19](https://blog.metabrainz.org/2026/08/19/growing-pains-an-update-on-the-listenbrainz-service-status/)).

Cold start:

- Новый аккаунт: истории нет, `stats` и CF возвращают `204`; `similar-users`
  пуст или отсутствует. Это не ошибка и не «ноль прослушиваний».
- CF требует обученной модели (`last_updated`, `model_id`); до этого
  рекомендации недоступны.
- Backdated import сразу меняет историю и count, но статистика отстаёт.
- `lb-radio/artist` и `lb-radio/tags` строятся от seed/tag и не требуют
  личной истории; проверены без токена, поэтому годятся для первого запуска.
- Fallback: локальные `media.recommendations`, автопродолжение, поиск
  провайдера; не показывать пустой экран как доказательство отсутствия вкуса.

## Живые пробы 2026-12-06

Запросы только на чтение, без токена, `User-Agent: Mediadeka/0.1 ( https://github.com/starsinc1708/mediadeka )`.

| Запрос | Результат |
|---|---|
| `/1/search/users?search_term=rob` | `200` |
| `/1/user/rob/listens?count=1` | `200`, listen с `recording_msid` и MBID |
| `/1/user/rob/playing-now` | `200`, `count: 0` |
| `/1/user/rob/listen-count` | `200`, `220287` |
| `/1/user/rob/similar-users` | `200` |
| `/1/stats/user/rob/artists?range=week&count=1` | `204` |
| `/1/stats/user/rob/artists?range=all_time&count=1` | `200` |
| `/1/cf/recommendation/user/rob/recording?artist_type=top&count=2` | `200`, `model_id` |
| `/1/lb-radio/artist/{mbid}?mode=easy&max_similar_artists=2&max_recordings_per_artist=2&pop_begin=0&pop_end=100` | `200` |
| `/1/lb-radio/tags?tag=rock&operator=OR&pop_begin=0&pop_end=100&count=3` | `200` |
| `/1/explore/lb-radio?prompt=radiohead&mode=easy` | `401` |
| Labs `/similar-artists/json?...` | `200` |

Записи (`validate-token`, `submit-listens`, feedback, playlists, export) не
проверялись: нет разрешённого профиля.

## Существующие фикстуры HTTP-клиента

Ниже перечень сценариев, а не новый прогон на текущем SHA. Сценарий
панели (200 с пустым массивом, 204, ошибка с сохранённым снимком, успешный
повтор) остаётся частью отложенной приёмки TIM-71.

Существующие:

- `integrations::scrobble::tests::listenbrainz_validates_and_sends_only_credited_listens_with_a_timestamp`
  — заголовок `Authorization: Token token`, `GET /1/validate-token`,
  `playing_now` без `listened_at`, `single` с `listened_at`, пустой альбом
  опущен.
- `integrations::scrobble::tests::protocol_errors_do_not_expose_server_echoes`
  — неверный токен и `503` без эха тела.
- `integrations::tests::windows::windows_shared_queue_submits_only_audible_listens_to_both_services`
  — `#[ignore]`, требует libmpv/WASAPI и аудиофикстуру.

Реализованные loopback-проверки `integrations::listenbrainz::tests`:

- `validation_sends_explicit_user_agent_and_token` — `User-Agent`, `Token`,
  `valid`/`user_name`;
- `now_playing_omits_the_timestamp_and_scrobble_keeps_it` — payload, MBID,
  `music_service`, отсутствие `listened_at` у now playing;
- `import_splits_payloads_and_keeps_every_timestamp` — 1001 listen, два запроса,
  `listen_type = import`, сохранённый `listened_at`;
- `authentication_failure_is_reported_as_revoked` — `401`;
- `http_errors_are_typed` — `403 → Revoked`, `400 → Rejected`,
  `503 → Status(503)`;
- `rate_limit_uses_the_reset_header_without_waiting` — `429` и
  `X-RateLimit-Reset-In`;
- `retry_after_accepts_seconds_and_http_date` — число и HTTP-date;
- `history_lookup_reads_a_page_and_encodes_the_user` — путь, `count`, `min_ts`,
  MBID, listen без метки отброшен, публичное чтение без `Authorization`;
- `not_computed_is_not_an_empty_taste` — CF/radio/lookup `204 → None`;
- `empty_public_page_is_valid_data_not_an_error` — `200` пустая страница;
- `stats_distinguish_not_computed_from_empty_data` — `204 → None`, `200` строки,
  `artist_name` не подменяет `recording_name`;
- `recommendations_and_radio_keep_only_known_identifiers` — CF, `lb-radio`
  artist/tag;
- `latest_import_and_listen_count_use_public_reads` — GET без токена, POST с
  токеном;
- `playing_now_returns_metadata_without_a_timestamp` — `PlayingNow`;
- `import_requires_a_connection_and_honours_cancellation` — `NotConnected`,
  `Cancelled`;
- `submissions_accept_exactly_one_listen` — `single` и `playing_now`
  отклоняют пустой и множественный список;
- `debug_redacts_the_token` — `[redacted]` без токена;
- `a_missing_token_is_not_connected_not_revoked` — `NotConnected`;
- `feedback_is_a_write_with_the_selected_rating` — оба feedback endpoint;
- `cancellation_is_reported_before_any_wire_request` — отмена до сети.

Остаются `proposed`: страницы `user-listens` по `max_ts`, `explore/lb-radio`,
export, удаление listen и живой профиль.

## NOT VERIFIED

- Реальные заголовки паузы при `429` и их применение SQLite-worker в
  приёмочном сценарии; парсинг заголовков в клиенте уже присутствует.
- Успешный ответ `GET /1/explore/lb-radio` и грамматика `prompt`: без токена
  получен только `401`.
- Требует ли `POST /1/player/` авторизации на практике.
- Дословная формулировка CC0 в ToS (страница рендерится JavaScript).
- Блокировка именно Mediadeka из-за `ureq` User-Agent; официальный риск
  подтверждён, собственный отказ не воспроизводился.
- Наличие приватного режима истории; найдены только заявления об отсутствии.
- Поведение статистики и CF в момент проверки (сайт предупреждает о
  нестабильности).
- Точные квоты export и поведение при повторном запросе во время pending.
- Любая запись в реальный ListenBrainz.

## Риски

- Блокировка по User-Agent или IP затрагивает и скробблинг, и чтения.
- Публичная история: ошибка согласия необратима для уже отправленных данных.
- `stats`/CF могут быть `204` или устаревшими; нельзя выдавать это за пустой
  вкус или нулевую статистику.
- CF и Labs могут изменить схему без версии.
- Без MBID качество сопоставления и дедупликация хуже; без `msid` нельзя
  удалить конкретный listen.
- Дубли при параллельной отправке из другого клиента.
- Лимит 1 rps не позволяет параллельные prefetch-и; чтения должны быть
  инкрементальными.

## Ссылки

- [API index: auth, rate limit, User-Agent](https://listenbrainz.readthedocs.io/en/latest/users/api/index.html)
- [Core](https://listenbrainz.readthedocs.io/en/latest/users/api/core.html) ·
  [JSON](https://listenbrainz.readthedocs.io/en/latest/users/json.html) ·
  [Exports](https://listenbrainz.readthedocs.io/en/latest/users/api/export.html)
- [Statistics](https://listenbrainz.readthedocs.io/en/latest/users/api/statistics.html) ·
  [Recommendations](https://listenbrainz.readthedocs.io/en/latest/users/api/recommendation.html) ·
  [Recordings/feedback](https://listenbrainz.readthedocs.io/en/latest/users/api/recordings.html)
- [Playlists](https://listenbrainz.readthedocs.io/en/latest/users/api/playlist.html) ·
  [Social](https://listenbrainz.readthedocs.io/en/latest/users/api/social.html) ·
  [Player](https://listenbrainz.readthedocs.io/en/latest/users/api/player.html)
- [Data update intervals](https://github.com/metabrainz/listenbrainz-server/blob/master/docs/general/data-update-intervals.rst)
- [User-Agent blocking, 2026-08-24](https://blog.metabrainz.org/2026/08/24/blocked-listenbrainz-services-user-agent-strings/)
- [Service status, 2026-08-19](https://blog.metabrainz.org/2026/08/19/growing-pains-an-update-on-the-listenbrainz-service-status/)
- [Privacy discussion](https://community.metabrainz.org/t/any-plans-to-give-listenbrainz-users-control-over-their-listen-data-privacy/421566)
- [Labs datasets](https://labs.api.listenbrainz.org/) ·
  [Community OpenAPI](https://github.com/rain0r/listenbrainz-openapi)

## Связи

- [Персонализация](../media/personalization.md) — единый контракт и очередь.
- [Контракт провайдеров](provider-contract.md) — LB не провайдер аудио.
- [HTTP-транспорт](http-transport.md) — бюджет, cooldown, повтор.
- [Учётные данные](../security/credentials.md) — vault и `credential_ref`.
- [Рекомендации](../media/recommendations.md) — потребитель CF/радио.
- [История прослушивания](../media/listening-history.md) — локальная
  статистика, не подменяется удалённой.
