---
id: architecture.module-boundaries
status: implemented
type: architecture
sources:
  - app2/src/localization.rs
  - app2/src/model.rs
  - app2/src/profile.rs
  - app2/xtask/src/architecture.rs
  - app2/src/music.rs
  - app2/src/providers.rs
  - app2/src/storage.rs
  - app2/src/ui.rs
  - app2/src/playback.rs
depends_on:
  - architecture.model
used_by:
  - architecture.overview
  - gui.localization
  - gui.navigation
  - integrations.provider-contract
---

# Границы модулей

## Responsibility

Зафиксировать владельцев состояния и допустимые направления вызовов.

| Модуль | Владеет |
| --- | --- |
| `localization` | Встроенные каталоги, активный язык и форматирование чисел |
| `model` | Доменный словарь, правила идентификаторов и публичных ссылок |
| `profile` | Выбор папки профиля по платформе и переменным окружения |
| `providers` | HTTP, OAuth, wire DTO и реализация контрактов площадок |
| `storage` | SQLite, vault, сохранённые снимки и файловый кэш |
| `music` | Каталог, рекомендации, сопоставление объектов и получение текстов |
| `video` | Модель видеомедиатеки, идентичность фильмов и эпизодов, прогресс и маршруты |
| `playlist` | Локальные плейлисты и файловая библиотека |
| `playback` | Очередь, libmpv, выбор источника и загрузка аудио |
| `state` | Вход, активная сессия и восстановление подключения |
| `ui` | GPUI-представления, навигация и запуск окна входа SoundCloud на macOS |

Граф прямых зависимостей production-модулей выводит `cargo xtask architecture-graph`.
Команда обходит модули из `lib.rs`, учитывает код разных платформ и пропускает
ветки, доступные только с `cfg(test)`.

```text
appearance: localization, runtime, storage, visual
integrations: localization, playback, playlist, providers, storage, telemetry
localization: model
media_session: playback, providers
model:
music: localization, model, playback, playlist, providers, runtime, storage, telemetry
playback: localization, model, music, playlist, providers, runtime, soloist, storage, video
playlist: localization, model, music, providers, storage
profile:
providers: localization, model, profile, telemetry
runtime:
shared_listening: model, music, playback, playlist, providers, storage
soloist: localization, playback, providers, storage
state: localization, music, providers, runtime, storage
storage: appearance, integrations, localization, model, music, playback, playlist, profile, providers, runtime, telemetry, visual
telemetry: model
ui: appearance, integrations, localization, media_session, model, music, playback, playlist, providers, runtime, shared_listening, soloist, state, storage, telemetry, updates, visual, gpui (external)
updates: providers, runtime, telemetry
video: model
visual: localization
```

## Invariants

- SQLite и файловые операции не вызываются из `Render`/обработчиков на UI-потоке.
- Гейт `cargo xtask quality --architecture` запрещает любые production-пути
  из `providers` в `music`, `ui` и `visual`. Прямые зависимости `providers`
  ограничены allowlist `localization`, `model`, `profile`, `telemetry`; это обнаруживает
  повторное появление цикла, даже если транзитивный путь через `storage`
  изменится. Адаптеры берут DTO из `model`, а credentials получает вызывающий
  сценарий.
- Ни один модуль, кроме `ui`, не импортирует GPUI. `media_session` получает
  `RawWindowHandle` от UI и не зависит от типа окна GPUI.
- `model` и `profile` не зависят от других модулей crate. `video` зависит
  только от `model` и остаётся листом для хранилища и плеера.
- `localization` зависит только от `model` для подписей доменных типов.
  Гейт учитывает вызовы `tr!` и `trf!` как обращения к локализации.
  Настольный интерфейс выбирает язык, а хранилище читает и записывает его тег.
  [Контракт локализации](../gui/localization.md).
- `storage` не зависит от GPUI. Поиск локальной медиатеки использует
  детерминированную SQL-функцию `mediadeka_search_normalize`; она вызывает
  `model::normalized_search`. `mediadeka_normalize` используется для
  сортировки имён плейлистов, идентичность остаётся за `model::normalized`;
  доменный словарь остаётся листом графа.
- Один владелец общего механизма: HTTP — `providers::transport`,
  соединение — `storage::connection_lock`, материалы — `ui::fluid_glass`,
  идентификаторы и публичные адреса объектов — `model::reference`.

## Known Debt

- Фактические циклы графа: `storage ↔ integrations/appearance/music/playback/playlist`,
  `music ↔ playback`, `music ↔ playlist`, `playback ↔ soloist`. Хранилище
  собирает снимки и историю из доменных типов, а эти модули обращаются к
  `Store`. Обратного пути из `providers` в них нет; allowlist провайдеров
  удерживает это направление.
- В `providers` есть интеграционные тесты, которые проверяют поведение с
  `Store`, `state` и другими вызывающими модулями.
- Задачи GPUI принадлежат интерфейсу. `ui::integrations` связывает жизненный
  цикл задач с чистым контрактом `integrations`. Десктопный entry point
  завершает процесс Soloist после выхода из event loop.
- `storage → appearance/visual`: палитра и визуальные настройки читаются из
  хранилища; это осознанная зависимость данных от токенов оформления.

## Dependencies

- [Обзор](overview.md)
- [Доменная модель](model.md)
- [Навигация](../gui/navigation.md)
- [Контракт провайдеров](../integrations/provider-contract.md)

## Implementation

- `app2/src/music.rs`, `app2/src/music/`
- `app2/src/providers.rs`, `app2/src/providers/`
- `app2/src/storage.rs`, `app2/src/storage/`
- `app2/src/ui.rs`, `app2/src/ui/`
