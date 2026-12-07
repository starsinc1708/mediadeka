---
id: research.device-sync
status: proposed
type: research
sources:
  - app2/src/storage.rs
  - app2/src/storage/space_view.rs
  - app2/src/storage/playlists.rs
  - app2/src/storage/history.rs
  - app2/src/storage/likes.rs
  - app2/src/storage/queue_resume.rs
  - app2/src/storage/local_changes.rs
  - app2/src/playback/queue_resume.rs
  - android/app/src/main/java/io/github/starsinc1708/mediadeka/LocalLibrary.kt
  - android/app/src/main/java/io/github/starsinc1708/mediadeka/MainActivity.kt
depends_on:
  - persistence.database
  - security.credentials
  - media.shared-listening
  - media.listening-history
related:
  - media.musicscope-scope
  - media.smart-playlists
  - media.local-library
  - research.provider-extensions
  - research.musicscope-composition
---

# TIM-140: threat model и стратегия экспорта Mediadeka Sync

## Вопрос и критерии

Нужно синхронизировать пользовательские данные между настольными
устройствами и Android, не превращая сервер Mediadeka в обязательный
центральный сервис и не теряя данные при одновременном редактировании.

Критерии:

- credentials, аудио и производные кэши не покидают устройство;
- пользовательские плейлисты, настройки, лайки и история не теряются;
- конфликт разрешается детерминированно и объяснимо;
- отключённое устройство не блокирует остальные;
- нет обязательного аккаунта Mediadeka;
- MIT-совместимые зависимости;
- Android не требует полной переделки локального каталога.

## Что уже есть

| Данные | Где | Синхронизируется сейчас |
| --- | --- | --- |
| Аккаунты, профили, `startup`, `account_source` | `app2/src/storage.rs` | нет; credentials в vault |
| Локальные плейлисты, папки, M3U | `app2/src/storage/playlists.rs` | нет |
| Умные плейлисты | `app2/src/storage/smart_playlists.rs` | нет |
| История и статистика | `app2/src/storage/history.rs`, `listening_stats.rs` | нет |
| Лайки, pending intents | `app2/src/storage/likes.rs` | только площадка |
| Закрепления, `space_view`, панель | `app2/src/storage/pins.rs`, `space_view.rs`, `panel.rs` | нет |
| Очередь и позиция | `app2/src/storage/queue_resume.rs`, `playback/queue_resume.rs` | локально |
| Локальная медиатека | `app2/src/music/library/local.rs` | нет; путь устройства |
| Android каталог | `android/.../LocalLibrary.kt` | читает `MediaStore` при старте; SQLite-профиля нет |
| Совместное прослушивание | `v2-docs/media/shared-listening.md` | только LAN-комната, не данные |

Android сейчас не имеет локальной БД пользовательских плейлистов/истории:
`LocalLibrary.read` строит каталог из `MediaStore`, а `MainActivity` держит
состояние в памяти. Поэтому «синхронизация между устройствами» для Android —
это не только транспорт, но и новое локальное хранилище.

## Классы данных

| Класс | Примеры | Решение |
| --- | --- | --- |
| Секреты | OAuth refresh, cookies, API keys, vault | **никогда не синхронизировать**; вход на каждом устройстве |
| Производные кэши | `music_snapshot`, `home_cache`, обложки, аудиокэш, `library_projection` | **не синхронизировать**; пересобрать локально |
| Локальная медиатека | пути, folder scan, локальные файлы | **не синхронизировать**; путь и доступность устройства |
| Пользовательские данные | плейлисты, папки, smart playlists, pins, `space_view`, настройки | **синхронизировать** |
| История/статистика | play events, накопления, taste profile | **синхронизировать append-only**, агрегаты пересчитывать |
| Площадочные данные | Spotify/Jellyfin лайки и плейлисты | источник истины — площадка; синхронизировать через её API |
| Очередь/вывод | queue, position, device, volume | **устройство-локально**; не переносить автоматически |
| Совместное прослушивание | LAN-комната, TLS, одноразовый код | отдельный протокол; не путать с sync |

## Матрица вариантов

| Вариант | Merge | Инфраструктура | Приватность | Стоимость | Риск | Решение |
| --- | --- | --- | --- | --- | --- | --- |
| A. Export/import профиля | нет; заменяет | файл/архив | высокая | 3–5 дней | ручной конфликт, простой | **GO, первый шаг** |
| B. User-owned target (WebDAV/S3/Nextcloud) + change log | LWW/op-log | внешнее хранилище пользователя | высокая, E2EE | 4–6 недель desktop | конфликты, секреты, мобильный клиент | **GO после дизайна** |
| C. CRDT-документ (Automerge) для пользовательских данных | сильный CRDT | синк-протокол | высокая | 6–10 недель | второй store, миграция, Rust API | **пилот, не вся БД** |
| D. `cr-sqlite` / `sqlite-sync` на всей БД | CRDT SQLite | расширение/сервер | зависит | 8–12 недель | схема, triggers, FTS, STRICT, 2,5× запись | **NO-GO** |
| E. Syncthing всего профиля | файловый | P2P | средняя | 1–2 недели | SQLite + конфликтные копии, нет merge | **NO-GO** |
| F. Центральный сервис Mediadeka | серверный | новый сервер | низкая без E2EE | 3–6 месяцев | стоимость, доверие, аккаунт | **NO-GO сейчас** |
| G. Только площадочные API (OpenSubsonic/Jellyfin) | серверный | существующий сервер | зависит от сервера | 1–2 недели | не покрывает локальные данные | **частичный GO** |
| H. P2P (iroh/QUIC) | op-log/CRDT | relay/hole-punching | высокая | 8–12 недель | NAT, ключи, мобильный фон | **NO-GO сейчас** |

## Reference-реализации

### Joplin

Joplin (AGPL-3.0, HEAD `00e31b7a969a1c67b948a90cf3712d036522ea02`)
синхронизирует заметки через независимый файловый интерфейс: Joplin Cloud,
Nextcloud, S3, WebDAV, Dropbox, OneDrive, локальный файл. E2EE включается
вручную, мастер-ключ защищён паролем и синхронизируется на другие устройства;
без пароля данные не читаются. Это хороший пример user-owned target и
E2EE, но код AGPL — только reference.

### Actual Budget

Actual (MIT, HEAD `392e63ee5e781f371046fa23ee345d18357de960`) — local-first
финансовый клиент с синхронизацией; пакет `@actual-app/crdt` содержит
protobuf-сообщения и CRDT-логику, общую для клиента и сервера. Это
доказывает, что CRDT-подход для пользовательских данных реален, но Actual
имеет собственную модель и сервер; переносить его на SQLite-профиль
Mediadeka нельзя без отдельного слоя.

### CRDT/SQLite

- Automerge `0.12.0` (MIT, HEAD `4d522589cf4b4bfff01db2789861d535a71c3ccf`)
  — JSON-like CRDT, синк-протокол, Rust core; Rust API низкоуровневый,
  рекомендуется `autosurgeon`. Подходит для документа настроек/плейлистов,
  не для всей реляционной БД.
- `cr-sqlite` (MIT, HEAD `43ab94cac537d080aac7cb7628a435c02ee9e268`)
  — loadable SQLite extension, CRR-таблицы, `crsql_changes`; вставки в CRR
  примерно в 2,5 раза медленнее обычных, чтения не меняются. Требует
  первичных ключей и изменения схемы; конфликтует с текущими triggers,
  FTS, `STRICT` и append-only миграциями.
- `sqlite-sync` (Apache-2.0, HEAD `b0401357681bdcc355d01db4577aaf4aeabd7359`)
  требует SQLite Cloud/PostgreSQL/Supabase и сетевой слой; это не локальный
  P2P.
- Syncthing (MPL-2.0, HEAD `604b5e166b54a78d5d33e0d8c6aa118880a5614e`)
  синхронизирует файлы, а не записи. Живой SQLite-файл с WAL и двумя
  писателями — не сценарий Syncthing; конфликтные копии не решают merge.
- iroh (MIT/Apache-2.0, HEAD `a1947ee205ef9ba41233a14b01896a5a220a2cb3`)
  даёт QUIC, hole-punching и relay; транспорт, но не модель данных и не
  политика конфликтов.

## Архитектурное решение

### Рекомендация: не full sync, а поэтапный контур

1. **Phase 0 — переносимый экспорт/импорт.** Версионированный JSON или
   SQLite-снимок только пользовательских таблиц, без credentials, кэшей и
   локальных путей. Импорт — явная замена или слияние с отчётом. Это
   закрывает backup/переезд и не требует сети.
2. **Phase 1 — change log + user-owned target.** Отдельный append-only
   журнал операций; транспорт — WebDAV/S3/Nextcloud (как Joplin), без
   обязательного сервера Mediadeka. E2EE на уровне объектов.
3. **Phase 2 — Android.** Сначала локальная БД пользовательских данных
   (плейлисты/история/лайки), затем тот же change log. Без этого Android
   может синхронизировать только настройки, но не медиатеку.
4. **Phase 3 — P2P/CRDT.** Только если Phase 1 покажет, что конфликты
   реально мешают. iroh/Automerge — кандидаты, не обязательное решение.

### Change log (proposed)

```sql
CREATE TABLE sync_device (
    device_id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    public_key BLOB,
    created_at_ms INTEGER NOT NULL,
    last_seen_at_ms INTEGER
) STRICT;

CREATE TABLE sync_op (
    op_id TEXT PRIMARY KEY NOT NULL,
    device_id TEXT NOT NULL REFERENCES sync_device(device_id),
    seq INTEGER NOT NULL,
    entity TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    lamport INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL,
    UNIQUE (device_id, seq)
) STRICT;

CREATE INDEX sync_op_entity ON sync_op(entity, entity_id, lamport);
```

`op_id` — 32 hex/UUID, генерируется на устройстве; `seq` — монотонный номер
устройства; `lamport` — логические часы для детерминированного порядка.
Журнал не заменяет доменные таблицы: применение op пишет в обычные таблицы
в одной транзакции и обновляет курсор.

### Правила слияния

| Сущность | Правило |
| --- | --- |
| История прослушиваний | append-only union по `play_id`; дубликат с тем же ID игнорируется |
| Статистика | не синхронизировать агрегаты; пересчитывать из истории |
| Лайк | LWW по `(target, profile)`; площадка — источник истины, локальный intent — отдельно |
| Плейлист (метаданные) | LWW по `lamport`, tie-break `device_id`; удаление — tombstone |
| Состав плейлиста | add/remove ops; remove-wins, пока нет нового add с большим `lamport`; порядок — fractional index + tie-break |
| Smart playlist | LWW по правилам; состав не синхронизируется, он производный |
| Настройки | LWW по ключу; device-local ключи (аудиовыход, пути, окно) исключены |
| `space_view` / pins | LWW; допустимо устройство-локальное переопределение |
| Очередь/позиция | не синхронизировать; отдельный сценарий передачи воспроизведения |
| Локальная медиатека | не синхронизировать; путь и файл принадлежат устройству |

### Транспорт и безопасность

- **User-owned target:** WebDAV/S3/Nextcloud; объекты — зашифрованные
  `sync_op` пакеты и `sync_cursor`. Никакого обязательного сервера.
- **E2EE:** XChaCha20-Poly1305 на объект; ключ из пароля через Argon2id;
  мастер-ключ не попадает в target. Метаданные (устройство, количество)
  минимизируются.
- **Pairing:** одноразовый код/QR, X25519, подтверждение отпечатка; ключ
  устройства в vault. Отзыв устройства — новый ключ и tombstone.
- **Replay:** `op_id` + `seq` + `lamport`; старые/повторные ops
  игнорируются; подпись пакета ключом устройства.
- **Конфликты:** не «последний победил» по времени ОС (часы врут), а
  `lamport` + `device_id`; UI показывает конфликт для destructive-операций
  (удаление плейлиста, массовое удаление).
- **Секреты:** credentials не входят в sync_op; площадочные токены
  перевыпускаются на каждом устройстве. Это осознанно: синхронизация
  credentials увеличила бы ущерб от кражи target.

### Что не входит

- Синхронизация аудиофайлов и звукового кэша.
- Синхронизация очереди и текущей позиции (это отдельный playback handoff,
  не TIM-140).
- Общий сервер Mediadeka, аккаунт, облачный биллинг.
- Совместное редактирование в реальном времени (shared listening — другой
  контракт).

## Threat model

| Актив | Угроза | Мера |
| --- | --- | --- |
| Credentials, refresh tokens | кража через target/бэкап/лог | не синхронизировать; vault; no token replication; логи без секретов |
| Пользовательские данные | чтение target провайдером облака | E2EE; ключ только у устройств |
| Ключ E2EE | подбор/утечка | Argon2id, длина пароля, ротация, отзыв устройства |
| Устройство | потеря/кража | отзыв ключа, tombstone, повторное сопряжение |
| Сеть | MITM, replay, подмена ops | TLS 1.3, подпись пакета, `op_id`/`seq`, монотонные часы |
| Локальная сеть | постороннее устройство в LAN | не использовать broadcast; pairing по коду; TLS; отказ от доверия подсети |
| Провайдер | другой аккаунт того же провайдера | ключ `(provider, profile_id)`; не сливать данные профилей; повторный вход |
| Конфликт | потеря/воскрешение данных | tombstone, Lamport, явный UI для destructive-конфликтов |
| Бэкап | старые данные восстанавливаются поверх новых | версия/курсор, horizon, предупреждение при rollback |
| Логи | утечка путей/названий | коды и категории, без payload и путей |

### Shared room vs sync

| Свойство | Shared listening (ADR-011) | Mediadeka Sync |
| --- | --- | --- |
| Назначение | общая очередь/время в реальном времени | пользовательские данные между устройствами |
| Доверие | локальная подсеть + частный CA + одноразовый код | user-owned target + E2EE + pairing |
| Данные | очередь, позиция, состояние комнаты | плейлисты, настройки, история, лайки |
| Хранение | в памяти процесса, комната эфемерна | durable op log + target |
| Конфликты | разрешает владелец комнаты | детерминированный merge |
| Credentials | не передаются; гости используют свой OpenSubsonic | не синхронизируются |

Это разные протоколы; нельзя переиспользовать комнатный TLS/CA как sync
транспорт без отдельного threat model.

### Consent, backups, logs, retention

- Согласие: sync выключен по умолчанию; при включении пользователь выбирает
  target, пароль, устройства и категории данных. Новые категории требуют
  нового согласия.
- Backups: target — не backup; рекомендуется отдельная копия. Восстановление
  из старого target не должно молча откатывать новые данные: курсор и
  horizon обнаруживают rollback.
- Logs: устройство, категория, количество ops, код ошибки; без названий
  треков, путей, токенов и тел.
- Retention: tombstone — не менее 90 дней или до compaction с подтверждением
  всех устройств; история — по политике профиля; target-объекты — по
  настройке пользователя.
- Provider mismatch: если на устройстве B тот же `provider`, но другой
  `profile_id`, данные A не применяются; пользователь видит «другой аккаунт»
  и может связать вручную.

## Security invariants

1. В target, логах, экспорте и `sync_op` нет credentials, cookies, refresh
   tokens, vault refs и путей локальных файлов.
2. Без пароля/ключа target не позволяет прочитать ни один payload.
3. Повторный `op_id` не меняет состояние; `seq` и `lamport` монотонны на
   устройстве.
4. Отозванное устройство не может применить новые ops; его старые ops не
   удаляют данные других устройств.
5. Профиль A не применяет данные профиля B того же провайдера.
6. Ошибка/недоступность target не блокирует запуск и воспроизведение.
7. Конфликт destructive-операции не разрешается молча; пользователь видит
   его до применения.
8. Rollback target обнаруживается и не откатывает данные без подтверждения.

## Ограничения и риски

- **Android:** сейчас нет SQLite-профиля; `LocalLibrary` читает `MediaStore`,
  `MainActivity` держит состояние в памяти. Нужен новый слой хранения и
  миграция, иначе sync на Android невозможен.
- **Локальные пути:** плейлисты с локальными файлами не переносимы между
  устройствами; синхронизируется только метаданные и, возможно, хеш/длительность,
  но не путь. Воспроизведение на другом устройстве требует локального файла.
- **Площадочные плейлисты:** нельзя синхронизировать как локальные; источник
  истины — площадка. Два вида плейлистов должны остаться раздельными.
- **Конфликт удаления:** tombstone хранится бессрочно или до compaction;
  иначе удалённый элемент «воскресает» с другого устройства. Нужна политика
  compaction и horison.
- **E2EE и поиск:** зашифрованный target не позволяет серверный поиск;
  всё расшифровывается на устройстве. Это нормально для local-first, но
  влияет на большие истории.
- **История:** 1000 запусков на устройство; union может дать больше.
  Нужен предел и дедупликация по `play_id`.
- **CRDT whole-DB:** текущая схема содержит FTS, triggers, STRICT, views,
  `local_change`; `cr-sqlite` потребует перестройки и может сломать
  append-only миграции. Нельзя включать «одной командой».
- **Синхронизация часов:** использовать Lamport, не `SystemTime`; иначе
  перевод часов устройства ломает порядок.
- **Безопасность target:** WebDAV/S3 credentials — тоже секреты; хранить в
  vault, не в SQLite; E2EE не заменяет TLS.
- **Мобильный фон:** Android ограничивает фоновую сеть; sync должен быть
  явным или периодическим с WorkManager, а не «всегда».

## Лицензии

Заявленные лицензии — непроверенные upstream-факты. Правовой статус —
`OWNER_REVIEW_REQUIRED`. «NO-GO» ниже относится к техническому выбору, а не к
юридическому запрету.

| Компонент | Заявленная лицензия | Техническое решение | Вопрос владельцу |
| --- | --- | --- | --- |
| Joplin | AGPL-3.0-or-later | reference only; перенос кода не выбран | Допустимо ли использование идей и кода |
| Actual Budget | MIT | идеи CRDT; код требует адаптации | Подтвердить условия переноса |
| Automerge | MIT | технически применим для пилота документа | Подтвердить уведомления |
| cr-sqlite | MIT | технически отклонён для всей БД; возможен пилот отдельной таблицы | Подтвердить условия пилота |
| sqlite-sync | Apache-2.0 | технически отклонён без внешнего backend | Подтвердить условия |
| Syncthing | MPL-2.0 | технически отклонён для SQLite | Подтвердить условия |
| iroh | MIT OR Apache-2.0 | технически применим как транспорт после Phase 1 | Подтвердить уведомления |
| WebDAV/S3 client | зависит от crate | добавить в технический аудит до реализации | Подтвердить выбранный crate и условия |

## Оценка ресурсов

| Работа | Оценка |
| --- | --- |
| Phase 0: экспорт/импорт, версия формата, отчёт | 3–5 дней |
| Phase 1: `sync_op`, применение, курсоры, конфликты, тесты | 4–6 недель desktop |
| E2EE, pairing, отзыв устройства | 2–3 недели |
| WebDAV/S3 транспорт и надёжность | 2 недели |
| Android локальная БД + sync | 3–4 недели |
| Phase 2 целиком | 3–4 месяца одного инженера |
| CRDT whole-DB | +2–3 месяца и высокий риск миграции |
| Объём журнала | история 1000 записей + плейлисты + настройки: мегабайты, не гигабайты |
| Трафик | только ops и метаданные; аудио не синхронизируется |

Оценки — инженерные, не измерены на сборке.

## Go / No-Go

- **GO:** Phase 0 export/import; явный backup/restore без сети.
- **GO после дизайна:** Phase 1 change log + user-owned target + E2EE для
  плейлистов, настроек, истории и лайков; desktop first.
- **Частичный GO:** площадочные плейлисты/лайки через существующие API
  OpenSubsonic/Jellyfin/Spotify; это не заменяет локальные данные.
- **NO-GO сейчас:** full automatic two-way sync; CRDT на всей SQLite-БД;
  Syncthing профиля; центральный сервис Mediadeka; P2P до Phase 1;
  синхронизация credentials, аудио и очереди.
- **Условие:** Android требует отдельного решения по локальному хранению;
  без него sync охватывает только desktop.

## Критерии приёмки Phase 1

1. Два desktop-устройства с одинаковым target сходятся после offline-правок
   плейлиста, лайка и настройки.
2. Удаление плейлиста на A не воскресает после синхронизации B; tombstone
   переживает restart.
3. История union не теряет play events и не дублирует их по `play_id`.
4. Изменение настройки с более поздним `lamport` побеждает; при равном —
   детерминированный tie-break.
5. Target не содержит credentials, путей и аудио; дамп target не читается
   без пароля.
6. Отозванное устройство не может применить новые ops; старые ops
   игнорируются.
7. Ошибка target/сети не блокирует запуск и воспроизведение; sync
   возобновляется с курсора.
8. Android-каталог не ломается; при отсутствии Android sync desktop
   продолжает работать.

## Открытые вопросы / NOT VERIFIED

- Нужен ли sync в текущей волне или достаточно backup/export — ответа
  Linear нет.
- Пользовательский target (WebDAV/S3/Nextcloud) или P2P — продуктовое
  решение не принято.
- Android local DB и его миграции не спроектированы; `MediaStore` не даёт
  стабильных ID для плейлистов.
- E2EE-схема и криптографические примитивы не проверены на Rust 1.100;
  `argon2`/`chacha20poly1305` ещё не входят в зависимости.
- Поведение WebDAV-серверов при конфликте имён/частичной записи не
  проверено.
- Реальный объём истории и плейлистов у пользователя не измерен.
- Влияние sync на время старта и размер профиля не измерено.
- Совместимость с `local_change` graceful shutdown не спроектирована.

## Передача LEAD

1. Подтвердить, что TIM-140 — это данные, а не playback handoff.
2. Начать с Phase 0 (export/import), не с CRDT.
3. Для Phase 1 выбрать user-owned target; P2P/CRDT отложить.
4. Android вынести в отдельную зависимость: без локальной БД sync
   невозможен.
5. Добавить ADR на транспорт, E2EE, идентичность устройства и конфликтную
   политику; без ADR не менять схему.
6. Обновить `persistence/database.md` и `security/credentials.md` после
   согласования, не в этом исследовании.

## Источники

- [Joplin sync](https://github.com/laurent22/joplin/blob/dev/readme/apps/sync/index.md) ·
  [Joplin E2EE](https://github.com/laurent22/joplin/blob/dev/readme/apps/sync/e2ee.md) ·
  [LICENSE](https://github.com/laurent22/joplin/blob/dev/LICENSE)
- [Actual Budget](https://github.com/actualbudget/actual) ·
  [CRDT package](https://github.com/actualbudget/actual/tree/master/packages/crdt)
- [Automerge](https://github.com/automerge/automerge)
- [cr-sqlite](https://github.com/vlcn-io/cr-sqlite)
- [sqlite-sync](https://github.com/sqliteai/sqlite-sync)
- [Syncthing](https://github.com/syncthing/syncthing)
- [iroh](https://github.com/n0-computer/iroh)
- [Совместное прослушивание](../media/shared-listening.md)
- [История прослушивания](../media/listening-history.md)
