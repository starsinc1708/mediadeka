---
id: quality.quality-gates
status: implemented
type: architecture
sources:
  - app2/xtask/src/main.rs
  - docs/QUALITY.md
depends_on:
  - quality.testing-strategy
used_by: []
---

# Quality Gates

## Responsibility

Единая точка проверок в `app2/xtask`; быстрые статические гейты падают до
дорогой компиляции.

## Contracts

```text
cargo xtask quality
cargo xtask quality --full
cargo xtask quality --fast
cargo xtask quality --integration
cargo xtask quality --e2e
cargo xtask quality --smoke
cargo xtask quality --performance
cargo xtask quality --legacy
cargo xtask quality --architecture
cargo xtask quality --security
cargo xtask quality --gui
cargo xtask quality --integrations
cargo xtask quality --docs
cargo xtask quality --comments
cargo xtask quality --fmt
cargo xtask quality --clippy
cargo xtask quality --test
```

## Modes

| Режим | Состав |
| --- | --- |
| `--fast` | Статические гейты, тесты xtask, fmt check, `cargo check --all-targets` |
| `--integration` | Библиотечный набор с локальными интеграционными сценариями |
| `--e2e` | Навигация, libmpv/WASAPI, восстановление очереди, prefetch на Windows |
| `--smoke` | Сборка и нативное открытие и закрытие окна на Windows |
| `--performance` | D3D11 capture High, кадры и JSON-профиль 1920 × 1080 |
| `--full` или без флагов | Статические гейты, fmt, Clippy, библиотечный набор и тесты xtask |

Windows CI кэширует cargo registry, git-зависимости и `app2/target` по хэшу
`Cargo.lock`, затем выполняет fmt, clippy, библиотечные тесты, статические
гейты (включая `--docs` и `--comments`) и сборку приложения.

## Invariants

- `--legacy` запрещает маркеры удалённой Classic-оболочки.
- `--architecture` запрещает импорт GPUI во всех модулях, кроме `ui`, ограничивает
  прямые зависимости `providers` списком `model`, `profile`, `telemetry` и
  запрещает `music → ui/visual`. Проверка работает и на реальном дереве
  (`repository_layers_match_the_declared_boundaries`).
- `--security` ищет `.env`, ключи и запускает `cargo audit`, если он установлен.
- `--gui` требует непустые WGSL-модули.
- `--docs` проверяет уникальность id, существование зависимостей, ссылок и
  путей `sources`.
- `--comments` проверяет добавленные строки изменённых исходников; строковые
  литералы, URL и обязательные лицензионные заголовки не считаются
  комментариями.
- `MEDIADEKA_SKIP_SLOW=1` оставляет статические проверки.

## Implementation

- `app2/xtask/src/main.rs`
- `docs/QUALITY.md`

## Constraints

- Не добавлять второй framework проверок.
- SKIP и BLOCKED не считать PASS.
