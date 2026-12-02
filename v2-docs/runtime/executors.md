---
id: runtime.executors
status: implemented
type: architecture
sources:
  - app2/src/runtime.rs
  - app2/src/ui.rs
  - app2/src/ui/history/jobs.rs
  - app2/src/ui/music.rs
  - app2/src/ui/player.rs
  - app2/src/media_session.rs
  - app2/src/media_session/windows.rs
  - app2/src/playback/worker.rs
depends_on: []
used_by:
  - architecture.overview
  - runtime.graceful-shutdown
  - gui.navigation
  - gui.interaction
  - media.local-library
  - quality.testing-strategy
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
- `runtime::network()` — блокирующий HTTP и провайдерские запросы: 4 потока,
  очередь 32.
- `runtime::session()` — длительные ожидания входа (device code, WebView,
  OAuth-callback, Soloist): 2 потока, очередь 8; не отнимает сетевые потоки.
- `runtime::database()` — SQLite и системный vault: 1 поток, очередь 64.
- `runtime::disk()` — файлы, каталоги, кэш обложек: 1 поток, очередь 32.
- `runtime::compute()` — декодирование изображений, палитры, растеризация
  текстур: 1–4 потока, очередь 32.
- `spawn_with(Priority, closure)` ставит `Interactive` или `Background`;
  интерактивные задания разбираются раньше фоновых. `spawn` — `Interactive`.
- Будущий результат, снятый до запуска задания, отменяет постановку и
  немедленно освобождает место в очереди; извлечение воркером тоже освобождает
  место до выполнения, поэтому работающие задания в ёмкость очереди не входят.
  Выполняющаяся работа проверяет
  `AtomicBool`/поколение, переданные вызывающим кодом.
- `runtime::wait(future)` переводит синхронную фазу на пул другой природы; он
  вызывается только из задания пула или при старте процесса до GPUI.
- `runtime::database().try_spawn(closure)` — необязательная фоновая запись без
  ожидания результата; если очередь заполнена, работа отбрасывается.
- Паника задачи ловится пулом, передаётся ожидающему future и возобновляется
  в нём; воркер продолжает принимать следующие задачи.
- `cx.background_executor()` — только таймеры, ожидание каналов и короткие
  вычисления; блокирующий HTTP, SQLite, файлы и процессы там не выполняются.
- Долгие подсистемы имеют собственные потоки: `playback::worker`, загрузки,
  scrobble, SoundCloud browser, монитор локальных папок и системная
  медиапанель Windows.
- GPUI передаёт медиапанели целый снимок без ожидания. В очереди помещается
  один снимок. Новый заменяет ожидающий, включая пустой снимок, который
  убирает метаданные. Поток панели инициализирует WinRT MTA, получает SMTC
  для HWND GPUI, последовательно публикует снимки и освобождает объекты WinRT.
  Изменения статуса, навигации, обложки и позиции вычисляются от последнего
  применённого снимка. Команды Windows отдельно возвращаются в GPUI через
  прежний обработчик плеера в порядке постановки в канал.

## Invariants

- Foreground: только состояние, layout, ввод и рендер.
- SQLite, файлы, HTTP и декодирование не выполняются в `Render` и в
  синхронных обработчиках UI.
- Первое открытие профиля и чтение оформления выполняются на пуле БД до
  создания окна (`Appearance::preload`).
- Результат фоновой операции применяется только если маршрут/поколение/отмена
  всё ещё совпадают с запросом.
- Количество параллельных загрузок ограничено провайдером и очередью
  воспроизведения.

## Known Debt

- Таймеры и анимации скрытых представлений гасятся точечно; единый
  реестр владельцев задач отсутствует.
- Часть смешанных сетевых и SQLite-сценариев (`ui::home::feeds`,
  `ui::login`, `ui::lyrics`, загрузка страниц) выполняет обе фазы в одном
  задании сетевого или сессионного пула; запись и чтение SQLite внутри таких
  заданий короткие, но не сериализованы пулом БД.
- Блокировка загрузки обложки удерживается на время сетевого и дискового
  этапов; параллельные варианты одного источника ждут её на сетевом пуле.

## Testing

В тестовой сборке одноразовые задания пула выполняются inline, чтобы
детерминированные тесты GPUI сохраняли порядок. Нативный E2E запускает процессы
с `MEDIADEKA_NATIVE_E2E=1` и использует production-пулы. Дополнительно
`MEDIADEKA_STRICT_EXECUTORS=1` включает проверку: SQLite и файловый ввод-вывод
обложек паникуют на потоке, открывшем окно. Пять E2E-сценариев проходят с этим
режимом; он поймал три синхронных чтения в capture-хелперах. Для задач с
прогрессом GPUI background task опрашивает dispatcher до чтения канала. Сам пул
проверяется `runtime::tests::bounded_pool_runs_work_off_the_calling_thread`,
`interactive_work_overtakes_queued_background_work`,
`dropping_a_queued_job_skips_it_and_releases_capacity`,
`a_full_queue_rejects_optional_work` и
`a_panicking_job_does_not_kill_the_pool`.

## Implementation

- `app2/src/ui.rs` — подписки, visibility, shutdown.
- `app2/src/ui/history/jobs.rs` — журнал прослушивания.
- `app2/src/ui/music.rs` — `run_job`.
- `app2/src/playback/worker.rs` — поток воспроизведения.
- `app2/src/media_session/windows.rs` — последовательный поток WinRT SMTC.
