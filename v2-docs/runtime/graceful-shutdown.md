---
id: runtime.graceful-shutdown
status: implemented
type: architecture
sources:
  - app2/src/ui/workspace/startup.rs
  - app2/src/ui/history/jobs.rs
  - app2/src/ui/panel.rs
  - app2/src/ui/likes.rs
  - app2/src/ui/workspace/pins/commands.rs
  - app2/src/ui/music/collections/views.rs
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
    fn close_after_listening(&mut self, window: &Window, cx: &mut Context<Self>) -> bool;
    fn finish_shutdown(&mut self, cx: &mut Context<Self>);
    fn shutdown_pending(&self) -> bool;
}

const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);
```

## Invariants

- `on_window_should_close` возвращает `false`, пока не завершены записи.
- `shutdown_pending` учитывает: журнал истории, writer закреплений, состояние
  панели (load/save/dirty), записи likes, сохранение вида коллекции.
- Каждый writer вызывает `finish_shutdown`; последний снимает окно через
  `cx.defer` и `window.remove_window()`.
- По истечении `SHUTDOWN_GRACE` окно закрывается принудительно; факт
  незавершённой записи пишется в stderr.
- Маршрут сохраняется до проверки пользовательских записей.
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
    W->>V: close_after_saved_route
    alt route writer active
        V-->>W: false, wait
    else
        V->>S: final checkpoints and flush
        alt pending writes
            V-->>W: false
            S->>V: finish_shutdown
            V->>W: remove_window
        else
            V-->>W: true
        end
    end
```

## Implementation

- `app2/src/ui/workspace/startup.rs` — ворота закрытия и таймер.
- `app2/src/storage/likes.rs`, `app2/src/music/likes.rs` — намерение и повтор.
- `app2/src/ui/history/jobs.rs` — журнал.
- `app2/src/ui/panel.rs`, `app2/src/ui/likes.rs`,
  `app2/src/ui/workspace/pins/commands.rs`,
  `app2/src/ui/music/collections/views.rs` — владельцы записей.

## Constraints

- Не ждать сетевые операции воспроизведения.
- Не удалять окно, пока пишутся пользовательские данные, кроме истечения
  предельного времени.
