---
id: research.local-first-providers
status: proposed
type: research
sources:
  - app2/src/providers/spotify/radio.rs
  - app2/src/providers/yandex/station.rs
depends_on:
  - integrations.provider-contract
  - research.provider-extensions
---

# Spotify & Yandex Music

10 декабря 2026. Часть [Local-first Intelligent Music Library](local-first-library.md). [Полный отчёт Linear](https://linear.app/timofey-argus/document/mediadeka-research-spotify-and-yandex-music-0b9ab19e5825). Сравнение кода в основном по PR #113 `7a21f3a1`; предложения не являются поставленной реализацией.

| Сценарий | Подтверждено | Не подтверждено |
| --- | --- | --- |
| Spotify: списки пользователя | [Официальные Web API изменения 02/2026](https://developer.spotify.com/personal/documentation/web-api/references/changes/february-2026) и отдельные scopes; в коде есть четыре типа коллекций и ограничение пагинации | Текущая непубличная реализация не эквивалентна официальной; playlist items могут требовать роль владельца/сотрудника. Успешный логин не разрешает импорт/анализ |
| Spotify: радио | Код строит snapshot из непубличного источника; [Recommendations deprecated](https://developer.spotify.com/business/documentation/web-api/reference/get-recommendations) | Публичный native Radio, live artist/album seed, refill и feedback не подтверждены |
| Яндекс Музыка | Код коллекций и station хранит/обрабатывает session/batch и реакции; [описание Моей волны](https://yandex.ru/support/music/ru/my-wave-and-recommendation) | [Неофициальная библиотека](https://github.com/MarshalX/yandex-music-api) и пользовательский продукт не доказывают сторонний grant/стабильность; [условия](https://yandex.ru/legal/music_termsofuse/ru) на проверку владельцем |
| Нативное воспроизведение | WORK-STATUS PR #113: Soloist запуск/пауза на `e1cef6a3`, FLAC/пауза/лирика Яндекса на `08a2d660` | Не доказывает доступ к радио, Spotify Connect, массовые операции, права на данные и поведение релизного пакета |

[Spotify объявил обновление 8 декабря](https://developer.spotify.com/blog/2026-12-08-updates-to-spotify-for-developers); для существующих разработчиков он указывает 07.01.2027, для новых — с регистрации. [Опубликованная policy](https://developer.spotify.com/personal/documentation/policy) описывает ограничения профилирования, ML, интеграции с другим контентом и удаление personal data после отключения. Не объявлять общий юридический статус, индивидуальные соглашения и применимую редакцию проверяет владелец. `OWNER_REVIEW_REQUIRED` для широкого использования платформенных данных и сценариев смешивания. Успешный тест API не заменяет проверку разрешения.

**TIM-187/122/188/70:** adapter capability ∩ разрешение ∩ scopes ∩ account/device/region ∩ health. Состояния Unknown, Denied, Available, TemporaryFailure; отдельно seed, вид ответа и feedback. Уважать Retry-After и квоту в существующем rate limiter; coalesce, bounded page budgets, проверка версии аккаунта после завершения. Не обходить 401/403/429 другим endpoint; отменённый или частичный проход не удаляет старые данные. UI разделяет Mediadeka Wave, Яндекс и Spotify; локальная волна — отдельная команда. Проверить отказ/отзыв/отмену/второй профиль на fixtures; живой smoke только в подтверждённой разрешённой категории.
