---
id: integrations.provider-contract
status: implemented
type: architecture
sources:
  - app2/src/providers.rs
  - app2/src/providers/catalog.rs
  - app2/src/providers/streams.rs
  - app2/src/providers/opensubsonic.rs
  - app2/src/providers/playlist_edit.rs
  - app2/src/providers/yandex/playlist_visibility.rs
  - app2/src/providers/yandex/suppression.rs
  - app2/src/providers/yandex/streams.rs
  - app2/src/providers/yandex/uncensored.rs
  - app2/src/providers/yandex/ai_credits.rs
depends_on:
  - architecture.module-boundaries
  - architecture.model
  - integrations.http-transport
used_by:
  - integrations.authentication
  - integrations.opensubsonic
  - media.recommendations
  - gui.interaction
  - quality.user-actions
related:
  - media.desktop-sound
---

# Контракт провайдеров

## Responsibility

Единый набор операций площадки: вход, восстановление, каталог, поиск,
плейлисты, избранное, поток, обложки, тексты.

## Contracts

```rust
pub fn sign_in(
    provider: ProviderId,
    input: LoginInput,
    cancelled: &AtomicBool,
    prompt: impl Fn(LoginPrompt),
) -> Result<Session, ProviderError>;

pub fn restore(
    provider: ProviderId,
    previous_profile: &Profile,
    credentials: &mut Credentials,
    cancelled: &AtomicBool,
) -> Result<Session, ProviderError>;

pub(crate) fn renew(
    session: &mut Session,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError>;

pub(crate) enum StreamOffer {
    Full(DirectStream),
    OpenSubsonic(Box<OpenSubsonicStream>),
    Preview,
}
```

## Invariants

- Проверка отмены до и после каждого сетевого шага, включая Jellyfin
  `restore`, `home` и `track_stream`; ожидание бюджета и `Retry-After`
  прерывается отменой.
- Ошибки типизированы (`ErrorKind`): `Network`, `Unavailable`, `Expired`,
  `Rejected`, `Revoked`, `InvalidResponse`, `Cancelled`, `InvalidInput`.
- Отказ одной площадки не блокирует остальные.
- Восстановление возвращает `Session` с профилем, capabilities и credentials.
- Ротированный грант записывается в `credentials` до вторичной проверки
  профиля; см. [авторизацию](authentication.md).
- Потоковые URL не сохраняются в модели плейлиста. Секретные per-file
  заголовки потока передаются отдельно от URL и не сериализуются.
- Home и поиск Jellyfin запрашивают `MediaType=Audio` для плейлистов, поэтому
  видеоплейлисты не попадают в музыкальную медиатеку.
- OpenSubsonic возвращает объект авторизованного запроса оригинала для
  настольного ретранслятора. Плейлисты и избранное сервера доступны для
  чтения. [Контракт OpenSubsonic](opensubsonic.md).

### Запись в плейлист

`playlist_edit::supports_append` разрешает добавление для Spotify, Яндекс Музыки, YouTube Music и Jellyfin. Выбор назначения и операции адаптера используют эту проверку. `playlist_edit::writable` публикует только проверенные назначения подключённого профиля. Spotify сверяет владельца или подтверждённое совместное редактирование и использует OAuth с правами изменения плейлистов. Яндекс Музыка сверяет владельца и передаёт серверную ревизию. YouTube Music проверяет редактируемый заголовок, Jellyfin — разрешение `CanEdit`. При добавлении используется подтверждённый идентификатор трека на выбранной площадке. Запросы записи выполняются без автоматического повтора. Ошибка чтения одной площадки допускает выбор доступных назначений остальных.

Плейлисты SoundCloud доступны для чтения. Обновление массива `tracks` через `PUT` может перезаписать изменения, сделанные другим клиентом после чтения плейлиста. Публичный контракт не описывает условную запись по ревизии или атомарное добавление трека. [Спецификация SoundCloud OpenAPI](https://github.com/soundcloud/api/blob/master/openapi/api.yaml).

### Настройки плейлистов и рекомендаций Яндекс Музыки

Перед использованием настроек адаптер сверяет UID из `/account/status` с
подключённым профилем. Видимость доступна у собственного плейлиста, когда
сервис подтвердил владельца, номер плейлиста и одно из значений `private`
или `public`. Системные и рекомендательные плейлисты исключены. Смена
видимости перечитывает плейлист и отправляет `value` на
`POST /users/{uid}/playlists/{kind}/visibility` без автоматического
повтора. Успех требует ответа с конкретным плейлистом и запрошенной
видимостью. При совпадении с текущим значением повторная запись не нужна.
[Справка Яндекс Музыки](https://yandex.ru/support/music/ru/collection/playlists-and-uploading) ·
[Исходный код независимого клиента](https://github.com/MarshalX/yandex-music-api/blob/main/yandex_music/_client/playlists.py#L205-L236).

Списки скрытий читаются независимо через
`GET /users/{uid}/dislikes/{tracks|artists}`. Треки дополняются названиями
из каталога отдельными запросами. Валидный ID остаётся доступен для отмены,
даже если в каталоге нет метаданных. `POST /users/{uid}/dislikes/{tracks|artists}/remove`
отправляет `track-ids` или `artist-ids` без автоматического повтора. Для
трека успех подтверждается номером ревизии, для исполнителя строкой `ok`.
Событие `dislike` в сессии «Моей волны» остаётся самостоятельным
действием станции. Адаптер читает сохранённые отметки у сервиса.
[Исходный код независимого клиента](https://github.com/MarshalX/yandex-music-api/blob/main/yandex_music/_client/likes.py#L404-L613).

### Предпочтение версий без цензуры

Адаптер Яндекс Музыки сопоставляет исходный ID трека с подтверждённым ID
альтернативной записи в собственном каталоге Яндекса. Сопоставление направлено
от исходной записи. Составной ID `трек:альбом` проверяется целиком, для поиска
используется часть с ID трека. Само сопоставление состоит из числовых ID
и не изменяет идентификаторы очереди. При отсутствии подтверждённой пары
приложение использует исходную запись.

При разрешении альтернативы адаптер сверяет UID из `/account/status` с
подключённым профилем, проверяет подписку и использует обычный потоковый
протокол Яндекс Музыки. Запросы статуса аккаунта, потоковых предложений и
дескрипторов используют общий срок, заданный проигрывателем. Нужен полный
поток с разрешённого адреса Яндекса. Ошибка, истечение срока или доступность
только предпросмотра оставляют возможность обычного воспроизведения.
Mediadeka использует только вручную подтверждённые ID и не загружает список
или аудио FckCensorData.

В FckCensorData `tracksStorages[].tracks` хранит переадресации на файлы.
Даже числовое значение подставляется в `urlTemplate` для получения файла.
Коммит `32ff7645` добавил запись «Грязь» ЩЕНКИ с подменой трека `149665384`
файлом; коммит `83c4bc31` направил `149360077` на тот же файл.
В Яндекс Музыке оба ID относятся к записи «Грязь» исполнителя ЩЕНКИ
(artist ID `6721519`, длительность `188870` мс) на релизах «Сублимация»
и «ЩЕНКИ: Хиты». Обе записи доступны в каталоге и помечены `explicit`.
С действующим Яндекс Плюсом адаптер получил оба полных `flac-mp4`
потока. Декодирование в моно PCM 8 кГц дало 188875 мс и одинаковые
отсчёты на всей длине, поэтому эта пара в рабочий список не входит.
Для `151855578` из второй переадресации разрешённый запрос полного потока
вернул отказ. Рабочий список пуст. В локальном тесте Windows используются
синтетические дорожки.
[Запись FckCensorData](https://github.com/Hazzz895/FckCensorData/blob/10187b7af56f311fe141a3c9b75483798bf0f589/list_v2.json#L3119-L3121) ·
[Добавление файла](https://github.com/Hazzz895/FckCensorData/commit/32ff7645e4af33ee45ac0100a78c5cedbe820001) ·
[Добавление переадресации](https://github.com/Hazzz895/FckCensorData/commit/83c4bc31521dd111c296a3f92405c9a8a549338c) ·
[Исходная запись](https://music.yandex.ru/album/41194644/track/149360077) ·
[Кандидат в каталоге](https://music.yandex.ru/album/41329625/track/149665384).

FckCensor распространяет код аддона под MIT. В отдельном репозитории
FckCensorData лицензия не указана. Mediadeka ссылается на него как на
источник кандидатов и не включает его список, код или аудиофайлы.
[Лицензия FckCensor](https://github.com/Hazzz895/FckCensor/blob/64ccdfc714d780bd1fc4497ff63427443c1b150a/LICENSE) ·
[Репозиторий FckCensorData](https://github.com/Hazzz895/FckCensorData/tree/10187b7af56f311fe141a3c9b75483798bf0f589).

### Маркировка ИИ в Яндекс Музыке

`GET /tracks/{id}/credits` читает публичные сведения о конкретном треке
с `Accept-Language: ru`. Адаптер проверяет ID целиком и передаёт в запросе
часть с номером трека. OAuth, профиль слушателя и данные его очереди
в запрос не передаются. Чтение подчиняется общему лимиту Яндекс Музыки,
отмене и сроку, заданному вызывающей задачей.

Подтверждённое использование ИИ определяется по точному полю
«Использование ИИ» и значению «Трек полностью создан с использованием ИИ»
или «Трек частично создан с использованием ИИ». Оба значения отмечают
раскрытие правообладателя. Поле с формулировкой «Возможно», отсутствие,
другие формулировки и противоречивые значения не подтверждают генерацию.
Неверный формат или ошибка запроса возвращают ошибку адаптера. Политика
фильтра проверяет только положительный результат. [Правила Яндекс Музыки](https://yandex.ru/support/music/ru/content-requirements/rules).

Публичные ответы проверены на [подтверждённой записи](https://api.music.yandex.net/tracks/153486797/credits),
[предположительной отметке](https://api.music.yandex.net/tracks/154484603/credits)
и [записи без отметки](https://api.music.yandex.net/tracks/149360077/credits).
[Политика рекомендаций](../media/recommendations.md#антислоп).

## Implementation

- `app2/src/providers.rs`
- `app2/src/providers/spotify.rs`
- `app2/src/providers/yandex/`
- `app2/src/providers/youtube/`
- `app2/src/providers/soundcloud/`
- `app2/src/providers/jellyfin.rs`
- `app2/src/providers/opensubsonic.rs`
- `app2/src/providers/streams.rs`

## Verification boundary

- Управляемые HTTP-ответы (loopback fixtures) проверяют клиент: 429/503 с
  `Retry-After`, 401 с refresh, пагинацию, отмену, таймауты и отсутствие
  повтора неидемпотентных операций.
- Локальный HTTP-стенд проверяет маршруты видимости и скрытий, форму записи,
  ответ о смене видимости, обогащение списка, оба ответа об отмене и отказ
  при несовпадении профиля. Для недоступной записи адаптер сохраняет ID и
  признак недоступности. Подпись формирует интерфейс на текущем языке.
- На разрешённом тестовом аккаунте Яндекс Музыки код приложения подтвердил
  оба направления смены видимости собственного плейлиста, исключение чужого
  публичного плейлиста, чтение списка дизлайков и отмену отметки трека и
  исполнителя. После каждой записи отдельный запрос к сервису проверял
  фактическое состояние. Плейлист в конце приватный, списки дизлайков
  совпадают с исходными.
- Живые Spotify, YouTube Music, Яндекс Музыка, SoundCloud, Last.fm,
  ListenBrainz, Genius и Jellyfin не запускаются без разрешённых тестовых
  профилей. TorrServer отсутствует в продуктовой спецификации и дереве
  исходников; сценарий к Mediadeka не применяется.
- Отчёт о статусе живой проверки ведётся в `docs/AUDIT-2026-12-01.md`.

## Constraints

- Провайдер не импортирует GPUI и экраны.
- Прямые зависимости `providers` ограничены `localization`, `model`, `profile`, `telemetry`.
  Гейт `cargo xtask quality --architecture` проверяет allowlist.
- Внешние DTO остаются внутри адаптера. Общие типы берутся из `model`.
- Вызывающий код читает credentials из хранилища и передаёт их адаптеру.
- Вход SoundCloud на macOS использует очередь заданий провайдера. GPUI-окно
  и обработчик WKWebView принадлежат модулю `ui`. Токен из защищённого cookie
  проверяется через контракт SoundCloud по тем же правилам, что и при API-вызовах.
