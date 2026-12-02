---
id: gui.navigation
status: implemented
type: architecture
sources:
  - app2/src/ui/workspace.rs
  - app2/src/ui/music/catalog_route.rs
  - app2/src/ui/music/detail.rs
depends_on:
  - runtime.executors
  - architecture.module-boundaries
used_by: []
---

# Навигация

## Responsibility

Типизированные маршруты, история, восстановление позиции и переходы между
музыкальными сущностями.

## Contracts

```rust
pub(super) fn navigate(&mut self, route: Route, window: &Window, cx: &mut Context<Self>);
pub(super) fn promote_catalog_route(&mut self, id: CatalogId, cx: &mut Context<Self>);
fn show_route_with(&mut self, immediate: bool, cx: &mut Context<Self>);
```

## Invariants

- `navigate` не открывает SQLite и не ждёт сеть.
- Каноникализация каталожного алиаса выполняется фоновой загрузкой страницы;
  `PageUpdate::Catalog` заменяет текущий маршрут на канонический.
- Вставка адреса `mediadeka://` или публичной ссылки резолвится в фоне; результат
  применяется только если поколение выбора маршрута не изменилось.
- Назад/вперёд восстанавливают маршрут, фильтр, поиск, сортировку и прокрутку.
- Ответ фоновой операции не открывает чужой маршрут.
- Названия трека, альбома и артиста кликабельны там, где определён переход.

## Data Flow

```mermaid
flowchart LR
    Click --> navigate
    navigate --> Routes[push route]
    navigate --> show_route
    show_route --> PageJob[background page load]
    PageJob -->|PageUpdate::Catalog| promote[promote_catalog_route]
    promote --> Routes
```

## Implementation

- `app2/src/ui/workspace.rs`
- `app2/src/ui/workspace/routes.rs`
- `app2/src/ui/music/catalog_route.rs`
- `app2/src/ui/music/detail.rs`

## Constraints

- Не дублировать навигацию для каждого экрана.
- Переход использует стабильные идентификаторы провайдера.
- Восстановленный при запуске маршрут начинает новую историю без искусственного
  перехода через домашнюю страницу.
