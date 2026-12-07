---
id: quality.work-status
status: active
type: handoff
sources:
  - AGENTS.md
  - v2-docs/LEAD-PROTOCOL.md
---

# Состояние работы

`main` — `eb3cfe4f`. Волна 2026-12-07 консолидирована в
`wave/integration-2026-12-07`; база перед интеграционной записью — `71c9fd86`.
Интеграционная ревизия — коммит, содержащий эту запись; SHA и номер PR
фиксируются в Linear после push. Перед возобновлением сверь `git log -1`,
`git status --porcelain`, worktrees и карточки Linear. История прошлых волн
остаётся в Git, PR и GitHub Issues и здесь не дублируется.

## Границы волны

- Волна заморожена: новые реализации, поверхности и платные интеграции в неё
  не добавляются. Единственный владелец интеграционной ветки — LEAD; другие
  агенты пишут только в свои task-ветки и не используют этот worktree.
- Принятые исследовательские и дизайнерские материалы остаются `proposed`.
  Они не создают обязательств текущей волны и не подменяют приёмку.
- Незавершённые функции не блокируют merge, но не переводятся в `Done`.
  Работа, критерии и follow-up сохраняются в Linear.

## Принятые результаты

| Источник | Ревизия | Что принято | Граница |
| --- | --- | --- | --- |
| Product Design Lab | `dd99f122` | `gui/future-surfaces-ux.md`, `gui/future-surfaces-concepts.html`; UX-контракты восьми будущих направлений | Только документы; production-код не менялся, HTML не входит в приложение |
| Advanced Technology Research | `109601aa` | `research/recording-recognition.md`, `musicscope-composition.md`, `provider-extensions.md`, `device-sync.md`, `advanced-technology-handoff.md` | Только документы; код, схемы и миграции не менялись; TIM-147/146/111/140 остаются в Backlog |
| Release & External QA | `0afacdf2`, содержательная ревизия `1fa62b5c` | `quality/beta-release-readiness.md`, `quality/external-acceptance.md`, обновления `USER-ACTIONS.md` | Только документы; релиз не публиковался, CI не менялся |

Исследовательская ветка содержала один коммит сверх интеграционной базы;
перенос всей истории не выполнялся. Ветки Release QA и Research слиты
merge-коммитами `71c9fd86` и `70b32ecc`. Конфликты `INDEX`, `GRAPH`,
`WORK-STATUS`, `USER-ACTIONS` разрешены вручную; семантика `personalization`,
`musicscope` и `database` сверена с текущими контрактами.

## Реестр миграций

- `MIGRATIONS` в `app2/src/storage.rs` содержит **65** записей.
- Реализованы 63–65: `space_view`, `space_selection`, индекс журнала
  пространства (TIM-67).
- Зарезервированы и **не добавлены** в код: 66–68 — canonical identity,
  69 — personalization, 70 — audio analysis, 71 — search, 72 — video.
- Конфликт 70/71 закрыт: 70 остаётся за `media.madok-wave`, 71 — за
  `research.search-technologies`. Реестр `persistence/database.md` и
  затронутые спецификации синхронизированы.
- `taste-profile.md` исправлен: `listening_outbox` — миграция 69, а не 67.
- Повторных номеров, изменений применённых миграций и несовместимых схем нет:
  версия — позиция append-only массива, добавление идёт только в конец.

## Статусы направлений

Сверено по Linear 2026-12-07 и фактическому коду. Статус `Done` означает
подтверждённые критерии, а не подготовку сценария.

| Направление | Linear | Ветка / worktree | Состояние | Открытый остаток |
| --- | --- | --- | --- | --- |
| MusicScope | TIM-67 → TIM-68/69/70 | `task/TIM-67-space-completion` · `wave-musicscope` | In Review; код и миграции 64/65 влиты, ревью APPROVED; источник сохраняется при смене вкладки (`d5d5ac43`) | Нативная оконная приёмка переключения источника, рестарта и фильтра журнала — NOT VERIFIED |
| GUI | TIM-50 → TIM-62 | `task/TIM-50-space-ux-completion` · `wave-gui` | In Review; дизайн-контракт влит | Финальная визуальная приёмка в TIM-62 |
| ListenBrainz | TIM-71, TIM-72 | `task/TIM-71-72-listenbrainz` · `wave-listenbrainz` | TIM-71 In Review, TIM-72 Done | Живой сервис — NOT VERIFIED; durable executor и UI согласия — follow-up |
| MusicBrainz | TIM-73 | `task/TIM-73-canonical-identity` · `wave-musicbrainz` | In Review; локальный слой и тесты влиты | UI Ambiguous/Conflict, album-page ReleaseTrackMbid (миграция 66), живой MusicBrainz |
| Recommendation | TIM-83, TIM-142 | `task/TIM-83-142-recommendations` · `wave-recommendation` | TIM-83 Done; TIM-142 In Review | Подключение к реальным подборкам и online recall |
| Audio | TIM-44, TIM-133 | `task/TIM-44-133-audio-analysis` · `wave-audio-research` | TIM-44 Done как исследование; TIM-133 In Progress | Benchmark на реальном корпусе не выполнен |
| Stabilization | TIM-27, TIM-31, TIM-32, TIM-143 | `task/TIM-27-31-32-stabilization` · `wave-stabilization` | TIM-27 и TIM-31 возвращены в In Review; TIM-32 Done как аудит; TIM-143 возвращена в In Review | Нативные сценарии N01, N02/N03/N08–N16 — NOT VERIFIED |
| Research | TIM-45–49, TIM-63 | `task/TIM-45-49-63-research` · `wave-research` | TIM-45/46/47/48/49/63 Done | Реализация исследований — отдельные карточки |
| Advanced research | TIM-147/146/111/140 | `task/TIM-147-146-111-140-research` | Backlog; документы приняты | ADR, права/приватность, номера миграций, Android DB |
| Beta | TIM-52 → TIM-66 → TIM-126 | `task/TIM-52-beta-release-audit` · `wave-release` | TIM-52 In Review; TIM-66 Backlog, заблокирован TIM-176/180 | Кандидат, чистая установка, обновление/откат, release notes, приёмка TIM-126 |
| Audio Engine | TIM-58, TIM-93, TIM-94 | `task/TIM-58-audio-pipeline-contract` · `C:\git\mediadeka-audio` | TIM-58 и TIM-93 в In Review; независимое ревью не проводилось | TIM-94, TIM-108/109/158/159/120; аппаратное подтверждение эксклюзивного WASAPI — NOT VERIFIED |

`Done` в этой волне: TIM-32 (аудит матрицы), TIM-44 (исследование), TIM-45,
TIM-46, TIM-47, TIM-48, TIM-49, TIM-63, TIM-72, TIM-83. Остальные статусы
соответствуют таблице. TIM-143, TIM-27, TIM-31 и TIM-73 не считались
завершёнными без нативных доказательств или UI-приёмки.

## Принимаемый объём и исключения

- Принимается: код и тесты MusicScope 64/65, ListenBrainz client/consent,
  canonical identity layer, taste profile, стабилизация настроек и контраста;
  все исследовательские и UX-документы; Beta-аудит и внешние сценарии.
- Не объявляется завершённым и не задерживает merge: нативная приёмка TIM-67,
  TIM-27, TIM-31, TIM-143; визуальная приёмка TIM-50/TIM-62; живой
  ListenBrainz и executor TIM-71; UI/миграции TIM-73; benchmark TIM-133;
  реализация TIM-147/146/111/140; релиз-кандидат TIM-52/TIM-66/TIM-126.
- Ветки и worktrees этих направлений сохраняются до merge и последующей
  очистки; пользовательские данные, `wip/backup-2026-12-04`, stash и
  `refs/backup/stash-0…8` не затрагиваются.

## Права и лицензии

- Политика закреплена в [AGENTS.md](../AGENTS.md), [LEAD-PROTOCOL](LEAD-PROTOCOL.md)
  и проектных Skills: агенты не интерпретируют лицензии и Terms of Use, не
  выносят юридические GO/NO-GO и не меняют продуктовое видение.
- [Аудит компонентов](quality/license-audit.md) переработан в технический
  документ: заявленные лицензии — непроверенные upstream-факты, правовой статус
  `OWNER_REVIEW_REQUIRED`, вопросы владельцу вынесены отдельно.
- Вопросы по упаковке libmpv/FFmpeg, Linux-зависимости, анализаторам, Sonora и
  `THIRD-PARTY-NOTICES` добавлены в
  [USER-ACTIONS](USER-ACTIONS.md#вопросы-по-правам-использования). Технические
  задачи TIM-176/TIM-180 остаются, юридические выводы не делаются.
- Spotify сохраняется как основная интеграция; экспериментальный статус и
  исключение из Beta не вводятся.

## Решения по Beta

Утверждены владельцем 2026-12-07 и зафиксированы в
[готовности Beta](quality/beta-release-readiness.md):

- основной продукт — настольное приложение; платформы — Windows x64,
  Linux x64, macOS arm64 после подтверждения пакетов;
- Spotify — полноценная поддерживаемая интеграция наравне с другими основными
  сервисами: OAuth PKCE в аккаунт пользователя через Client ID
  `65b708073fc0480ea92a077233ca87bd`, каталог, медиатека, плейлисты, лайки,
  поиск, MusicScope, навигация, персонализация и полное воспроизведение через
  Soloist (живая приёмка — `NOT VERIFIED`). `MEDIADEKA_SPOTIFY_CLIENT_ID` и
  `MEDIADEKA_SPOTIFY_REDIRECT_URI`
  остаются необязательными override; собственное приложение пользователю не
  требуется. Режим квоты используемого Client ID проверяется отдельно и не
  применяется автоматически; ограничения API — вопрос масштабирования, а не
  экспериментальный статус. Внутренняя обработка PCM — будущая возможность,
  не условие текущего статуса;
- аппаратные сценарии DLNA/Cast могут оставаться экспериментальными;
  Apple Music, TIDAL и Deezer — после Beta; Last.fm — индивидуальное
  подключение; ListenBrainz необязателен;
- новые платные сервисы не подключаются; интеграции, не входящие в Beta, не
  блокируют выпуск;
- первый Beta может использовать ручную установку обновлений и проверку
  SHA-256;
- обязательные дефекты упаковки — [TIM-176](https://linear.app/timofey-argus/issue/TIM-176/beta-upakovka-licenzij-i-ishodnikov-libmpvffmpeg-dlya-windows-i-linux)
  (лицензии/исходники libmpv/FFmpeg) и
  [TIM-180](https://linear.app/timofey-argus/issue/TIM-180/beta-windows-runtime-vcruntime140-i-minimalnaya-versiya-os)
  (VCRUNTIME140 и минимальная версия Windows). Обе блокируют TIM-66 и не
  останавливают независимую разработку функций.

## Выполненные проверки

Ревизия — `wave/integration-2026-12-07` после слияния Research и Release QA.
`CARGO_TARGET_DIR=C:\git\mediadeka-open\app2\target`, Rust 1.100.0,
feature `capture`, Windows x64.

| Проверка | Команда | Результат |
| --- | --- | --- |
| Форматирование | `cargo fmt --all --check` | pass |
| Clippy | `cargo clippy --all-targets --locked --features capture -- -D warnings` | pass |
| Библиотечные тесты | `cargo test --locked --features capture --lib` | **1002 passed, 164 ignored** |
| Storage/migrations | `cargo test --locked --features capture --lib storage::tests` | 21 passed, 2 ignored |
| Space view | `cargo test --locked --features capture --lib storage::space_view` | 7 passed |
| Identity | `cargo test --locked --features capture --lib music::identity` | 11 passed |
| Taste profile | `cargo test --locked --features capture --lib music::recommendations::taste` | 23 passed |
| ListenBrainz | `cargo test --locked --features capture --lib integrations::listenbrainz` | 21 passed |
| Personalization | `cargo test --locked --features capture --lib integrations::personalization` | 10 passed |
| Settings | `cargo test --locked --features capture --lib ui::settings` | 3 passed, 1 ignored |
| Controls | `cargo test --locked --features capture --lib ui::design_system::controls` | 1 passed |
| Xtask | `cargo test --locked -p xtask` | 4 passed |
| Docs/comments | `cargo xtask quality --docs --comments` | 86 документов, комментариев нет |
| Architecture | `cargo xtask quality --architecture` | pass |
| Security | `cargo xtask quality --security` | pass; cargo audit: 0 уязвимостей, 10 разрешённых предупреждений |
| Legacy/GUI | `cargo xtask quality --legacy --gui` | pass |
| Защита `main` | `gh api repos/starsinc1708/mediadeka/branches/main/protection` | strict `check`, `linux-x64`, `macos-arm64`; force push, deletion и bypass запрещены |
| Diff hygiene | `git diff --check` | pass |

Полный кроссплатформенный CI Windows/Linux/macOS запускается один раз на PR
этой ветки в `main`; локальные проверки выше относятся к итоговому дереву до
push. Нативные прогоны, требующие рабочего аудиовыхода, GUI-сессии или
оборудования, остаются NOT VERIFIED и не выдаются за PASS.

## Замечания независимого ревью

Неблокирующие остатки, зафиксированные для следующих задач:

- History-фильтр использует `Role::CheckBox` для одиночного выбора, а element id
  и подпись не различают профили одного провайдера; добавить radio-семантику и
  profile id в TIM-67/TIM-143.
- Durable outbox и миграция 69 остаются моделью; неудачная отправка после
  постановки в очередь не повторяется — TIM-71.
- `music::identity` и `taste` собраны и покрыты тестами, но не подключены к
  продуктовым путям; подключение — TIM-73/TIM-83/TIM-142.
- Contrast-тест покрывает 4 из 8 фиксированных палитр; `Auto`-акцент из
  обложки не ограничен порогом — отдельная проверка в TIM-31/визуальной
  приёмке.
- Запись `space_selection` при занятой БД не повторяется; значение исправляется
  только при следующем явном выборе источника — низкий риск, TIM-67.

## Следующие задачи

1. **Видимый MusicScope:** TIM-68, TIM-69, TIM-70, TIM-62.
2. **Интеллектуальная главная:** TIM-84, TIM-85, TIM-86, TIM-87.
3. **Аудиоанализ:** TIM-56, TIM-74, TIM-75, TIM-76.
4. **Подготовка Beta:** TIM-52, TIM-64, TIM-66, TIM-126, TIM-176, TIM-180.
5. **Пост-Beta и исследования:** TIM-147/146/111/140 после ADR и решений по
   правам, приватности и Android DB.

Перед стартом каждой карточки сверь статус, зависимости, `ready-for-agent` и
активных исполнителей в Linear; не назначай повторно выполняемые задачи. Для
TIM-143, TIM-27, TIM-31 и TIM-73 сначала закрой нативные/UI критерии, затем
переводи в `Done`.

## Аудионаправление

Отдельный worktree не входит в интеграционную ветку и не меняет общие
playback-модули вне своей задачи.

- Linear: [TIM-58](https://linear.app/timofey-argus/issue/TIM-58), [TIM-93](https://linear.app/timofey-argus/issue/TIM-93), [TIM-94](https://linear.app/timofey-argus/issue/TIM-94) переведены
  в `In Review`; в карточках зафиксированы контракты, коммиты, проверки,
  общие интерфейсы и остаток. Доступ восстановлен через Windows Credential
  Manager (`Mediadeka.Linear`, пользователь `linear`).
- Ветка `task/TIM-58-audio-pipeline-contract`, worktree
  `C:\git\mediadeka-audio`, база `425141a2`,
  `CARGO_TARGET_DIR=D:\cargo-target\mediadeka-audio`, feature `capture`.
- Контракт: [аудиотракт](media/audio-pipeline.md),
  [ADR-017](decisions/ADR-017-audio-output-modes.md).
- TIM-93: `OutputMode` (`Shared`/`Exclusive`/`BitPerfect`), `audio-exclusive`
  и `audio-reload`, подтверждение `exclusive`/`bit_perfect` по текущему
  выходу, отключение эквалайзера, ReplayGain, сведения и громкости в
  bit-perfect, сохранение режима в профиле, выбор в настройках звука.
- TIM-94: профили `EqPreset` с 1–12 полосами и предусилением, запас по
  усилению, замена именованного фильтра без частичной цепочки, AutoEQ из
  буфера обмена (`PK`, отказ от `LS`/`HS`), отдельный режим `loudnorm`,
  совместимость старых трёхполосных пресетов и привязок к выходам.
- TIM-58: проверены единственный движок, границы DSP, PCM-доступность и
  прототип `wip/backup-2026-12-04` без восстановления ветки.
- Измерение: программный путь `ao=pcm` дал 0 отличающихся байт на
  s16/44100/2, а `equalizer` изменил 173398 из 176400 байт. Многополосный
  граф с предусилением, граничные полосы 20 Гц/20 кГц и `loudnorm` приняты
  libmpv. Аппаратный эксклюзивный выход не проверялся.
- Проверки: `cargo fmt --all --check`, `cargo clippy --all-targets
  --locked --features capture -- -D warnings`, `cargo test --locked
  --features capture --lib` (1015 passed, 164 ignored),
  `cargo xtask quality --docs --comments`.
- Ревью: два раунда `CHANGES_REQUESTED`, финальный раунд — `APPROVED` для
  `e4e69481` (замечания только nit, код после одобрения не менялся).
  Аппаратные проверки остаются `NOT VERIFIED` и не выдаются за приёмку.
- Передача: ветка готова к интеграции волны; MAIN LEAD выполняет PR,
  обязательные проверки Windows/Linux/macOS и сверку удалённого `main`.
  `Done` карточек — после интеграции и приёмки, не по факту ревью.
- Следующие шаги: TIM-108 (UX профилей), TIM-109 (визуализация),
  TIM-158 (графический редактор), TIM-159 (gapless, crossfade и
  нормализация), TIM-120 (приёмка).

## Очистка после merge

Удалить только завершённые временные ветки, worktrees и target-каталоги волны
после подтверждённого merge и проверки удалённого `main`. Сохранить
`wip/backup-2026-12-04`, stash-записи, `refs/backup/stash-0…8`, `flac/` и
пользовательские данные. Beta автоматически не публиковать.
