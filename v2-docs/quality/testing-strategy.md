---
id: quality.testing-strategy
status: implemented
type: architecture
sources:
  - .github/workflows/linux-macos.yml
  - docs/AUDIT-2026-12-01.md
  - docs/QUALITY.md
  - app2/scripts/check-native-e2e.ps1
depends_on: []
used_by:
  - quality.quality-gates
---

# Стратегия тестирования

## Responsibility

Быстро выявлять существенные регрессии и потерю данных, не раздувая тестовую
базу и время компиляции.

## Priorities

1. Интеграционные сценарии.
2. Нативный E2E по маршрутам пользователя. Smoke запуска окна выполняется отдельно.
3. Нативные проверки окна и GPU.
4. Ручной визуальный аудит.
5. Единичные unit-тесты для критических преобразований.

## Запуск

- `cargo xtask quality --integration` выполняет библиотечные тесты, в том числе
  офлайн-восстановление YouTube Music, Jellyfin HTTP с Range, координацию
  Spotify между двумя процессами и SQLite recovery после завершения процесса.
- `storage::query_plan_tests` проверяет `EXPLAIN QUERY PLAN` горячих запросов,
  а также `foreign_keys=ON` и WAL. Репрезентативный сценарий на 10 000
  локальных треках запускается отдельно:
  `cargo test --locked --features capture --lib local_library_ten_thousand_tracks
  -- --ignored --nocapture`.
- Конкурентность credential-хранилища проверяется дважды:
  `storage::tests::concurrent_apps_keep_separate_credentials` (6 дочерних
  процессов) и 32 параллельных запуска дочернего теста
  `verified_account_and_vault_survive_restart_and_abort_an_uncommitted_rotation`.
- `cargo xtask quality --e2e` проверяет нативную навигацию, большие страницы,
  воспроизведение, восстановление очереди, prefetch и закрытие окна при
  ожидающем входе или долгой записи. Каждый сценарий получает собственный
  процесс и профиль. В E2E работают production-пулы задач.
- `cargo xtask quality --smoke` проверяет запуск и закрытие десктопного процесса.
  `check-window.ps1` по умолчанию определяет каталог сборки через Cargo metadata,
  учитывая `CARGO_TARGET_DIR` и конфигурацию Cargo; `-Executable` явно задаёт
  проверяемый файл. Если `MEDIADEKA_PROFILE_DIR` не задан, smoke создаёт
  отдельный профиль в каталоге evidence и передаёт его только дочернему
  процессу; заданный профиль сохраняется. Путь записывается в `window-uia.json`.
  Скрипт поддерживает PowerShell 7 и Windows PowerShell 5.1.
- Linux CI запускает библиотечные тесты с отдельной шиной D-Bus и
  разблокированной тестовой связкой GNOME Keyring. Директории профиля,
  данных, конфигурации и runtime изолированы для каждого запуска. Тесты
  повторов лайков, отключения аккаунта и ротации проверяют штатное чтение
  и запись через Secret Service.
- Linux/macOS package smoke `bash scripts/Check-Desktop-Release.sh <package>`
  проверяет метаданные и хеши пакета, запуск окна и нативное воспроизведение
  с пакетной libmpv, включая локальные HTTP-сценарии. Живая проверка установки
  Soloist с CDN Spotify выполняется с флагом `--live-soloist` после пути пакета
  и проверяет доверенный digest.
- Нативные сценарии за пределами компактного E2E используют
  `cargo test --locked --features capture --lib <scenario> -- --exact --ignored`
  с фикстурами, указанными в причине `#[ignore]`. Живые провайдеры требуют
  разрешённых учётных записей или локального Jellyfin с индексированным медиа.
- `check-jellyfin.ps1 -Stage4` проверяет изолированный локальный сервер и
  нативный UI: вход, библиотеку, фильтры, восстановление, Quick Connect,
  отключение и offline-кэш. `-TestExecutable` позволяет использовать уже
  собранный тестовый бинарник; `-PlaylistRecovery` отдельно проверяет
  воспроизведение и восстановление снимка плейлиста.

## Invariants

- Тест не удаляется только потому, что он падает.
- Тест защищает пользовательский сценарий или сохранность данных.
- Для одного механизма предпочтителен один содержательный сценарий.
- Локальное воспроизведение проверяется одним путём —
  `check-native-e2e.ps1`; `check-playlist-playback.ps1` отвечает только за
  живые провайдерские плейлисты.
- Внешние сервисы не выдаются за проверенные без реального аккаунта.
- В юнит-тестах бюджеты сервисов изолированы по потоку, поэтому параллельные
  loopback-фикстуры не голодают друг друга; production-бюджеты остаются
  общими для процесса.

## Implementation

- `app2/src/**/tests.rs`
- `app2/src/**/tests/`
- `app2/examples/capture_window.rs`
- `app2/scripts/check-native-e2e.ps1`
- `app2/scripts/check-playlist-playback.ps1`
- `app2/scripts/check-window.ps1`

## Constraints

- Не вводить обязательное покрытие в процентах.
- Не запускать дорогие проверки на каждый коммит.
