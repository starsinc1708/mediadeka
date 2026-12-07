---
name: mediadeka-gpui
description: Изменяй интерфейс Mediadeka на GPUI с учётом закреплённого форка, границы ui, исполнителей, фокуса, виртуализации, Fluid Glass и нативных проверок.
---

# GPUI в Mediadeka

1. Прочитай [обзор архитектуры](../../../v2-docs/architecture/overview.md),
   [границы модулей](../../../v2-docs/architecture/module-boundaries.md),
   [исполнители](../../../v2-docs/runtime/executors.md),
   [взаимодействие](../../../v2-docs/gui/interaction.md),
   [навигацию](../../../v2-docs/gui/navigation.md) и
   [локализацию](../../../v2-docs/gui/localization.md). Найди существующее
   представление, компонент и сценарий приёмки до создания нового.
2. Сверь API с фактической ревизией GPUI
   `af0cc28193ba62dc5377a6e95d04f7a47634e7bc` из `app2/Cargo.toml` и
   локальным checkout. Не переноси примеры из другого форка или свежего
   upstream без проверки. Полезные и проверенные ориентиры собраны в
   [pinned-gpui.md](references/pinned-gpui.md).
3. Держи GPUI внутри `ui`. Модули `state`, `music`, `playback`, `providers`,
   `storage` и `model` не импортируют GPUI. `media_session` получает
   `RawWindowHandle` от UI. Новые площадки добавляй адаптером, без изменения
   экранов.
4. Соблюдай жизненный цикл представления: `Entity`/`WeakEntity`, `Context`,
   `Render`, `spawn`/`spawn_in`, сохранённый `Task`, отмена при закрытии,
   проверка маршрута и поколения перед применением результата. Не удерживай
   сильную ссылку там, где нужен `WeakEntity`.
5. Не выполняй SQLite, HTTP, файловый ввод-вывод и декодирование в `Render`,
   обработчиках ввода или `cx.spawn`. Используй пулы `runtime::network`,
   `session`, `database`, `disk`, `compute`; `cx.background_executor()` — только
   таймеры, каналы и короткие вычисления. Очереди ограничены, интерактивная
   работа имеет приоритет.
6. Переиспользуй `ui/design_system`, `ui/components`, `ui/fluid_glass` и
   существующие токены. Не создавай вторую оболочку и не дублируй материал,
   контрол или геометрию. Длительные анимации не запускай в скрытом или
   неактивном окне.
7. Проверяй доступность и клавиатуру вместе с раскладкой: `FocusHandle`,
   видимый фокус, порядок Tab, `Role`, доступное имя, возврат фокуса после меню
   или диалога, достижимость при 800 × 400 DIP и повышенном DPI.
8. Учитывай платформы: Windows использует D3D11 и встроенный DXBC с откатом на
   WGSL; Linux — Wayland/X11; macOS — `font-kit` и Metal. Не добавляй
   платформенную зависимость без проверки соответствующей ветки CI.
9. Проверяй изменение на обычном входе: `#[gpui::test]` с фиксированным seed
   и `TestAppContext` для entities/actions/async, нативный сценарий для окна и
   GPU. Не увеличивай `retries`, чтобы скрыть нестабильность. Замеры кадров
   выполняй на production-подобной сборке, не смешивая `test-support` с
   `bench-support`. Затем `cargo fmt --all -- --check`,
   `cargo clippy --locked --features capture,embedded-dxbc --all-targets -- -D warnings`,
   применимые тесты и `cargo xtask quality --architecture --gui --docs --comments`.
   Визуальную часть принимай по
   [mediadeka-visual-acceptance](../mediadeka-visual-acceptance/SKILL.md).
10. Не добавляй комментарии в исходники. Контракты выражай типами и именами,
    архитектурные причины и ограничения — спецификацией в `v2-docs/`.

## Границы

- Не копируй компоненты и ассеты из Zed или gpui-kit без подтверждённых прав,
  ревизии и совместимости API.
- Не подключай второй UI-фреймворк и не обходи `cargo xtask quality --architecture`.
- Не добавляй обязательные MCP-серверы, браузерные расширения и внешние
  сервисы ради UI-проверки.
