---
id: decision.personalization-consent
status: proposed
type: decision
sources:
  - app2/src/integrations.rs
  - app2/src/integrations/personalization.rs
  - app2/src/integrations/listenbrainz.rs
  - app2/src/integrations/playback.rs
  - app2/src/integrations/scrobble/listenbrainz.rs
  - app2/src/integrations/submission.rs
  - app2/src/storage/listening_integrations.rs
  - app2/src/storage/history.rs
  - app2/src/storage/listening_stats.rs
  - app2/src/playback/worker/driver/listening.rs
  - app2/src/ui/settings/integrations.rs
depends_on:
  - media.personalization
  - integrations.listenbrainz
related:
  - media.listening-history
  - persistence.database
  - security.credentials
used_by: []
---

# ADR-015 — Согласие, очередь и источник истины персонализации

## Исходный контекст

Отправка прослушиваний уже работает: `integrations::playback::Current::report`
вызывает `submission::Row::dispatch`, очередь `submission::Row` держит 16
записей в памяти и не переживает перезапуск
(`app2/src/integrations/submission.rs`). Один флаг
`Preferences.listenbrainz_enabled` включает и now playing, и scrobble
(`app2/src/integrations.rs`), хотя ListenBrainz публикует и то и другое
безвозвратно и без приватного режима
([ListenBrainz](../integrations/listenbrainz.md#приватность-и-согласие)).

Локальные `listening_history` (1000 запусков) и `listening_stats_*` уже
являются историей и статистикой Mediadeka (`app2/src/storage/history.rs`,
`app2/src/storage/listening_stats.rs`). Внешних чтений, обратной связи и
единого контракта нет. Появляется риск, что будущие MusicScope начнут читать
историю из двух источников и считать удалённые данные локальными.

## Решение

1. **Источник истины — локальные таблицы.** `listening_history` и
   `listening_stats_*` остаются единственной историей и статистикой. Удалённые
   история и статистика — проекция; адаптер не пишет в локальные таблицы, а
   удалённые listens не импортируются в журнал. Явный импорт, если появится,
   только ставит строки в очередь.
2. **Очередь — durable outbox в профиле SQLite.** Добавляется таблица
   `listening_outbox` в существующую БД, а не в vault и не в память. В неё
   попадают только зачтённые scrobble и явная обратная связь. `now_playing`
   остаётся в памяти, не повторяется и не восстанавливается после перезапуска.
   Дедупликация — `UNIQUE (service, kind, dedupe_key)`, payload фиксируется при
   постановке. Повтор принадлежит очереди; адаптер отправляет
   `NonIdempotent`, чтобы не было двух уровней повтора.
3. **Согласие — отдельные разрешения.** `scrobble`, `now_playing`,
   `remote_reads` и `experimental` хранятся в JSON `listening_preferences` с
   версией раскрытия. Подключение токена не включает отправку. Legacy
   `listenbrainz_enabled` переносится только в `scrobble`; для `now_playing`
   требуется новое согласие. Отзыв останавливает очередь и удаляет
   неотправленные строки; credential удаляется существующим путём
   `listening_connection`/`credential_cleanup`.
4. **Experimental-чтения изолированы флагом.** CF, Labs и `lb-radio/*`
   работают только при `Consent.experimental`, без SLA и без фонового
   prefetch. Их ошибка не влияет на отправку, локальную историю и локальные
   рекомендации.
5. **User-Agent задаётся явно в адаптере.** Каждый запрос ListenBrainz несёт
   `Mediadeka/<version> ( https://github.com/starsinc1708/mediadeka )`.
   `ureq/<version>` недопустим; общий агент не меняется.
6. **Аудио не входит в контракт.** `Personalization` возвращает MBID и
   метаданные, но не поток, не `origin_url` и не байты.

Состояние реализации TIM-71: prepared DDL 72, SQLite worker, отдельные согласия
на read-only снимок собственного аккаунта и публикацию измеренной старой
истории. Чтение снимка и публикация — разные кнопки. Проверка ожидающего отзыва
согласия охватывает очередь локальных изменений. Миграция 72 ещё не включена в
базовый реестр 1–68; для статуса, границ и приёмки см.
[ListenBrainz](../integrations/listenbrainz.md#состояние-tim-71).
Никакого публичного feedback по умолчанию не отправляется.

## Альтернативы

- **Оставить очередь в памяти.** Отклонено: offline и перезапуск теряют
  прослушивания, повтор невозможен, приёмка идёт только на живом сервисе.
- **Хранить очередь в vault.** Отклонено: очередь не секрет, смешивание
  усложняет ротацию и очистку credentials.
- **Один переключатель на now playing и scrobble.** Отклонено: «сейчас играет»
  публикуется мгновенно и раскрывает текущую активность сильнее, чем
  завершённое прослушивание.
- **Транслировать локальные реакции `more/hide` в `love/hate`.** Отклонено:
  разная семантика; внешняя оценка отправляется только по явному действию.
- **Импортировать удалённую историю в локальный журнал.** Отклонено: дублирует
  историю, искажает недельную статистику и смешивает измерения плеера с
  чужими.
- **Полагаться на общий User-Agent агента.** Отклонено: затронет другие
  площадки и не даст контакта для ListenBrainz.

## Последствия

- Зарезервирована миграция 75 (`listening_outbox`, см.
  [реестр миграций](../persistence/database.md#резервирование-миграций)),
  поток-исполнитель и видимое состояние очереди.
- Offline-прослушивания сохраняются; повтор идемпотентен для ListenBrainz.
- Пользователи с включённым ListenBrainz теряют now playing до повторного
  согласия; это осознанное ужесточение приватности.
- Очередь может накапливаться при `blocked`; нужны счётчик и очистка.
- Last.fm не переводится на durable-очередь в TIM-71 и остаётся без чтений и обратной связи;
  дедупликация его повторов не подтверждена — NOT VERIFIED.
- Точечное удаление listen остаётся недоступным, пока не сохранён
  `recording_msid`.
- MusicScope получает один контракт и матрицу возможностей вместо прямых
  вызовов адаптеров.

## Связанные контракты

- [Персонализация](../media/personalization.md)
- [ListenBrainz](../integrations/listenbrainz.md)
- [История и статистика](../media/listening-history.md)
- [База данных](../persistence/database.md)
- [Учётные данные](../security/credentials.md)
- [HTTP-транспорт](../integrations/http-transport.md)
