---
id: research.local-first-providers
status: proposed
type: research
sources:
  - app2/src/providers/spotify/radio.rs
  - app2/src/providers/spotify/playlist.rs
  - app2/src/providers/spotify/metadata.rs
  - app2/src/providers/yandex/station.rs
  - app2/src/model/provider.rs
  - app2/src/model/reference.rs
  - app2/src/music/station/recommendations.rs
  - app2/src/music/recommendations/radio.rs
  - app2/src/music/recommendations/wave.rs
  - app2/src/ui/home/mix/radio.rs
depends_on:
  - integrations.provider-contract
  - research.provider-extensions
---

# Spotify & Yandex Music

10 декабря 2026. Часть [Local-first Intelligent Music Library](local-first-library.md). [Полный отчёт Linear](https://linear.app/timofey-argus/document/mediadeka-research-spotify-and-yandex-music-0b9ab19e5825). Сравнение кода в основном по PR #113 `7a21f3a1`; предложения не являются поставленной реализацией.

| Сценарий | Подтверждено | Не подтверждено |
| --- | --- | --- |
| Spotify: списки пользователя | [Официальные Web API изменения 02/2026](https://developer.spotify.com/personal/documentation/web-api/references/changes/february-2026) и [уточнение 12/2026](https://developer.spotify.com/personal/documentation/web-api/references/changes/december-2026): доступный плейлист пользователя не требует роли владельца или соавтора; действует авторизация и видимость | Текущая реализация librespot не эквивалентна Web API. Живой доступ к конкретному списку и фактически выданные права не проверены |
| Spotify: радио | Код строит snapshot из непубличного источника; [Recommendations deprecated](https://developer.spotify.com/business/documentation/web-api/reference/get-recommendations) | Публичный native Radio, live artist/album seed, refill и feedback не подтверждены |
| Яндекс Музыка | Код коллекций и station хранит/обрабатывает session/batch и реакции; [описание Моей волны](https://yandex.ru/support/music/ru/my-wave-and-recommendation) | [Неофициальная библиотека](https://github.com/MarshalX/yandex-music-api) и пользовательский продукт не доказывают сторонний grant/стабильность; [условия](https://yandex.ru/legal/music_termsofuse/ru) на проверку владельцем |
| Нативное воспроизведение | WORK-STATUS PR #113: Soloist запуск/пауза на `e1cef6a3`, FLAC/пауза/лирика Яндекса на `08a2d660` | Не доказывает доступ к радио, Spotify Connect, массовые операции, права на данные и поведение релизного пакета |

[Spotify объявил обновление 8 декабря](https://developer.spotify.com/blog/2026-12-08-updates-to-spotify-for-developers); для существующих разработчиков он указывает 07.01.2027, для новых — с регистрации. [Опубликованная policy](https://developer.spotify.com/personal/documentation/policy) описывает ограничения профилирования, ML, интеграции с другим контентом и удаление personal data после отключения. Не объявлять общий юридический статус, индивидуальные соглашения и применимую редакцию проверяет владелец. `OWNER_REVIEW_REQUIRED` для широкого использования платформенных данных и сценариев смешивания. Успешный тест API не заменяет проверку разрешения.

**TIM-187/122/188/70:** adapter capability ∩ разрешение ∩ scopes ∩ account/device/region ∩ health. Состояния Unknown, Denied, Available, TemporaryFailure; отдельно seed, вид ответа и feedback. Уважать Retry-After и квоту в существующем rate limiter; coalesce, bounded page budgets, проверка версии аккаунта после завершения. Не обходить 401/403/429 другим endpoint; отменённый или частичный проход не удаляет старые данные. UI разделяет Mediadeka Wave, Яндекс и Spotify; локальная волна — отдельная команда. Проверить отказ/отзыв/отмену/второй профиль на fixtures; живой smoke только в подтверждённой разрешённой категории.

## Spotify Personal: уточнение контрактов · TIM-187/188

[Декабрьский changelog](https://developer.spotify.com/personal/documentation/web-api/references/changes/december-2026)
переименовывает Development Mode в Personal и возвращает в его Web API
пакетные методы `GET /albums`, `GET /artists`, `GET /tracks`. Это чтение
метаданных, не разрешение на воспроизведение или нативное радио. Официальный
`GET /playlists/{playlist_id}/items` может читать доступные плейлисты
других пользователей. [Spotify отдельно указывает](https://developer.spotify.com/personal/documentation/web-api/concepts/playlists#public-private-and-collaborative-status),
что выдача позиций плейлистов самого Spotify возвращает 404. Позиция Web API
может содержать `item: null` или [локальный объект без каталожного ID](https://developer.spotify.com/personal/documentation/web-api/concepts/playlists#local-files);
для `null` документация предлагает пропустить объект.

**SOURCE, `13046df6`:** Mediadeka читает плейлисты по ID через привязанную
сессию librespot (`/playlist/v2/playlist/{id}`), не через этот Web API. Код не
проверяет владение или соавторство локально; доступ остаётся решением
сервера. Для гидратации позиций используется protobuf-пакет extended metadata,
а не пакетные REST-методы Personal.

**FIXTURE:** синтетическая страница protobuf закрепляет сохранение порядка,
повторного вхождения и позиций с `spotify:local:` и пустой строкой `uri`.
Эти позиции не воспроизводятся и не становятся каталожными ID. Для `Item`
поле `uri` обязательно: отсутствие поля даёт ошибку разбора всей страницы,
а не удаление позиции. Ни один из этих случаев не проверяет JSON `item: null`.
Новых сетевых запросов, разрешений или маршрутов воспроизведения этот срез
не добавляет. **LIVE не проверен.**

## Сверка текущей ветки · TIM-187

База сверки: `ce7167bf`. Ни одна строка `SOURCE` ниже не подтверждает права,
аккаунт или работу endpoint. Ранее описанные проверки Soloist и проигрывания
FLAC относятся к звуку, не к радио.

| Поверхность | SOURCE: что делает Mediadeka | FIXTURE / LIVE |
| --- | --- | --- |
| Spotify по треку или артисту | `track_radio=true`, `station=false`. Контекстный адаптер принимает конкретный ID записи или артиста, читает идентификатор возвращённого плейлиста и загружает конечный снимок. Повторный выбор из снимка в клиенте не создаёт нативную сессию, refill или station feedback. Нужны сохранённая сессия librespot и допуск текущего cooldown `FEED`; загрузка ограничена 20 с. `personal_mix` распознаёт уже существующие персональные полки; публичный endpoint Recommendations этот путь не вызывает. | Синтетический парсер проверяет, что выбирается именно возвращённый плейлист. Существующие Windows live-тесты требуют подключённого профиля и в этой сверке не запускались. |
| Яндекс Музыка по треку/артисту и «Моя волна» | `track_radio=true`, `station=true`. `start` создаёт Rotor-сессию и отправляет `radioStarted` до возврата первого результата, даже если пользователь ещё не услышал звук. Пополнение требует ту же сессию и получает до 40 последних идентификаторов; парсер оставляет до трёх доступных записей, пропуская дубли. Нативный feedback использует session и batch. | Фикстуры парсера проверяют фильтрацию, пустое/завершённое состояние и замену session. `Saved` не восстанавливает Yandex Rotor, а синтетическая партия TIM-115 начинается после транспорта. Разрешённый живой запуск/продолжение и отправка реакций не проверены. |
| Альбом, плейлист или коллекция | Контекстная кнопка строит не более трёх отдельных track seeds по действительно доступным строкам выбранной площадки. Это не обращение к нативному album-radio API и не доказательство поддержки альбомной станции. | Сверка исходников; живой сценарий не проверен. |
| Локальная волна Mediadeka | Выбирает локальные файлы и ранжирует их без провайдерских запросов; это отдельный источник, не эквивалент Spotify Radio или «Моей волны». При `start_on` оставляются только станции выбранного провайдера; пустое множество не переводит запуск в локальный Wave. | Сверка исходников; существующие тесты локальной волны не доказывают работу платформенных станций. |

`has_radio_connections()` подтверждает только наличие подключённого
адаптера с `track_radio`. Доступность конкретного варианта определяется
отдельно: проверяется seed, аккаунт, отзыв и актуальность привязки после
чтения. При отсутствии допустимого источника нет обязательного запроса
к другому аккаунту или замены результата локальной волной. В режиме Saved
можно читать доступный снимок Spotify по той же привязке; в Live общий
контракт `can_show_cached` допускает сохранённый снимок при отдельных
временных ошибках или недостающих/истёкших credentials. Снимок не означает
восстановленный живой доступ; `Rejected`, `Revoked` и `Cancelled` не
разрешают подмену результатом кэша. В текущем коде нет полной матрицы
допуска `binding × tier × seed × purpose` и не доказано согласие на
сетевой эффект Yandex Rotor только наличием аккаунта.

Эта итерация офлайн: существующий тест модели объявленных возможностей
подтвердил различие `track_radio`/`station`; проверка синтаксиса Yandex seed
не даёт сведений о реально выданных разрешениях. Приёмка TIM-187 остаётся
открытой. До теста с владельцем требуется явно подтвердить аккаунт,
назначение данных и операции; запуск Rotor нельзя включить в read-only
smoke. Не делать повтор через другие маршруты при отказе и не считать
ответ «доступно» универсальным для других профилей или изданий.
