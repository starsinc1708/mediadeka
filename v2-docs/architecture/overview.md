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

Модули корня: `appearance`, `integrations`, `model`, `music`, `playback`,
`playlist`, `providers`, `soloist`, `state`, `storage`, `telemetry`, `ui`,
`visual`.

## Invariants

- UI не выполняет SQLite, файловый ввод-вывод и HTTP на foreground-потоке.
- Домен и инфраструктура не импортируют GPUI; исключения перечислены в
  `DOMAIN_LAYERS`/`GPUI_ALLOWED` в `app2/xtask`.
- `providers` не импортирует `music`, `ui` и `visual`; `model` не импортирует
  ни один модуль crate. Проверяется `cargo xtask quality --architecture`.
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
    ProviderAdapters[providers] --> Storage[storage]
    Playback --> Storage
    Music --> Model[model]
    ProviderAdapters --> Model
    Storage --> Model
```

## Implementation

- `app2/src/lib.rs`
- `app2/src/main.rs`

## Constraints

- Единственная оболочка — Fluid Glass.
- Новые площадки добавляются адаптером, без изменения экранов.
