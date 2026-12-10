---
id: research.local-first-unified
status: proposed
type: research
sources:
  - app2/src/music/library/index/recordings.rs
  - app2/src/storage/likes.rs
  - app2/src/storage/backup.rs
depends_on:
  - media.musicscope-scope
  - research.musicscope-composition
---

# Unified Library & Synchronization

10 декабря 2026. Часть [Local-first Intelligent Music Library](local-first-library.md). [Полный отчёт Linear](https://linear.app/timofey-argus/document/mediadeka-research-unified-library-and-synchronization-a268f34be175). Сравнение кода в основном по PR #113 `7a21f3a1`; предложения не являются поставленной реализацией.

| Функция | Существующий контракт и предлагаемое расширение |
| --- | --- |
| Единые страницы | Artist/Album уже имеют CatalogBinding и атомарные redirect/merge. Лайки группируются отдельной проекцией по метаданным и исключают Local, это не устойчивая recording identity. TIM-190 использует подтверждённые привязки и вводит один маршрут + варианты источника. Строка несёт собственный origin/PlaylistKey: текущие треки артиста читаются из одной data.page, повторное использование исходного ключа для другой платформы ломает воспроизведение |
| Синхронизация коллекции | Scope (профиль, provider, account, collection) → staging по sync epoch/cursor. Видимость новой полной ревизии атомарна. 429/cancel/partial/mount unavailable не дают tombstone; сохраняются повторы позиций и порядок плейлистов |
| Действия пользователя | Существующий likes outbox уже хранит monotonic intent, ack/revocation. Не вводить второй outbox. Чтение снимка не перетирает локальный intent или подтверждённое назначение; отсутствие в источнике удаляет только его membership |
| Офлайн | Отдельно локальный оригинал, разрешённая загрузка, временный audio cache, metadata-only и remote stream. Наличие каталожной строки ≠ playable |
| Переносимость | Backup v2, M3U8 и TIM-154 имеют разные задачи; backup включает локальные пути, исключает ряд каталоговых/провайдерских связей и credentials. Не объявлять готовый межустройственный экспорт. Превью manifest и отчёт о потерях до импорта |

Алгоритм: выбрать точную версию → отфильтровать право, доступность и profile/account → применить strict/prefer/manual → сравнить качество среди разрешённых вариантов. Strict Explicit и strict provider без пересечения дают Unavailable; Unknown не Clean; переключение версии требует явного действия. Точный self-hosted mount может вернуться без повторного добавления истории или пользовательских лайков. Статические флаги не заменяют проверку доступности на старте очереди.

Для отзыва — invalidation epoch до нового ответа, ограниченная транзакция с локальными независимо созданными anchors и нужными каскадами; изоляция от активного другого профиля. [Music Assistant: provider mappings](https://contributors.music-assistant.io/architecture/library/) — референс, не правило автослияния. Использовать существующий плейлистный экспорт для соответствующего сценария, не включая credentials и кэши. [OpenSubsonic Child](https://opensubsonic.github.io/docs/responses/child/) отдаёт необязательную explicit/clean маркировку; пустая не превращается в Clean.

**TIM-190/73/70/188/189/154/156:** fixture local и два аккаунта, duplicate replay, курсор повторился, частичный отказ, отмена в полёте, отзыв и поздняя страница, offline restart, Clean/Explicit/Unknown, два близких релиза, видимость source и порядок. **TIM-141:** метрики P95/RSS/SQLite, отдельно cold/warm и переключение scope. Не путать облачную синхронизацию устройств с локальным обновлением provider snapshot.
