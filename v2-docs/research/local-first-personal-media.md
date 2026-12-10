---
id: research.local-first-personal-media
status: proposed
type: research
sources:
  - app2/src/storage.rs
  - app2/src/storage/library_projection.rs
depends_on:
  - persistence.database
  - integrations.opensubsonic
---

# Personal Media Architecture

10 декабря 2026. Часть [Local-first Intelligent Music Library](local-first-library.md). [Полный отчёт Linear](https://linear.app/timofey-argus/document/mediadeka-research-personal-media-architecture-4402123fb536). Сравнение кода в основном по PR #113 `7a21f3a1`; предложения не являются поставленной реализацией.

## Сравнение первоисточников

| Система | Применить в Mediadeka | Не переносить |
| --- | --- | --- |
| [Navidrome v0.65.0, scanner](https://github.com/navidrome/navidrome/blob/b2debbb31c4c75cfede0c9f757c1abd03de476d4/scanner/scanner.go) | Полный, частичный и выборочный сканы; недоступная папка не доказывает удаление файла | Второй сервер и вторая БД по умолчанию |
| [Music Assistant, модель каталога](https://github.com/music-assistant/server/blob/d3d40b63fe5a46ca54743e59f2de4075a70eb558/music_assistant/controllers/music/README.md) | Один объект, несколько привязок; импорт трека не равен явно добавленному артисту | Автоматическое слияние конфликтных версий и восстановление локальных данных через сброс БД |
| [Lidarr, ManualImportService](https://github.com/Lidarr/Lidarr/blob/3331d8a80ddecc714e25d430763122e999583b82/src/NzbDrone.Core/MediaFiles/TrackImport/Manual/ManualImportService.cs) | Разделить проверку кандидатов и применение явного решения | Поисковые индексаторы и автоматическое получение непроверенного контента |
| [beets, importer stages](https://github.com/beetbox/beets/blob/34723d89499a067a3956295efafd34ebfbd820d1/beets/importer/stages.py) | Сохранять исходные теги и не переписывать файл по умолчанию | Второй индекс и обязательный внешний процесс |
| [Jellyfin, MetadataService](https://github.com/jellyfin/jellyfin/blob/8cee3f045c1e67744674b7b650be0aab0a410012/MediaBrowser.Providers/Manager/MetadataService.cs), [NFO](https://jellyfin.org/docs/general/server/metadata/nfo/) | Локальная правка приоритетнее автоматического обогащения | Глобальная блокировка всей карточки при одном конфликтном поле |
| [Funkwhale, federation model](https://docs.funkwhale.audio/developer/federation/index.html#create) | Track, загруженный объект и право доступа различны | ActivityPub и публикация файлов |
| [OpenSubsonic negotiation](https://opensubsonic.github.io/docs/endpoints/getopensubsonicextensions/) | Wire-контракт и согласование возможностей сервера | Считать сетевой протокол форматом SQLite |

На PR #113 сканер уже имеет watcher/reconciliation по ADR-003; приложение уже использует SQLite read model. Транзакционная in-memory проекция не принимает данные от других writer’ов. Store сохраняет атомарное отключение аккаунта и очистку зависимых строк; не отменять этот purge ради доступности. Сохранять только собственные данные с независимым основанием, после отключения поздний ответ не восстанавливает снимок.

**Приёмка TIM-182/TIM-168/TIM-141:** офлайн-гость, отключённый диск/возврат, удаления только после полного скана, стабилизация маршрутов и данных, 10k/50k с RSS/WAL/SQL-профилем на том же железе. Не вводить обязательный headless. SQLite WAL не переносить на общий сетевой файл ([документация](https://www.sqlite.org/wal.html)). Лицензии эталонных репозиториев описаны в Linear как upstream-данные; код не заимствуется.
