---
id: architecture.module-boundaries
status: implemented
type: architecture
sources:
  - app2/src/music.rs
  - app2/src/providers.rs
  - app2/src/storage.rs
  - app2/src/ui.rs
  - app2/src/playback.rs
depends_on: []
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
| `music` | доменные сущности, каталог, тексты | `providers` (идентификаторы и адаптеры), `storage` |
| `providers` | HTTP, OAuth, wire-DTO | `music` (доменные типы), `storage` (только через вызывающего) |
| `storage` | SQLite, vault, файловый кэш | `music` (ключи), `providers` (идентификаторы) |
| `playback` | очередь, libmpv, загрузки | `providers`, `storage`, `music` |
| `state` | экран входа, сессия, восстановление | `providers`, `storage`, `music` |
| `ui` | GPUI-представления | все слои через контракты |

## Invariants

- SQLite и файловые операции не вызываются из `Render`/обработчиков на UI-потоке.
- Провайдер не зависит от экранов и компонентов GPUI.
- `storage` не знает о GPUI.
- Один владелец общего механизма: HTTP — `providers::transport`,
  соединение — `storage::connection_lock`, материалы — `ui::fluid_glass`.

## Known Debt

- Цикл `music ↔ providers` остаётся: домен содержит валидаторы идентификаторов
  и URL-форматы площадок (`app2/src/music/reference.rs`), а провайдеры
  используют доменные `MusicPage`, `ObjectRef`, типы текстов. Разрыв требует
  выделения общего слоя сущностей и не выполнен.
- `ui/music/catalog_route.rs` до последнего изменения открывал SQLite в
  `navigate`; каноникализация перенесена в фоновую загрузку страницы.

## Dependencies

- [Обзор](overview.md)
- [Навигация](../gui/navigation.md)
- [Контракт провайдеров](../integrations/provider-contract.md)

## Implementation

- `app2/src/music.rs`, `app2/src/music/`
- `app2/src/providers.rs`, `app2/src/providers/`
- `app2/src/storage.rs`, `app2/src/storage/`
- `app2/src/ui.rs`, `app2/src/ui/`
