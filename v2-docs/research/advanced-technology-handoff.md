---
id: research.advanced-technology-handoff
status: proposed
type: research
sources:
  - app2/src/music/library/index.rs
  - app2/src/providers.rs
  - app2/src/storage.rs
  - android/app/src/main/java/io/github/starsinc1708/mediadeka/LocalLibrary.kt
depends_on:
  - research.recording-recognition
  - research.musicscope-composition
  - research.provider-extensions
  - research.device-sync
related:
  - domain.canonical-identity
  - media.musicscope-scope
  - integrations.provider-contract
  - persistence.database
  - quality.license-audit
---

# Advanced Technology Research: handoff LEAD

## База

- Репозиторий: `starsinc1708/mediadeka`, worktree
  `tim-147-146-111-140-research`.
- База: `14e7bac43b9a3b280651835785dfc99be7d6dcbd`
  (`wave/integration-2026-12-07` на 2026-12-07).
- Ветка: `task/TIM-147-146-111-140-research`.
- Код приложения, схемы, миграции и общие контракты не изменялись.
- CI не запускался. Полный кроссплатформенный прогон — за LEAD.
- Linear прочитан через GraphQL API; все четыре карточки находятся в
  `Backlog`, поэтому исследование не меняет очередь текущей волны.

| Карточка | Роль | Приоритет | Состояние | Зависимости |
| --- | --- | --- | --- | --- |
| TIM-147 | Technology Researcher | 4 | Backlog | related TIM-73 (In Review), TIM-82 |
| TIM-146 | Architect | 4 | Backlog | related TIM-67 (In Review), TIM-68, TIM-112 |
| TIM-111 | Architect | 4 | Backlog | related TIM-35 |
| TIM-140 | Security Reviewer | 3 | Backlog | нет relations |

## Что подготовлено

| Документ | Содержание | Техническое решение |
| --- | --- | --- |
| [recording-recognition.md](recording-recognition.md) | Chromaprint/AcoustID, audfprint, Dejavu, Panako/Olaf, chromaprint-next, audiofp; заявленные лицензии, API, приватность, прототип | локальный fingerprint технически применим; AcoustID требует решения владельца по правам и приватности; автоподтверждение отклонено технически |
| [musicscope-composition.md](musicscope-composition.md) | именованные `ScopeSet`, существующая проекция, правила дубликатов, UX, миграция `space_view` | именованные наборы технически применимы; каноническая library table и автослияние отклонены технически |
| [provider-extensions.md](provider-extensions.md) | static adapter, Flacora, WASM, sidecar, native dylib; permissions, credentials, netguard, подпись | общая платформа сейчас не оправдана; static adapter и read-only PoC при 2+ use cases технически допустимы |
| [device-sync.md](device-sync.md) | private/syncable, export, change log, E2EE, pairing, replay, conflicts, shared room | export/import технически применим; full sync и CRDT всей БД сейчас отклонены технически |

Заявленные лицензии в документах — непроверенные upstream-факты. Правовой
статус Chromaprint/AcoustID, AGPL/NC-компонентов и внешних хранилищ —
`OWNER_REVIEW_REQUIRED`; агенты не делают юридических GO/NO-GO.

## Ключевые выводы

### TIM-147

- Заявлено: Chromaprint — LGPL-2.1, собственный код MIT; AcoustID — отдельный
  сервис с non-commercial условиями, 3 запроса/с и обязательным
  пользовательским ключом для lookup с 2027-01-01. Лицензии не проверены
  владельцем; статус прав — `OWNER_REVIEW_REQUIRED`.
- 88,2 % поисков AcoustID находят совпадение, но только 30,6 % AcoustID
  связаны с MusicBrainz. Это потолок внешней идентификации.
- Независимый benchmark: Chromaprint 0,704 при 1 % FPR, 0,006 на +2 полутона,
  0,451 на re-record; audfprint 0,660, 0,071, 0,852. Chromaprint — для
  точного/почти точного файла, не для live/remix.
- Локальный прототип: 180 с → 5 728 B (31,8 B/с), 135–173 мс; MP3 128 kbps
  дал 99,37 % точных subfingerprints; 30-с фрагмент выровнялся на 60,04 с.
  Синтетика, не точность на музыке.
- Облачная проверка: общее начало двух записей даёт одинаковый fingerprint,
  а обрезок — одинаковый высокий score; unknown и тишина требуют отказа
  от совпадения. [Proposed ADR-022](../decisions/ADR-022-local-fingerprint-candidates.md):
  локальная подсказка **вне** resolver claims, без автосвязи; AcoustID и
  поставка не входят в текущий срез, сетевое действие не предлагается.

### TIM-146

- Актуальное решение в [исследовании](musicscope-composition.md) и
  [proposed ADR-021](../decisions/ADR-021-library-source-presets.md): GO для
  UX-проверки, NO-GO продуктовой реализации пока не подтверждена польза.
- `Vec<Scope>` подходит для фильтра проекции, но пустой список и ключ
  из нескольких источников сейчас превращаются в All. Для набора нужны
  стабильный ключ и явная фильтрация, включая пустой результат и область
  поиска/счётчиков. Не перестраивать `space_view` по старому предложению.
- Отзыв скрывает точный профиль без удаления членства. Явное отключение
  удаляет членство; повторное подключение не добавляет его обратно.
  TIM-146 не открывает вторую активную привязку той же площадки.

### TIM-111

- Закрытый `ProviderId` и `match`-диспетчеризация пронизывают UI, storage,
  playback, telemetry и бюджеты; это нормально для first-party, но не для
  сторонних расширений.
- Есть только один provider use case (новый источник) и один read-only
  (metadata/lyrics/scrobbler). По условию TIM-111 этого недостаточно для
  платформы плагинов.
- Navidrome (GPL-3.0) — рабочий reference: Extism/wazero, manifest
  permissions, host functions, netguard с проверкой IP, per-plugin storage.
  Код не копируется; модель можно воспроизвести независимо. Правовой статус
  заимствования — `OWNER_REVIEW_REQUIRED`.
- Extism BSD-3, Wasmtime Apache-2.0. WASM не даёт сеть/файлы сам; нужен host
  API, который сам становится attack surface. Full provider — sidecar с OS
  sandbox, не WASM.
- Flacora даёт требования к manifest/событиям/очереди/отмене, но не является
  security model.

### TIM-140

- Credentials, аудио, кэши, локальные пути и очередь не синхронизируются.
  Пользовательские плейлисты, настройки, история и лайки — синхронизируются.
- Android сейчас читает `MediaStore` и не имеет SQLite-профиля; без нового
  локального хранения sync на Android невозможен.
- Joplin (AGPL-3.0) — reference user-owned target + E2EE; Actual (MIT) —
  reference CRDT; cr-sqlite/sqlite-sync не подходят для всей текущей схемы
  из-за triggers/FTS/STRICT и внешнего backend.
- Рекомендация: Phase 0 export/import, затем change log + user-owned target
  с E2EE; full sync/P2P/CRDT — не в следующей волне.

## Приоритет для следующей волны

1. **TIM-147:** локальная проверка и proposed ADR-022 готовы к независимому
   ревью. Дальше только ограниченный корпус с разрешением владельца; права
   и приватность нужны для отдельного решения по поставке/AcoustID.
2. **TIM-146:** TIM-53 (`Done`), TIM-67/68 (`In Review`); нативная проверка
   базового вида TIM-112 (`Backlog`). Предложение и макет готовы к ревью;
   реализация только при подтверждённой пользе.
3. **TIM-111:** не строить платформу; улучшить static adapter contract и
   подготовить ADR с критериями. Read-only PoC — только при 2+ use cases.
4. **TIM-140:** зависит от решения по Android local DB и target; начать с
   export/import и threat model, не с sync.

## Риски и blockers

- **Лицензии:** заявлены Chromaprint LGPL-2.1; AcoustID non-commercial; база
  CC BY-SA 3.0; Panako/Olaf AGPL; Navidrome/Jellyfin GPL. Это непроверенные
  upstream-факты. Правовой статус — `OWNER_REVIEW_REQUIRED`; решение принимает
  владелец, а не агент.
- **Privacy:** AcoustID требует пользовательский ключ и отправляет
  отпечаток; sync target может быть внешним. Оба сценария требуют явного
  согласия.
- **Миграции:** TIM-146 предлагает аддитивное хранение вместо перестройки
  `space_view`; схемы/номера не утверждены. Для актуального распределения
  версий см. [реестр](../persistence/database.md#резервирование-миграций).
- **Android:** отсутствие локальной БД — отдельный blocker TIM-140.
- **CI:** не запускался; результаты локального прототипа — не приёмка
  закоммиченной ревизии.

## Что нужно от LEAD

1. Назначить владельцев ADR и номера (017+): fingerprint, provider
   extensions, scope sets, sync threat model.
2. Подтвердить, что TIM-147/146/111/140 остаются в последующей волне, а не
   в текущей.
3. Для TIM-147: передать владельцу вопрос по AcoustID и выбранному пути
   Chromaprint; агенты фиксируют технические факты, решение по правам за
   владельцем.
4. Для TIM-146: подтвердить UX-сценарий и провести независимое ревью
   ADR-021; схему и версию согласовать только при GO реализации.
5. Для TIM-111: подтвердить gate 2+ use cases; не начинать платформу.
6. Для TIM-140: выбрать Android local DB и target; начать с export/import.
7. Назначить независимое ревью документов и только после него — реализацию.

## Проверки

- Прочитаны код, `v2-docs`, Linear (GraphQL API), GitHub/GitHub raw,
  официальные страницы AcoustID/MusicBrainz, README/лицензии проектов.
- Локальный прототип Chromaprint: `ffmpeg 9.0.2-full_build-www.gyan.dev`,
  Windows, синтетический chirp; команды и числа в
  [recording-recognition.md](recording-recognition.md).
- Живые AcoustID/MusicBrainz запросы с ключами не выполнялись; CI не
  запускался.
- `git status` чистый после коммита; SHA коммита фиксируется в сообщении
  о передаче. Коммит содержит только документы, без кода и миграций.
