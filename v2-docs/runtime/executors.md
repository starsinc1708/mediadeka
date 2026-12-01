---
id: runtime.executors
status: implemented
type: architecture
sources:
  - app2/src/runtime.rs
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
- `runtime::network/database/disk().spawn(closure)` — блокирующая работа на
  собственных ограниченных пулах: 4 сетевых потока, 1 поток БД, 1 дисковый.
  Очереди ограничены (32/64/32), лишняя работа ждёт в future, а не на потоке
  планировщика GPUI.
- `runtime::database().try_spawn(closure)` — необязательная фоновая запись без
  ожидания результата; если очередь заполнена, работа отбрасывается. Так
  аудиопоток обновляет `last_played`, не блокируясь на SQLite.
- Паника задачи ловится пулом, передаётся ожидающему future и возобновляется
  в нём; воркер БД или диска продолжает принимать следующие задачи.
- `cx.background_executor()` — только таймеры, ожидание каналов и короткие
  вычисления; блокирующий HTTP, SQLite, файлы и процессы там не выполняются.
- Долгие подсистемы имеют собственные потоки: `playback::worker`, загрузки,
  scrobble, SoundCloud browser и монитор локальных папок. Монитор держит
  файловые дескрипторы и выполняет сверку SQLite на своём потоке. Изменения
  и запросы на перечитывание проходят через ограниченные каналы. При закрытии
  окна монитор прерывает сканирование и завершает ожидающие запросы Windows.

## Invariants

- Foreground: только состояние, layout, ввод и рендер.
- SQLite, файлы, HTTP и декодирование не выполняются в `Render` и в
  синхронных обработчиках UI.
- Результат фоновой операции применяется только если маршрут/поколение/отмена
  всё ещё совпадают с запросом.
- Количество параллельных загрузок ограничено провайдером и очередью
  воспроизведения.

## Known Debt

- Таймеры и анимации скрытых представлений гасятся точечно; единый
  реестр владельцев задач отсутствует.
- `providers/spotify/librespot.rs` создаёт tokio runtime и вызывает
  `block_on`; это безопасно только потому, что вызов уже находится на
  сетевом пуле, а не на планировщике GPUI.
- Часть смешанных сетевых и SQLite-сценариев (`ui::home::feeds`,
  `ui::login`, `ui::lyrics`) выполняется на сетевом пуле целиком. Разделение
  на сетевую и БД-фазы потребует двухфазного применения результата.
- Синхронные WinRT SMTC-вызовы выполняются из 150-мс опроса плеера на
  foreground; отдельный поток панели не реализован.

## Testing

В тестовой сборке одноразовые задания пула выполняются inline, чтобы
детерминированные тесты GPUI сохраняли порядок. Нативный E2E запускает процессы
с `MEDIADEKA_NATIVE_E2E=1` и использует production-пулы. Для задач с прогрессом
GPUI background task опрашивает dispatcher до чтения канала. Сам пул проверяется
`runtime::tests::bounded_pool_runs_work_off_the_calling_thread` и
`runtime::tests::a_panicking_job_does_not_kill_the_pool` через `dispatch`.

## Implementation

- `app2/src/ui.rs` — подписки, visibility, shutdown.
- `app2/src/ui/history/jobs.rs` — журнал прослушивания.
- `app2/src/ui/music.rs` — `run_job`.
- `app2/src/playback/worker.rs` — поток воспроизведения.
