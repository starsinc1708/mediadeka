---
id: runtime.executors
status: implemented
type: architecture
sources:
  - app2/src/ui.rs
  - app2/src/ui/history/jobs.rs
  - app2/src/ui/music.rs
  - app2/src/playback/worker.rs
depends_on: []
used_by:
  - architecture.overview
  - runtime.graceful-shutdown
  - gui.navigation
  - gui.interaction
  - media.local-library
---

# Исполнители

## Responsibility

Разделить работу по характеру нагрузки: события и рендер интерфейса,
асинхронный ввод-вывод, база данных, блокирующий ввод-вывод, вычисления.

## Contracts

```rust
cx.spawn(async move |view, cx| { ... });
cx.spawn_in(window, async move |view, cx| { ... });
cx.background_executor().spawn(async move { work() }).await;
```

- `cx.spawn`/`spawn_in` — foreground-задачи, видят сущность и окно.
- `background_executor().spawn` — фоновый пул GPUI; внутри допустим ограниченный
  блокирующий вызов, но не долгая сеть без собственного ограничения.
- Долгие подсистемы имеют собственные потоки: `playback::worker`,
  загрузки, scrobble, SoundCloud browser.

## Invariants

- Foreground: только состояние, layout, ввод и рендер.
- SQLite, файлы, HTTP и декодирование не выполняются в `Render` и в
  синхронных обработчиках UI.
- Результат фоновой операции применяется только если маршрут/поколение/отмена
  всё ещё совпадают с запросом.
- Количество параллельных загрузок ограничено провайдером и очередью
  воспроизведения.

## Known Debt

- Часть фоновых задач GPUI всё ещё выполняет синхронный HTTP/диск внутри
  future (`providers` в `run_job`, обложки). Ограничение — таймауты агента
  (6 с соединение, 12 с запрос) и один воркер на задачу; отдельный
  blocking-пул не выделен.
- Таймеры и анимации скрытых представлений гасятся точечно; единый
  реестр владельцев задач отсутствует.

## Implementation

- `app2/src/ui.rs` — подписки, visibility, shutdown.
- `app2/src/ui/history/jobs.rs` — журнал прослушивания.
- `app2/src/ui/music.rs` — `run_job`.
- `app2/src/playback/worker.rs` — поток воспроизведения.
