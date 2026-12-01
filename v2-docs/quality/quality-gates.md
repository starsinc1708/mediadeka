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
| `--fast` | статические гейты, fmt check, `cargo check --all-targets` |
| `--integration` | provider-тесты и библиотечный набор |
| `--e2e` | сборка и `scripts/check-window.ps1` на Windows |
| `--full` или без флагов | статические гейты, fmt, clippy, тесты, providers |

Windows CI кэширует cargo registry, git-зависимости и `app2/target` по хэшу
`Cargo.lock`, затем выполняет fmt, clippy, библиотечные тесты, статические
гейты (включая `--docs` и `--comments`) и сборку приложения.

## Invariants

- `--legacy` запрещает маркеры удалённой Classic-оболочки.
- `--architecture` запрещает импорт GPUI в доменных и инфраструктурных слоях.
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
