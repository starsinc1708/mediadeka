---
id: quality.work-status
status: active
type: handoff
sources:
  - AGENTS.md
  - v2-docs/LEAD-PROTOCOL.md
---

# Состояние работы

Актуальная ветка — `main` (`eb3cfe4f`). Волна 2026-12-07 консолидируется в
`wave/integration-2026-12-07`; направления работают в отдельных
worktrees. Перед возобновлением сверь `git log -1`, `git status --porcelain`,
worktrees и карточки Linear. История прошлых волн остаётся в Git, PR и GitHub
Issues и здесь не дублируется.

## Завершённые направления

- Контракты, исследования и инфраструктура: TIM-40–TIM-43, TIM-51,
  TIM-53–TIM-55, TIM-65, TIM-132, TIM-173. PR #76–#85, #88, #90.
- Визуальная матрица #27/#28 — PR #72. Бюджеты сборки и производительности
  #30/#31 — PR #71.
- #68: подтверждённый append и частичный успех площадочного плейлиста — PR #70;
  GitHub #68 закрыт.
- TIM-26 / GitHub #75: изоляция локального состояния между сценами
  `--library-stage4` — PR #87.
- #64: полезные изменения PR #73 интегрированы через PR #91
  (merge `ecc3a1c9cee1e9180c7a0dfcd09e19e82fa8480e`). Вошли нативная приёмка,
  массовые лайки и частичный успех, три режима мини-плеера, закрепление и
  восстановление геометрии, индикатор синхронизации и исправление ложного
  подтверждения лайка. GitHub #64 остаётся открытым до внешней приёмки площадок.
- Устаревшие локальные и удалённые ветки завершённых работ удалены после
  проверки эквивалентности. PR #73 закрыт как заменённый PR #91.
- TIM-50: UX-контракт MusicScope и умной главной — PR #97, документ
  `v2-docs/gui/musicscope-ux.md` в `main`. Статус `proposed`; профильное
  визуальное ревью и скриншоты остаются открытыми.

## Текущее состояние репозитория

- `main` = `eb3cfe4f`; интеграционная ветка волны —
  `wave/integration-2026-12-07`, HEAD `9488a4e9`, 65 миграций.
- Постоянный target — `app2/target`. Задачные worktrees находятся вне
  репозитория, каждый со своим `CARGO_TARGET_DIR`; зарегистрирован основной
  worktree и временные worktrees волны.
- Введён [волновой CI](quality/ci-wave.md): полный Windows/Linux/macOS
  прогон — только на PR ветки волны в `main` или явный `workflow_dispatch`;
  ветки задач и PR в ветку волны проходят локальные целевые проверки.
  Пост-merge `Main merge verification` сверяет дерево `main` с головой PR.
- Локальная приёмка на `9488a4e9`: полный `cargo test --lib --features capture`
  — **982 passed, 164 ignored**; `cargo clippy --lib -D warnings`, `cargo fmt
  --check`, `cargo xtask quality --docs --comments` — pass (79 документов).
- Нативная оконная приёмка переключения пространства/восстановления источника
  и фильтра журнала — **NOT VERIFIED**: `--library-stage4 wide` упал на запуске
  локального воспроизведения (`Some(12), 0`); нужен отдельный native follow-up
  с рабочим аудиовыходом. GUI-сценарии в этой сессии не запускаются.

## Активные направления

### Волна 2026-12-07

| Направление | Linear | Worktree / ветка | Состояние |
| --- | --- | --- | --- |
| MusicScope | TIM-67 → TIM-68/69/70 | `wave-musicscope` · `task/TIM-67-space-completion` | Влито (`617b167f`), миграции 64/65; native NOT VERIFIED, ждёт ревью |
| GUI | TIM-50 → TIM-62 | `wave-gui` · `task/TIM-50-space-ux-completion` | Влито (`fe5ed5a4`); финальное визуальное ревью идёт |
| ListenBrainz | TIM-71, TIM-72 | `wave-listenbrainz` · `task/TIM-71-72-listenbrainz` | Влито (`e1b50558`), миграция 69 proposal; ждёт ревью |
| MusicBrainz | TIM-73 | `wave-musicbrainz` · `task/TIM-73-canonical-identity` | Влито (`c3b80178`); fix matcher/claims в работе |
| Recommendation | TIM-83, TIM-142 | `wave-recommendation` · `task/TIM-83-142-recommendations` | Влито (`f1cddfeb`), 23 теста; APPROVED |
| Audio Research | TIM-44, TIM-133 | `wave-audio-research` · `task/TIM-44-133-audio-analysis` | TIM-44 влит (`ea2222a7`), ждёт финального подтверждения; TIM-133 benchmark |
| Stabilization | TIM-27, TIM-31, TIM-32, TIM-143 | `wave-stabilization` · `task/TIM-27-31-32-stabilization` | Влито (`144cde42`); ждёт ревью |
| Research | TIM-45–49, TIM-63 | `wave-research` · `task/TIM-45-49-63-research` | Влито (`4af5ee66`); TIM-45/47/48/63 — Done |

Владелец CI: LEAD текущей волны — единственный редактор
`.github/workflows/`, `v2-docs/quality/ci-wave.md` и общих Quality Gates.
Остальные направления не меняют эти файлы без согласования.

- Product UX (proposed): [будущие поверхности](gui/future-surfaces-ux.md) —
  эквалайзер и выход, статистика, радио, умные плейлисты и перенос, офлайн и
  кэш, командная палитра, видео, устройства и sync. Документ связан с
  существующими задачами `TIM-79`, `TIM-88`, `TIM-91`, `TIM-92`, `TIM-94`,
  `TIM-95`, `TIM-103`, `TIM-138`, `TIM-153`–`TIM-158`, `TIM-160`, `TIM-163`
  и не создаёт дублирующие карточки; код не менялся.

### TIM-52 — аудит готовности Beta

- База `eb3cfe4f`, ветка `task/TIM-52-beta-release-audit`, worktree
  `wave-release`, target `app2/target`. Коммиты аудита: `e78f4065`,
  `a2738fd9`, `2b426914`, `d58518f8`; исправления ревью — текущий HEAD ветки.
- Добавлены [готовность Beta](quality/beta-release-readiness.md) и
  [сценарии внешней приёмки](quality/external-acceptance.md); обновлены
  `USER-ACTIONS.md`, `INDEX.md`, `GRAPH.md` и этот handoff.
- Проверки: `cargo +1.100.0 xtask quality --docs` (79 документов) и
  `--comments` — успешно; `git diff --check` чист.
- Обязательные блокеры: лицензионная упаковка libmpv/FFmpeg на Windows и
  Linux; отсутствующие в Windows ZIP `VCRUNTIME140.dll`/`VCRUNTIME140_1.dll`
  и неописанное требование Visual C++ Redistributable; защита `main`;
  кандидат с чистым CI и smoke на трёх ОС; обновление/откат профиля;
  TIM-143; release notes; независимая приёмка TIM-126.
- Таблица «Сверка с блокерами TIM-66» переводит TIM-27/31/143/38/28/172/64
  в обязательные, TIM-32/30 — в условные, TIM-29 — в доказательные;
  изменение связей `blocks` утверждает LEAD.
- Предложена новая карточка «Лицензионная упаковка libmpv/FFmpeg для Windows
  и Linux» с блокировкой TIM-66.
- Внешние: Spotify Development Mode — 5 пользователей; DLNA и физический DPI —
  `WAITING_FOR_HARDWARE`; Cast вне desktop Beta; Apple/TIDAL/Deezer/Last.fm —
  после Beta или условно.
- Независимое ревью `1fa62b5c`: `APPROVED`; обязательные замечания к
  `d58518f8` (противоречие TIM-143, доказательство R12, действие по R5)
  устранены. Итоговый HEAD ветки — коммит с этой записью; содержательная
  ревизия аудита — `1fa62b5c`.
- Следующий шаг: LEAD утверждает границы Beta и решения по Spotify и
  установщику, затем TIM-66 и TIM-126.

### Предыдущая волна
- TIM-67 «MusicScope и независимое состояние пространства» — PR #96 слит
  (`4b3c50b2`), независимое ревью APPROVED. Реализованы `SpaceSupport`,
  `SpaceCapabilities`, `ActiveSession::scope`/`space_capabilities`,
  `SpaceKind`/`SpaceKey`, таблица `space_view` (миграция 63),
  `LocalChange::SpaceView`, сохранение и восстановление вида медиатеки по
  источнику и вкладке, отбрасывание устаревшего ответа, readiness в истории и
  очистка при отключении профиля. Текущий трек, очередь и закрепления не
  сбрасываются. Контракт — [musicscope](media/musicscope.md) и
  [ADR-013](decisions/ADR-013-musicscope-scope.md). Проверки: fmt, clippy,
  lib-тесты (924 passed, 164 ignored), xtask tests, docs/comments (66
  документов), `git diff --check`, нативный `--library-stage4 wide` (обе
  сцены). Карточка в `In Review`: остаются оконная приёмка переключения
  пространства, фильтр журнала по пространству и восстановление последнего
  выбранного источника после перезапуска.
- Стабилизация транспорта: GitHub #93 и PR #94 слиты (`277f599b`). Повтор
  транзиентных сетевых ошибок для идемпотентных запросов; запись обнаружена
  при аудите stash@{3}.
- Linear доступен: workspace `timofey-argus`, 11 проектов Mediadeka; TIM-28
  обновлён результатами PR #91 без закрытия внешних критериев.
- Стабилизация TIM-27/TIM-31/TIM-32/TIM-143 — ветка
  `task/TIM-27-31-32-stabilization`, база `main` `eb3cfe4f`. Единый статус
  сохранения настроек включает язык и интеграции, общий повтор вызывает все
  отказавшие записи; контраст контролов проверен на четырёх акцентах, активная
  вторичная кнопка исправлена с 4.49 до 4.56:1. Инвентаризация остаточных
  нативных сценариев — [native-scenarios](quality/native-scenarios.md).
  Нативные прогоны не выполнялись; `--native-fullscreen`, PowerShell UIA,
  мультимониторный DPI и физический D3D11 device loss остаются NOT VERIFIED.
  Проверки: `cargo fmt --all --check`, `cargo check --locked --features capture`,
  целевые тесты `ui::settings`, `ui::appearance::tests`,
  `ui::design_system::controls::tests`, `cargo xtask quality --docs --comments`
  (67 документов). Сборка и тесты использовали
  `CARGO_TARGET_DIR=D:\target\wave-stabilization`; нативный бинарь не
  собирался и не проверялся.

## Резервные данные

Аудит девяти stash-записей и `wip/backup-2026-12-04` выполнен без применения,
восстановления и удаления: [аудит](quality/backup-audit-2026-12-07.md).
Полные SHA и локальные `refs/backup/stash-0…8` зафиксированы; защищённая ветка
и stash-записи сохраняются до решения владельца. Удаление — только после
итоговой проверки интеграции волны.

## Остаточные критерии и блокеры

- #64: живые операции Spotify/Yandex/YouTube (append и лайки) не подтверждены;
  автоматизированный стенд покрывает Jellyfin. См. [USER-ACTIONS](USER-ACTIONS.md).
- Не подтверждено: перенос окна между мониторами с разным DPI,
  `--native-fullscreen` на 801×401, полные PowerShell-сценарии UI Automation,
  физический D3D11 device loss.
- `wip/backup-2026-12-04` — единственная защищённая резервная ветка с локальной
  аудио/UI-работой; удаление только по решению владельца.
- Stash-записи от 2026-12-02…04 сохранены. Аудит и классификация:
  [quality/backup-audit-2026-12-07.md](quality/backup-audit-2026-12-07.md).
- TIM-67: нативное переключение/восстановление источника и фильтр журнала —
  NOT VERIFIED (stage4 упал на воспроизведении). Нужен отдельный native-прогон
  с рабочим аудиовыходом.
- TIM-50: финальная визуальная приёмка нового UX (PNG + A11y + report +
  provenance) перенесена в TIM-62.
- TIM-71/72: живые ListenBrainz-запросы и запись — NOT VERIFIED без тестового
  профиля/токена; outbox executor и UI согласия не подключены.
- TIM-73: matcher/claims fix в работе; живой MusicBrainz — NOT VERIFIED.
- TIM-27/31/32/143: нативные сценарии из `quality/native-scenarios.md`
  остаются NOT VERIFIED; кодовая часть и контрастный тест готовы.

## Следующие задачи

- `Done` в этой волне: TIM-45, TIM-46, TIM-47, TIM-48, TIM-49, TIM-63, TIM-83.
- `In Review`: TIM-44, TIM-50, TIM-67, TIM-27, TIM-31, TIM-32, TIM-143.
- `In Progress`: TIM-71, TIM-72, TIM-73, TIM-133.
- После TIM-67: TIM-68/69/70 (пространства, провайдеры, локальная медиатека).
- После TIM-50: TIM-62 (reusable UI, `SpaceSwitcher`, `HomeModeControl`,
  `--musicscope-ux`, финальная визуальная приёмка), затем TIM-87/171/149.
- После TIM-44 и benchmark TIM-133: контракт TIM-56.
- TIM-29/30 остаются в `Todo`; MediaCoalescer из stash@{5} оценивается в TIM-30
  отдельным профилированием, без восстановления целиком.
- Перед стартом каждой следующей карточки сверить статус, зависимости,
  `ready-for-agent` и активных исполнителей в Linear; не назначать повторно
  выполняемые задачи.
- Открытые направления #30/#31/#27/#28 сверять по их карточкам и не закрывать
  по факту очистки репозитория.

## Финальная консолидация волны

1. Дождаться зелёных вердиктов TIM-67, TIM-71/72, TIM-27/31/32/143, TIM-50,
   TIM-44 и исправления TIM-73.
2. Синхронизировать `main` с веткой волны, разрешить конфликты, проверить
   итоговый diff и `cargo xtask quality --docs --comments`.
3. Push `wave/integration-2026-12-07`, один PR в `main`, полный CI Windows,
   Linux и macOS.
4. После успеха — merge, `Main merge verification`, обновление Linear и
   `WORK-STATUS`, удаление временных веток/worktrees/target-каталогов волны.
5. Сохранить `wip/backup-2026-12-04`, stash и `refs/backup/stash-0…8`.
