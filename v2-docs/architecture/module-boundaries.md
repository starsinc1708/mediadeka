---
id: architecture.module-boundaries
status: implemented
type: architecture
sources:
  - app2/src/model.rs
  - app2/src/music.rs
  - app2/src/providers.rs
  - app2/src/storage.rs
  - app2/src/ui.rs
  - app2/src/playback.rs
depends_on:
  - architecture.model
used_by:
  - architecture.overview
  - gui.navigation
  - integrations.provider-contract
---

# Границы модулей

## Responsibility

Зафиксировать владельцев состояния и допустимые направления вызовов.

| Модуль | Владеет | Может зависеть от |
| --- | --- | --- |
| `model` | доменный словарь: `ProviderId`, `ObjectRef`, `MusicPage`, `Home`, плейлист, тексты, правила идентификаторов и публичных ссылок | ничего из crate |
| `music` | доменные сервисы, каталог, рекомендации, тексты | `model`, `providers`, `storage`, `playlist`, `playback` |
| `providers` | HTTP, OAuth, wire-DTO, адаптеры площадок | `model`, `storage`, `telemetry` |
| `playlist` | локальные плейлисты и файловая библиотека | `model`, `storage` |
| `storage` | SQLite, vault, файловый кэш | `model`, `providers`, `playlist`, `music`, `playback`, `state`, `appearance`, `visual`, `integrations` |
| `playback` | очередь, libmpv, загрузки | `model`, `providers`, `storage`, `music`, `playlist`, `soloist` |
| `state` | экран входа, сессия, восстановление | `providers`, `storage`, `music`, `model` |
| `ui` | GPUI-представления | все слои через контракты |

## Invariants

- SQLite и файловые операции не вызываются из `Render`/обработчиков на UI-потоке.
- Провайдер не зависит от `music`, `ui` и `visual`; это проверяет
  `cargo xtask quality --architecture`.
- `model` не зависит ни от одного модуля crate; проверка там же.
- `storage` не знает о GPUI.
- Один владелец общего механизма: HTTP — `providers::transport`,
  соединение — `storage::connection_lock`, материалы — `ui::fluid_glass`,
  идентификаторы и публичные адреса объектов — `model::reference`.

## Known Debt

- Цикл `music ↔ providers` устранён: провайдеры больше не импортируют `music`,
  общий словарь вынесен в `model` (`ADR-004`). Остальные циклы сохранены и
  перечислены ниже, чтобы граф в документации совпадал с кодом.
- `storage ↔ providers`: оба модуля обмениваются типами сессии и кэша
  (`providers::collections::Collection` в `storage/likes.rs`).
- `storage ↔ music`, `storage ↔ playlist`, `storage ↔ playback` и
  `storage → state`: `storage` собирает снапшоты и историю из доменных типов,
  а те читают `Store`. Это следующий кандидат на выделение узкого контракта
  репозитория.
- `playback ↔ music`: очередь воспроизведения строит записи через доменные
  типы и рекомендации, а музыка зависит от `QueueEntry`.
- `playback ↔ soloist`: источник Soloist живёт в `playback`, а управление
  установкой — в `soloist`.
- `providers → state` остаётся только в `#[cfg(test)]`-тесте YouTube-аккаунта.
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
