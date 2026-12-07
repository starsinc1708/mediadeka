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
  `wave/integration-2026-12-07` (CI-политика `e493d0b3` уже влита).
- Постоянный target — `app2/target`. Задачные worktrees находятся вне
  репозитория, каждый со своим `CARGO_TARGET_DIR`; зарегистрирован основной
  worktree и временные worktrees волны.
- Введён [волновой CI](quality/ci-wave.md): полный Windows/Linux/macOS
  прогон — только на PR ветки волны в `main` или явный `workflow_dispatch`;
  ветки задач и PR в ветку волны проходят локальные целевые проверки.
  Пост-merge `Main merge verification` сверяет дерево `main` с головой PR.
  Локальные проверки предыдущей волны остаются в силе; итоговый полный CI
  запускается на PR в `main` (в процессе — волновом) или явным
  `workflow_dispatch`, а не на промежуточной интеграционной ревизии.
- Результаты приёмки #64 и прежние артефакты сохранены; полный CI на интеграционной
  ревизии будет зафиксирован после консолидации.

## Активные направления

### Волна 2026-12-07

| Направление | Linear | Worktree / ветка | Состояние |
| --- | --- | --- | --- |
| MusicScope | TIM-67 → TIM-68/69/70 | `wave-musicscope` · `task/TIM-67-space-completion` | В работе: восстановление источника, фильтр журнала, приёмка |
| GUI | TIM-50 → TIM-62 | `wave-gui` · `task/TIM-50-space-ux-completion` | Влито (`23cc1cca`); ждёт визуального ревью |
| ListenBrainz | TIM-71, TIM-72 | `wave-listenbrainz` · `task/TIM-71-72-listenbrainz` | В работе: auth, скробблинг, рекомендации, feedback, статистика |
| MusicBrainz | TIM-73 | `wave-musicbrainz` · `task/TIM-73-canonical-identity` | В работе: аудит идентичности, MBID/ISRC, матчинг |
| Recommendation | TIM-83, TIM-142 | `wave-recommendation` · `task/TIM-83-142-recommendations` | Готово: движок `c7107a0e`, 14 тестов; ждёт ревью |
| Audio Research | TIM-44, TIM-133 | `wave-audio-research` · `task/TIM-44-133-audio-analysis` | TIM-44 влит (`222bf9da`), TIM-133 ждёт benchmark |
| Stabilization | TIM-27, TIM-31, TIM-32, TIM-143 | `wave-stabilization` · `task/TIM-27-31-32-stabilization` | В работе: настройки, материалы, контраст, нативные сценарии |
| Research | TIM-45–49, TIM-63 | `wave-research` · `task/TIM-45-49-63-research` | Влито (`229243ff`), `In Review`: поиск, DSP, видео, провайдеры, платформы, аудит |

Владелец CI: LEAD текущей волны — единственный редактор
`.github/workflows/`, `v2-docs/quality/ci-wave.md` и общих Quality Gates.
Остальные направления не меняют эти файлы без согласования.

Детали TIM-83/142: локальный движок `app2/src/music/recommendations/taste.rs`
(`TasteEvent`, `TasteProfile`, `Candidate`, `Shelf`, `Reason`; затухание
30 дней, веса лайков/пропусков/скрытия, co-listening, полки similar
artists/genre/repeat/discovery). Спецификация —
[Taste Profile](media/taste-profile.md). Миграция 67 и `storage.rs` не
менялись; `taste_skip` — proposal. Открыто: адаптер истории/лайков, UI,
offline recall@20, согласование durable-пропусков с ListenBrainz.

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

## Следующие задачи

- `In Review`: TIM-67, TIM-50 — завершение критериев и независимая приёмка.
- `In Progress`: TIM-71, TIM-72, TIM-73, TIM-83, TIM-142, TIM-44, TIM-133,
  TIM-27, TIM-31, TIM-32, TIM-143, TIM-45–49, TIM-63.
- После TIM-67: TIM-68/69/70 (пространства, провайдеры, локальная медиатека).
- После TIM-50: TIM-62 (reusable UI), затем разблокированные GUI-задачи.
- После TIM-44 и benchmark TIM-133: контракт TIM-56.
- TIM-29/30 остаются в `Todo`; MediaCoalescer из stash@{5} оценивается в TIM-30
  отдельным профилированием, без восстановления целиком.
- Перед стартом каждой следующей карточки сверить статус, зависимости,
  `ready-for-agent` и активных исполнителей в Linear; не назначать повторно
  выполняемые задачи.
- Открытые направления #30/#31/#27/#28 сверять по их карточкам и не закрывать
  по факту очистки репозитория.
