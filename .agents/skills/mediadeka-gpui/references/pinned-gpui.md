# Проверенные ориентиры GPUI Mediadeka

Ревизия: `af0cc28193ba62dc5377a6e95d04f7a47634e7bc`.
Проверять при каждом обновлении `gpui` в `app2/Cargo.toml`.

## API, подтверждённые в исходниках ревизии

| Ориентир | Файл в checkout GPUI |
| --- | --- |
| `Render::render(&mut self, &mut Window, &mut Context<Self>)` | `crates/gpui/src/element.rs` |
| `Context::spawn`, `spawn_in` | `crates/gpui/src/app/context.rs` |
| `App::background_executor`, `AsyncApp::background_executor` | `crates/gpui/src/app.rs`, `crates/gpui/src/app/async_context.rs` |
| `TestAppContext` | `crates/gpui/src/app/test_context.rs` |
| `#[gpui::test]`, `#[gpui::bench]`, `bench-support` | `crates/gpui_macros`, `crates/gpui/src/app`, `crates/gpui/Cargo.toml` |
| `WindowHandle`, `AnyWindowHandle`, `AsyncApp` | `crates/gpui/src/app`, `crates/gpui/src/window.rs` |

## Фактические шаблоны Mediadeka

- `app2/src/ui/workspace/startup.rs` — `cx.spawn_in(window, ...)` и применение
  результата к живому представлению.
- `app2/src/ui/lyrics/prefetch.rs` — фоновая задача с сохранённым `Task`.
- `app2/src/ui/shared_room.rs` — поколение и отмена при смене состояния.
- `app2/src/ui/workspace/pins.rs` — `FocusHandle`, `ListState` и виртуальный
  список.
- `app2/src/ui/assets/tests/native.rs` — нативное окно GPUI, readback и
  проверка ресурсов.
- `app2/examples/capture_window` — штатные сценарии кадров и A11y.

## Команды проверки

Из `app2/`:

```powershell
cargo tree -i gpui
cargo fmt --all -- --check
cargo clippy --locked --features capture,embedded-dxbc --all-targets -- -D warnings
cargo xtask quality --architecture --gui --docs --comments
```

Для нативного окна используй отдельный `CARGO_TARGET_DIR` этого worktree.
`CARGO_HOME` и sccache переиспользовать можно; бинарь другого worktree — нельзя.

## Ограничения

- Не считать upstream-документацию Zed доказательством API этого форка.
- Не переносить `gpui-kit`-компоненты, `gpui_kit::*`, `h_flex`/`v_flex`,
  `TestWindowExt` и `TestAppContextExt::wait_for` без проверки: этих слоёв в
  форке нет. Используй `guise` и нативные `TestAppContext`-вызовы.
- Не фиксировать в спецификации номера строк: они устаревают.
