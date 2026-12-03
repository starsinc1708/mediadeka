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
depends_on:
  - architecture.module-boundaries
  - architecture.model
  - integrations.http-transport
used_by:
  - integrations.authentication
  - integrations.opensubsonic
  - gui.interaction
  - quality.user-actions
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
- Для видимости и списка скрытий тестовый процесс Windows использует только
  loopback. Он проверяет маршруты, форму записи, ответ о смене видимости,
  обогащение списка, оба ответа об отмене и отказ при несовпадении профиля.
  Сетевой контракт основан на открытом коде независимого клиента. Эти
  проверки не подтверждают работу записи на сервере Яндекс Музыки.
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
