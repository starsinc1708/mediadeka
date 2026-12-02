---
id: gui.navigation
status: implemented
type: architecture
sources:
  - app2/src/ui/workspace.rs
  - app2/src/ui/workspace/routes.rs
  - app2/src/ui/workspace/scrolling.rs
  - app2/src/ui/components/scroll_viewport.rs
  - app2/src/ui/music/catalog_route.rs
  - app2/src/ui/music/collections.rs
  - app2/src/ui/music/collections/list.rs
  - app2/src/ui/music/collections/playlist_pages.rs
  - app2/src/ui/music/collections/views.rs
  - app2/src/ui/music/detail.rs
  - app2/src/ui/music/detail/artist_sections.rs
  - app2/src/ui/music/detail/collapse.rs
  - app2/src/ui/music/artist_profile.rs
  - app2/src/ui/music/release_profile.rs
depends_on:
  - runtime.executors
  - persistence.database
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
- Фоновая загрузка подтверждает канонический идентификатор каталога. Текущая
  выборка, её загрузочный `MusicTarget` и активный Detail должны совпасть перед
  применением `PageUpdate::Catalog` и последующих данных запроса.
- При подтверждении идентификатора соседние записи с тем же подтверждённым
  `CatalogId` объединяются с обеих сторон текущего маршрута. Первая запись
  сохраняет входящий span обложки и состояние страницы. Внешние шаги истории
  остаются доступны. Текущие поколение выборки и загрузочный `MusicTarget`
  сохраняются до следующего перехода.
- Если сохранилась более ранняя запись, её фильтры, издание и цель фокуса
  применяются к активному Detail. Во время загрузки позиция остаётся ожидающей,
  пока раскладка не отобразит её целиком. Уход до этого сохраняет позицию в
  истории. После завершения загрузки применяется доступная граница прокрутки.
  Ручная прокрутка, включая колесо над закреплённой шапкой, возвращение наверх
  и переход к разделу исполнителя, отменяет ожидающее восстановление. История
  сохраняет позицию, выбранную пользователем.
  Если фокус ушёл из рабочей области страницы, цель ждёт следующего перехода
  по истории. Штатное сохранение маршрута продолжается в фоновой записи.
- Вставка адреса `mediadeka://` или публичной ссылки резолвится в фоне; результат
  применяется только если поколение выбора маршрута не изменилось.
- Назад/вперёд восстанавливают маршрут, фильтр, поиск, сортировку и прокрутку.
- Позиция медиатеки содержит ключ строки и смещение. При возврате к списку
  плейлистов локальные строки можно показать сразу. Восстановление ждёт
  готовности выбранного вида и строки из сохранённого источника. Промежуточная
  раскладка не меняет смещение внутри строки. Ручная прокрутка отменяет
  ожидающее восстановление. При явной смене высоты строк сохраняется ключ и
  сбрасывается смещение внутри строки. После завершения загрузки для пропавшего
  ключа используется доступное числовое смещение.
- Вкладка плейлистов получает число строк, данные видимого диапазона и запас
  для ближайшей прокрутки из одной версии SQL-проекции. После смены вкладки,
  фильтра или источника ответы старой выборки отбрасываются. Возврат в уже
  загруженную область отменяет чтение дальнего диапазона. После ошибки чтения
  загруженные строки доступны, новые чтения возобновляются после повторного
  обновления или смены снимка. Сетка и оба режима списка используют ту же
  строку, ключ действия и порядок нажатия.
  Предзагрузка опирается на уже полученные строки текущего окна.
- После отзыва выбранного профиля или источника, вошедшего в снимок
  плейлистов, прежние строки, счётчики и ожидающие чтения сразу снимаются.
  Нажатие на элемент предыдущего кадра не открывает и не закрепляет плейлист.
  Позиция остаётся ожидающей до безопасной замены. Ошибка чтения новой первой
  страницы оставляет список без отозванных данных и позволяет повторить
  построение снимка.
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
    promote -->|earlier page state| Detail
```

## Implementation

- `app2/src/ui/workspace.rs`
- `app2/src/ui/workspace/routes.rs`
- `app2/src/ui/workspace/scrolling.rs`
- `app2/src/ui/components/scroll_viewport.rs`
- `app2/src/ui/music/catalog_route.rs`
- `app2/src/ui/music/collections.rs`
- `app2/src/ui/music/collections/list.rs`
- `app2/src/ui/music/collections/playlist_pages.rs`
- `app2/src/ui/music/collections/views.rs`
- `app2/src/ui/music/detail.rs`
- `app2/src/ui/music/detail/artist_sections.rs`
- `app2/src/ui/music/detail/collapse.rs`
- `app2/src/ui/music/artist_profile.rs`
- `app2/src/ui/music/release_profile.rs`

## Constraints

- Не дублировать навигацию для каждого экрана.
- Переход использует стабильные идентификаторы провайдера.
- Восстановленный при запуске маршрут начинает новую историю без искусственного
  перехода через домашнюю страницу.
