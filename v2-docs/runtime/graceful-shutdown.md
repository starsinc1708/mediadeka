---
id: runtime.graceful-shutdown
status: implemented
type: architecture
sources:
  - app2/src/ui/workspace/startup.rs
  - app2/src/media_session/windows.rs
  - app2/src/ui/history/jobs.rs
  - app2/src/ui/appearance.rs
  - app2/src/ui/integrations.rs
  - app2/src/ui/panel.rs
  - app2/src/ui/likes.rs
  - app2/src/ui/workspace/pins/commands.rs
  - app2/src/ui/music/collections/views.rs
  - app2/src/ui/login.rs
  - app2/src/state.rs
  - app2/src/storage/local_changes.rs
depends_on:
  - runtime.executors
  - persistence.database
used_by:
  - architecture.overview
related:
  - decision.shutdown-gate
---

# Завершение приложения

## Responsibility

Не терять likes, закрепления, настройки панели и представление коллекции при
закрытии окна; ограничить ожидание по времени.

## Contracts

```rust
impl MainView {
    fn close_after_saved_route(&mut self, window: &Window, cx: &mut Context<Self>) -> bool;
    fn finish_shutdown(&mut self, cx: &mut Context<Self>);
    fn shutdown_pending(&self) -> bool;
}

const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);
const SHUTDOWN_LOCAL_GRACE: Duration = Duration::from_secs(7);
```

## Invariants

- `on_window_should_close` откладывает разрушение HWND до завершения записей
  и остановки потока системной медиапанели Windows.
- Кнопка закрытия в заголовке использует тот же предикат, что системный
  запрос закрытия окна.
- `shutdown_pending` учитывает маршрут, историю и снимок очереди, закрепления,
  панель, локальные лайки, оформление, вид коллекции, параметры прослушивания,
  выбор назначений лайков и политику загрузки оригиналов. Чтение панели без ожидающих изменений
  не задерживает выход. Изменение ширины записывается и при закрытии окна
  во время перетаскивания.
- `shutdown_pending` учитывает вход, подключение, отключение, переключение
  аккаунта и выбор гостя. Вход и подключение, ожидающие авторизацию, можно
  отменить после сетевого интервала. Запрос, который приступил к локальной
  записи учётных данных, ожидает результат по правилам локальных операций.
  Завершение или отмена вызывает `finish_shutdown`. Запросы `Startup` и
  `Refresh` выход не задерживают.
- Каждый writer вызывает `finish_shutdown`. После сохранений запрос закрывает
  каналы панели. Поток отбрасывает ожидающий снимок, завершает уже начатый
  вызов, отписывается от SMTC и освобождает WinRT. GPUI асинхронно ждёт
  завершения и затем снимает окно через `cx.defer` и `window.remove_window()`.
  Буферизованные команды панели после закрытия канала игнорируются.
- `SHUTDOWN_GRACE` ограничивает ожидание удалённых лайков и авторизации
  `SignIn`/`Connect`. Запрос помечает переход к записи под тем же мьютексом,
  который выдаёт разрешение на commit. После трёх секунд обработчик закрытия
  использует `try_lock`. Если запрос ещё ожидает авторизацию, выставляется
  отмена и результат больше не принимается. Занятый мьютекс, начатая запись
  и подтверждённый commit сохраняют запрос в очереди завершения.
  Сохранение маршрута и пользовательских настроек завершается независимо от
  сетевого таймера.
- Если локальная запись ещё ожидает через дополнительные 7 секунд, окно
  остаётся открытым, а пользователь видит сообщение. Запись продолжает
  выполняться, повторный запрос закрытия снова проверяет её состояние.
  Ожидание SMTC начинается после сохранений и не использует таймер записи.
- Изменения закреплений, панели, вида коллекции, локальных настроек и маршрута записываются сначала
  в `local_change`. Изменение и удаление строки журнала выполняются одной
  транзакцией. Повторный запуск восстанавливает очередь по порядку, включая
  относительное перемещение закреплений, которое должно применяться ровно один раз.
  Нераспознанный формат и окончательные ошибки применения переносятся в
  `invalid_local_change` с причиной, чтобы остальные намерения могли
  примениться. Уникальный идентификатор в payload позволяет сообщить об
  отказе конкретной записи, даже если её обработал другой процесс.
  Временная ошибка SQLite оставляет очередь для повтора и возвращает состояние
  ожидания применения. Закрепления повторяют ту же запись, блокируют повторное
  относительное перемещение в том же направлении и допускают закрытие, когда
  больше нет незаписанных команд.
- Запись уже авторизованной учётной записи скробблинга завершается перед
  закрытием. Ключи и токены не попадают в `local_change`.
- Изменения панели и вида коллекции обновляют только затронутые поля.
  Работа фонового сохранения не теряет другой параметр при быстрых действиях.
- Намерение изменить избранное записывается в `liked_remote_change` до
  сетевого вызова (`state=0`). Штатное завершение не обязано ждать сеть:
  незавершённое намерение переживает перезапуск и повторяется из
  `ConnectionMaintenance::poll` после восстановления сессии; ошибка сети
  оставляет его, отказ площадки удаляет.

## Data Flow

```mermaid
sequenceDiagram
    participant W as Close request
    participant V as MainView
    participant S as Writers
    participant M as Windows SMTC
    W->>V: close_after_saved_route
    V->>S: final checkpoints and flush
    alt pending local writes or remote grace
        V-->>W: false, wait
        S->>V: finish_shutdown
    end
    opt SMTC worker still running
        V->>M: close channels
        M-->>V: worker finished
    end
    V->>W: allow window removal
```

## Implementation

- `app2/src/ui/workspace/startup.rs` — ворота закрытия и таймер.
- `app2/src/storage/local_changes.rs` — журнал локальных изменений и повтор.
- `app2/src/storage/likes.rs`, `app2/src/music/likes.rs` — намерение и повтор.
- `app2/src/ui/history/jobs.rs` — журнал.
- `app2/src/ui/panel.rs`, `app2/src/ui/likes.rs`,
  `app2/src/ui/workspace/pins/commands.rs`,
  `app2/src/ui/music/collections/views.rs` — владельцы записей.

## Constraints

- Не ждать сетевые операции воспроизведения.
- WinRT не гарантирует отмену синхронного запроса. Окно сохраняет HWND до
  подтверждения остановки SMTC. Поток интерфейса продолжает принимать события.
- Принудительное завершение процесса восстанавливает только намерения, чей
  первый `INSERT` уже закоммичен. Если сам профиль недоступен для записи,
  ошибки SQLite отображаются или выводятся в stderr по владельцу настройки.
- `cargo test --locked --features capture --lib staged_local_changes_survive_process_kill_and_replay_once`
  запускает дочерний процесс, убивает его с незакрытой транзакцией применения и
  проверяет повторное открытие профиля и однократное применение перемещения.
- Нативный сценарий `check-native-e2e.ps1 -Scenario Lifecycle` удерживает
  SQLite `IMMEDIATE` до истечения ожидания и проверяет повторное закрытие
  окна и данные после нового открытия профиля.
- `native_shutdown_closes_when_remote_login_is_still_pending` подаёт
  Win32 `WM_CLOSE` при ожидающем запросе входа и проверяет отмену после
  сетевого интервала и снятие окна.
