---
id: quality.agent-skills
status: active
type: policy
sources:
  - AGENTS.md
  - .agents/skills/mediadeka-issue-workflow/SKILL.md
  - .agents/skills/mediadeka-docs-sync/SKILL.md
  - .agents/skills/mediadeka-quality-review/SKILL.md
  - .agents/skills/mediadeka-technology-research/SKILL.md
  - .agents/skills/mediadeka-gpui/SKILL.md
  - .agents/skills/mediadeka-gpui/references/pinned-gpui.md
  - .agents/skills/mediadeka-rust/SKILL.md
  - .agents/skills/mediadeka-defect-diagnosis/SKILL.md
  - .agents/skills/mediadeka-architecture-review/SKILL.md
  - .agents/skills/mediadeka-profiling/SKILL.md
  - .agents/skills/mediadeka-profiling/references/measurement-matrix.md
  - .agents/skills/mediadeka-visual-acceptance/SKILL.md
depends_on:
  - quality.engineering-directive
  - quality.quality-gates
used_by:
  - quality.agent-orchestration
related:
  - quality.testing-strategy
  - quality.performance-baseline
  - quality.visual-matrix
---

# Проектные Agent Skills

## Назначение

Каталог связывает проектные навыки Mediadeka с ролями агентов, типами задач
Linear, источниками, ревизиями, лицензиями и ограничениями. Навыки уточняют
порядок работы, но не заменяют [AGENTS.md](../../AGENTS.md),
[регламент LEAD](../LEAD-PROTOCOL.md), Linear и архитектурные контракты
`v2-docs/`.

## Права использования

Навыки и агенты не интерпретируют лицензии, Terms of Use и условия API/SDK и не
принимают на их основании продуктовые решения. Владелец изучает эти документы и
определяет допустимость использования. Технические GO/NO-GO по
работоспособности, производительности, стабильности, архитектуре,
сопровождению, безопасности и подтверждённым техническим ограничениям
разрешены; юридические и лицензионные GO/NO-GO остаются за владельцем.

Если навыку нужен вопрос о правах, он готовит владельцу ссылку, конкретный
вопрос, планируемую функцию, технические варианты и требуемое решение.
Используется `OWNER_REVIEW_REQUIRED`, а не `PROHIBITED`, `FORBIDDEN` или
юридический `NO-GO`. Нерешённый вопрос не останавливает независимую техническую
работу; выделяется только действие, требующее подтверждённых прав. Заявленная
лицензия источника в таблицах ниже — непроверенный upstream-факт, а не
подтверждённое право использования.

## Активация в Codex

Проверено 2026-12-06 на Codex CLI 0.167.0 по официальной документации
`https://developers.openai.com/codex/skills`:

- Codex читает `.agents/skills` из текущего каталога, родительских каталогов и
  корня репозитория, а также пользовательские, административные и системные
  каталоги. Медиадека использует корневой `.agents/skills`.
- Каждый навык — каталог с `SKILL.md`; обязательны `name` и `description`.
  Дополнительные каталоги `references/`, `scripts/`, `assets/`, `agents/`
  необязательны.
- Явный вызов: `$mediadeka-gpui` в Codex CLI. Неявный вызов выбирается по
  `description`. Начальный список навыков ограничен примерно 2% контекста или
  8 000 символов, поэтому описания короткие и различающиеся.
- Изменения обнаруживаются автоматически; при отсутствии обновления нужно
  перезапустить Codex.
- В библиотеке нет hooks, MCP-серверов, исполняемых скриптов, сетевых вызовов,
  платных API и внешних сервисов. Все файлы — Markdown.

## Роли и задачи

| Роль или задача | Навыки | Примеры из очереди |
| --- | --- | --- |
| LEAD, координация, декомпозиция | `mediadeka-issue-workflow`, `mediadeka-technology-research`, `mediadeka-architecture-review`, `mediadeka-quality-review` | TIM-65, исследовательские карточки |
| Technology Researcher | `mediadeka-technology-research`, `mediadeka-docs-sync` | TIM-40, TIM-47, #60 |
| Rust/GPUI Implementer | `mediadeka-rust`, `mediadeka-gpui`, `mediadeka-defect-diagnosis`, `mediadeka-docs-sync` | #61, #64, #74, #75 |
| Defect Diagnostician | `mediadeka-defect-diagnosis`, `mediadeka-rust`, `mediadeka-gpui`, `mediadeka-profiling` | #68 (исторический), #74, #75 |
| Performance Engineer | `mediadeka-profiling`, `mediadeka-rust`, `mediadeka-visual-acceptance` | #30, #31 |
| Visual QA | `mediadeka-visual-acceptance`, `mediadeka-gpui` | #27, #28 |
| Independent Reviewer | `mediadeka-quality-review`, `mediadeka-architecture-review` | существенные PR |

Навыки не создают новых карточек и не меняют приоритеты. Если подходящего
навыка нет, достаточно минимального проектного `SKILL.md`; дублировать процесс
в нескольких навыках не нужно.

## Состав библиотеки

| Навык | Назначение | Дополнительно |
| --- | --- | --- |
| `mediadeka-issue-workflow` | Путь задачи Linear от зависимостей до интеграции | сохранён без изменения процесса |
| `mediadeka-docs-sync` | Согласование кода и `v2-docs` | сохранён |
| `mediadeka-quality-review` | Независимое ревью и вердикт | сохранён, ссылается на архитектурную линзу |
| `mediadeka-technology-research` | Исследование технологии, технической совместимости и вопросов владельцу | матрица вариантов, техническое решение и `OWNER_REVIEW_REQUIRED` при необходимости |
| `mediadeka-gpui` | GPUI, состояние, исполнители, фокус, Fluid Glass | `references/pinned-gpui.md` |
| `mediadeka-rust` | Rust 1.100.0, edition 2024, SQLite, FFI, проверки | без обязательного TDD |
| `mediadeka-defect-diagnosis` | Воспроизведение, первопричина, доказательство исправления | baseline/patched evidence |
| `mediadeka-architecture-review` | Границы, контракты, конкурентность, данные, платформы | дополняет `mediadeka-quality-review` |
| `mediadeka-profiling` | Сборка, Draw, Present, D3D11, память, SQLite, звук | `references/measurement-matrix.md` |
| `mediadeka-visual-acceptance` | Матрица 17 × 7, кадр + A11y, DPI, фокус | без внешней дизайн-системы |

## Источники и лицензии

Заявленные лицензии и SPDX-идентификаторы ниже — непроверенные upstream-факты
для атрибуции и технического обзора. Они не являются юридическим выводом и не
подтверждают право использования; окончательную проверку выполняет владелец.

Материалы изучены на указанных ревизиях. Текст навыков написан заново на
русском языке; код, шаблоны, hooks, ассеты и проза источников не копировались.
Для источников с заявленными ShareAlike или без указанной лицензии использованы
только идеи и проверенные на коде Mediadeka практики; права подтверждает
владелец.

| Источник | Ревизия | Заявленная лицензия (не проверена) | Что проверено и использовано |
| --- | --- | --- | --- |
| `obra/superpowers` | `22f0b463e7a5e579904dd6211a520321035526f7` | MIT | дисциплина воспроизведения, проверки гипотез и доказательств; hooks, SDD-каталог и brainstorming-сервер не импортированы |
| `zed-industries/zed` | `344bcda06a42124147911e689684d48a8853ef6b` | заявлено GPL-3.0-or-later; права — `OWNER_REVIEW_REQUIRED`; в репозитории также Apache-2.0 компоненты | ориентиры GPUI API, тестов и bench; текст, код и ассеты не копировались |
| `longbridge/gpui-kit` | `3a368a79644313f05572178b46472c47f97c0291` | навыки Apache-2.0; исходные `website/docs/coding-guides.md` и `website/docs/design-guides.md` — CC BY 4.0 | идеи компонентов, раскладки и тестов; в Mediadeka текст не копировался; без `gpui_kit::*` |
| `mattpocock/skills` | `c31e1691f9d22911b0819d8bf8e4624fdf190a9f` | MIT | исследование по первоисточникам, agent brief, two-axis review; собственная настройка трекера не импортирована |
| `trailofbits/skills` | `149d7b21f4067765b82e67029730b42d228ef4b4` | CC-BY-SA-4.0 | evidence ladder, независимая проверка, regression scope; clean-room |
| `full-stack-skills/rust-skills` | `b8a6af74af28ee86b8cbbbc3075cde0b31a5155e` | Apache-2.0; часть OpenSpec-навыков MIT | Rust workspace, unsafe/FFI, performance, review; без OpenSpec |
| `microsoft/win-dev-skills` | `a23a1df21bdd30967317cfcdab1f2874862ce3d0` | MIT | WinDbg evidence ladder и exception triage; без обязательного отчёта |
| `microsoft/winappCli` | `9cf334b32db4cce771bcb9d9b8b4e75b66bec92a` | MIT | MSIX, identity, signing, sparse package; CLI не устанавливался |
| `pbakaus/impeccable` | `2c8eadfe116fd49e53ac8bc7e0b90495758335e5` | Apache-2.0; `NOTICE.md` и отдельные лицензии ассетов | два независимых прохода, evidence honesty, контраст и состояния; без бинарника, hooks и телеметрии |
| `github/awesome-copilot` | `43a11657b19afaa96568f4736a14f80583b8f583` | MIT; у части навыков собственная лицензия | visual checklist, capture hygiene, evidence map; без Uizze и MCP |
| `android/skills` | `34c494c3338b336e14c8b7af7f64da7c119a7884` | Apache-2.0 | слои profiling evidence, ANR-подход, screenshot + UI tree; без SDK и `trace_processor` |
| `huggingface/skills` | `b76dfd959d2b2efdd4ccd385df702a962b659cf2` | Apache-2.0 | эвристики «первая ошибка» и «байты + логи»; без MCP и облака |
| `openai/plugins` | `981b02c0c44058b595f3b4180002c3ae3c806d40` | корневой лицензии нет; лицензии плагинов различаются, часть проприетарна | только структура навыков, плагинов и идей валидации; материалы не копировались |

### Происхождение новых навыков

Ревизии и лицензии источников — в таблице выше.

| Навык | Основной источник | Что подтверждено |
| --- | --- | --- |
| `mediadeka-technology-research` | `mattpocock/skills`, `obra/superpowers` | исследование по первоисточникам и evidence gate; идеи, не текст; Codex-совместимый `name`/`description` |
| `mediadeka-gpui` | `zed-industries/zed`, `longbridge/gpui-kit` | API сверен с pinned GPUI `af0cc281…`; `gpui_kit::*` отсутствует; Zed-текст не копировался |
| `mediadeka-rust` | `full-stack-skills/rust-skills`, `microsoft/win-dev-skills` | Rust 1.100.0/edition 2024, `rusqlite` 0.43 и libmpv сверены с `app2`; OpenSpec и обязательный TDD не импортированы |
| `mediadeka-defect-diagnosis` | `obra/superpowers`, `trailofbits/skills` | воспроизведение, гипотезы и evidence ladder; Trail of Bits текст не копировался из-за CC-BY-SA |
| `mediadeka-architecture-review` | `mattpocock/skills`, `trailofbits/skills` | two-axis review и risk axes; дополняет `mediadeka-quality-review`, не дублирует его |
| `mediadeka-profiling` | `zed-industries/zed`, `android/skills`, `microsoft/win-dev-skills` | команды сверены с `quality-gates.md` и `performance-baseline.md`; внешние profiler-бинарники не обязательны |
| `mediadeka-visual-acceptance` | `pbakaus/impeccable`, `github/awesome-copilot` | два прохода и evidence honesty; внешняя дизайн-система, hooks и Uizze не импортированы |

## Ограничения и совместимость

- Нет обязательных MCP-серверов, платных API, телеметрии, загрузки бинарников,
  hooks и внешних сервисов.
- Нет обязательного TDD, требований к раздуванию тестов, альтернативных систем
  управления задачами и процессов, противоречащих LEAD-PROTOCOL.
- Линейные команды и приоритеты остаются в Linear; GitHub хранит код, Issues,
  PR, CI и доказательства.
- Архитектурные контракты остаются в `v2-docs/`; навыки ссылаются на них и не
  создают вторую документацию.
- Запрет комментариев в исходниках действует и для агентов, использующих
  навыки. SAFETY-обоснования `unsafe` допускаются только как обязательное
  исключение директивы.
- Android-навыки не импортированы. Сборка, lint, unit-тесты и smoke-проверки
  Android следуют [стратегии тестирования](testing-strategy.md) и
  штатному Gradle; библиотека не добавляет Android SDK, `adb`, эмулятор или
  отдельный мобильный процесс. `mediadeka-visual-acceptance` покрывает
  настольные экраны GPUI, а не Android UI.
- WinDbg, PIX, WPA, PresentMon и `winapp` не устанавливаются. Соответствующие
  факты используются как ориентиры; без инструмента проверка помечается
  `NOT VERIFIED`.

## Проверки

- Структура: 10 уникальных имён, `name` совпадает с каталогом, `description`
  непустой и различающийся, суммарно 1 548 символов описаний; вложенные ссылки
  существуют.
- `cargo xtask quality --docs` и `--comments` из `app2/`: 60 документов,
  граф согласован, новых комментариев нет.
- Живая проверка Codex CLI 0.167.0 от 2026-12-06:
  `codex exec -C C:\git\wt-agent-skills -s read-only` вернул все 10 навыков
  `mediadeka-*` в загруженном списке. Явный вызов — `$mediadeka-<name>`.
- `git diff --check`, ручная проверка ссылок и отсутствия дублирующих
  инструкций.
- Независимое ревью конкретного SHA по
  [mediadeka-quality-review](../../.agents/skills/mediadeka-quality-review/SKILL.md).

## Обновление

При обновлении GPUI, Rust, `rusqlite`, libmpv, D3D11 или Quality Gates обнови
затронутый `SKILL.md` и `references/`. При новом стороннем источнике зафиксируй
репозиторий, точную ревизию, лицензию, что именно использовано и фактическую
совместимость. Не добавляй источник без проверки `SKILL.md`, references,
скриптов, hooks и зависимостей.
