---
id: architecture.overview
status: implemented
type: architecture
sources:
  - app2/src/lib.rs
  - app2/src/main.rs
depends_on:
  - architecture.module-boundaries
  - architecture.model
  - runtime.executors
  - runtime.graceful-shutdown
used_by: []
---

# Обзор архитектуры

## Responsibility

Собрать приложение из независимых подсистем и удержать объявленное
направление зависимостей: UI → state → music/playback → providers/storage →
model. Общий доменный словарь `model` не зависит ни от одного модуля crate.

## Contracts

```rust
pub fn application() -> gpui::Application;
pub fn open_main_window(cx: &mut gpui::App) -> gpui::Result<WindowHandle<MainView>>;
```

Модули корня: `appearance`, `integrations`, `media_session`, `model`, `music`,
`playback`, `playlist`, `profile`, `providers`, `runtime`, `soloist`, `state`,
`storage`, `telemetry`, `ui`, `visual`.

## Invariants

- UI не выполняет SQLite, файловый ввод-вывод и HTTP на foreground-потоке.
- Ни один модуль, кроме `ui`, не импортирует GPUI; `media_session` получает
  `RawWindowHandle` от вызывающего UI. Проверяется
  `cargo xtask quality --architecture`.
- `providers` не импортирует `music`, `ui` и `visual`; его прямые зависимости
  ограничены `model`, `profile` и `telemetry`. `model` не импортирует ни один
  модуль crate. Проверяется `cargo xtask quality --architecture`.
- Внешние DTO преобразуются на границе провайдера в доменные типы.
- Отменённый запрос не применяет результат к изменившемуся маршруту.

## Data Flow

```mermaid
flowchart LR
    Main[main.rs] --> UI[ui]
    UI --> State[state]
    UI --> Playback[playback]
    State --> Music[music]
    State --> Providers[providers]
    State --> Storage[storage]
    UI --> Storage
    Playback --> Storage
    Music --> Model[model]
    ProviderAdapters[providers] --> Model
    Storage --> Model
```

## Implementation

- `app2/src/lib.rs`
- `app2/src/main.rs`

## Constraints

- Единственная оболочка — Fluid Glass.
- Новые площадки добавляются адаптером, без изменения экранов.
