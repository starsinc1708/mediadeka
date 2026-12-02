---
id: quality.quality-gates
status: implemented
type: architecture
sources:
  - app2/xtask/src/main.rs
  - app2/examples/capture_window/studio/visibility_power.rs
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

Для профилирования видимого окна `capture-window --visibility-power <каталог>`
записывает пять фаз по пять секунд. JSON содержит число отсчётов, P50/P95/P99
для времени GPUI Draw на CPU и интервалов между окончаниями Present.
Интервалы Present отражают темп предъявления кадров, а не время работы GPU.
Скрытая и свёрнутая фазы проверяют отсутствие Draw/Present при продолжающемся
воспроизведении. Полное время offscreen рендера с readback измеряет
отдельный режим `--performance`.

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

## RustSec

Проверка `Cargo.lock` от 2026-12-02 подтвердила закрытие advisory для
`cookie` после обновления до 0.18.3 и для `url` до 2.5.9. Проверка всё ещё
возвращает ошибку для `quick-xml` 0.38.4 и `rsa` 0.9.10. Их ограничения
берутся из закреплённого `librespot-core`. Переход на исправленные версии
требует обновить или исправить эту зависимость и повторить приёмку Spotify.
[RUSTSEC-2026-0194](https://rustsec.org/advisories/RUSTSEC-2026-0194)
[RUSTSEC-2026-0195](https://rustsec.org/advisories/RUSTSEC-2026-0195)
[RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071)

## Constraints

- Не добавлять второй framework проверок.
- SKIP и BLOCKED не считать PASS.
