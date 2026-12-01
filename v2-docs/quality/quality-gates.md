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
