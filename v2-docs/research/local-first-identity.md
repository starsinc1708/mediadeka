---
id: research.local-first-identity
status: proposed
type: research
sources:
  - app2/src/music/catalog_identity.rs
  - app2/src/model/page.rs
depends_on:
  - domain.canonical-identity
  - integrations.musicbrainz
---

# Music Identity & Metadata

10 декабря 2026. Часть [Local-first Intelligent Music Library](local-first-library.md). [Полный отчёт Linear](https://linear.app/timofey-argus/document/mediadeka-research-music-identity-and-metadata-93e18ef2a12d). Сравнение кода в основном по PR #113 `7a21f3a1`; предложения не являются поставленной реализацией.

| Источник | Поля и этап | Ограничение |
| --- | --- | --- |
| [MusicBrainz API](https://musicbrainz.org/doc/MusicBrainz_API), [лицензии](https://musicbrainz.org/doc/About/Data_License) | P0: MBID, ISRC, релизы, credits, aliases, URL-связи | Контактный User-Agent и 1 запрос/с; core CC0, supplementary отдельно |
| [Wikidata](https://www.wikidata.org/wiki/Wikidata:Data_access) | P0: страна, активность, состав, факты, ссылки по QID | CC0 для структурированных данных; отсутствие не заменять догадкой, хранить временные квалификаторы |
| [Cover Art Archive](https://musicbrainz.org/doc/Cover_Art_Archive/API) | P0: обложка конкретного release MBID | Свойства изображения и права не выводятся из CC0 метаданных или наличия URL |
| [Wikipedia](https://foundation.wikimedia.org/wiki/Policy:Terms_of_Use), [Commons](https://commons.wikimedia.org/wiki/Commons:Reusing_content_outside_Wikimedia) | P1: язык/биография и фото с отдельной атрибуцией | Версия текста и лицензия конкретного файла, права на обрезку/кэш |
| [Discogs](https://support.discogs.com/hc/en-us/articles/360009334593-API-Terms-of-Use), [Last.fm](https://www.last.fm/api/tos) | P1: издания/лейблы/credits, отдельно теги и похожие артисты | Условия по категориям данных и применению; не считать тег фактом или доказательством записи |
| [TheAudioDB](https://www.theaudiodb.com/api), [Fanart.tv](https://fanart.tv/api-docs/) | P2: резервные метаданные/изображения | Не делать runtime-зависимость до проверки ключей, реального покрытия, условий и прав на файл |

На кандидате уже есть типизированный lookup MBID/ISRC, отмена, ограниченный process cache и выбор по запросу; текущий artist lookup использует aliases, не запрашивает нужные URL-связи. Добавить field-level provenance, language, revision, license/credit, confidence, fetched/expiry; отрицательный кэш отделён от конфликта и сетевой ошибки. UI сразу показывает локальную карточку; single-flight по ключу, общий лимит источника, обогащение только видимой страницы. MBID→QID только через подтверждённую связь, P434 сверяется как подтверждение ссылки, не как независимое доказательство. [Кино СССР](https://www.wikidata.org/wiki/Q650555) и [британская группа Kino](https://www.wikidata.org/wiki/Q1627851) не сливаются. [MusicBrainz группирует чистые ремастеры](https://musicbrainz.org/doc/Style/Recording#Recordings_with_different_mastering); recording MBID/ISRC и акустический отпечаток не удостоверяют конкретный мастер или маркировку. Через существующий CatalogId расширять привязки и claims, а не создавать новый справочник.

**TIM-183 → TIM-184, соседние TIM-73/189:** RU/EN, одноимённые группы, неоднозначность, конфликт, отсутствие изображения, офлайн, 429/отмена, ограничение N+1, видимая атрибуция. Публичная сверка данных не является приёмкой вызова из Mediadeka.

Публичная проверка: Wikidata Action API прочитал три QID; у Radiohead Q44190 обнаружены два P434 (preferred и normal), поэтому ранг ссылки — только повод проверить, не команда автоматического merge. Прямые MusicBrainz API-запросы из исследовательской среды вернули 403. Это не работает как доказательство доступности API для Mediadeka.
