---
id: research.architecture-audit
status: proposed
type: research
sources:
  - app2/src/lib.rs
  - app2/src/storage.rs
  - app2/src/storage/playlists.rs
  - app2/src/playlist/library/folders.rs
  - app2/src/playback/capabilities.rs
  - app2/src/ui/fluid_glass/audio/loopback.rs
  - app2/xtask/src/architecture.rs
  - app2/xtask/src/main.rs
  - v2-docs/architecture/module-boundaries.md
  - v2-docs/architecture/overview.md
depends_on:
  - architecture.module-boundaries
  - architecture.overview
  - quality.engineering-directive
  - quality.quality-gates
  - quality.agent-orchestration
related:
  - research.search-technologies
  - research.audio-dsp
  - research.platforms
---

# TIM-63: архитектурный аудит

Аудит границ модулей, долгов и рисков на `main` `eb3cfe4f`.
Изменения кода не выполнялись; проверен фактический граф зависимостей,
размеры модулей и расхождения спецификаций с поведением.

## Метод

- `cargo run -p xtask -- architecture-graph` (target worktree,
  `app2/target`), вывод совпал с `v2-docs/architecture/module-boundaries.md`.
- Подсчёт строк по `app2/src/**/*.rs` (без тестовых фикстур и vendor).
- Сверка `MIGRATIONS`, `INDEX`, `GRAPH` и текстов модулей.
- Автоматические гейты: `cargo xtask quality --docs --comments`.

## Фактический граф

```text
appearance: localization, runtime, storage, visual
integrations: localization, playback, playlist, providers, storage, telemetry
localization: model
media_session: playback, providers
model:
music: localization, model, playback, playlist, providers, runtime, storage, telemetry
playback: localization, model, music, playlist, providers, runtime, soloist, storage
playlist: localization, model, music, providers, storage
profile:
providers: localization, model, profile, telemetry
runtime:
shared_listening: model, music, playback, playlist, providers, runtime, storage
soloist: localization, playback, providers, storage
state: localization, music, providers, runtime, storage
storage: appearance, integrations, localization, model, music, playback, playlist, profile, providers, runtime, telemetry, visual
telemetry: model
ui: appearance, integrations, localization, media_session, model, music, playback,
    playlist, providers, runtime, shared_listening, soloist, state, storage,
    telemetry, updates, visual, gpui
updates: providers, runtime, telemetry
visual: localization
```

Allowlist провайдеров (`localization`, `model`, `profile`, `telemetry`)
работает: обратного пути в `music`, `ui` и `visual` нет. Это главный
защитный механизм после устранения цикла `music ↔ providers`.

## Наблюдения

### A1. Циклы остаются в хранилище и доменных сервисах

Фактические циклы: `storage ↔ integrations`, `storage ↔ appearance`,
`storage ↔ music`, `storage ↔ playback`, `storage ↔ playlist`,
`music ↔ playback`, `music ↔ playlist`, `playback ↔ soloist`.
`storage` также импортирует `providers` и `visual`, но обратного пути
из них нет, поэтому это не цикл. Причина циклов — `Store` владеет
снимками, историей и настройками доменных типов. Это не случайность:
границы проходят по данным, а не по вызовам.

Риск: любое изменение типа в `music`/`playback` может потребовать
правки `storage` и наоборот. Для новых подсистем это дороже, чем для
существующих.

### A2. Документация модулей отстаёт от графа

В таблице `module-boundaries.md` 10 владельцев состояния; она не
упоминает `shared_listening` и `updates`, хотя оба уже есть в графе.
`architecture/overview.md` перечисляет 16 модулей и пропускает
`localization`, `shared_listening` и `updates`. Фактически в
`app2/src/lib.rs` 19 модулей.

Риск: новый агент может не найти владельца для локализации, общей
комнаты или обновлений и создать параллельный контракт.

### A3. UI — крупнейший модуль и главный источник сложности

| Метрика | Значение |
| --- | --- |
| Файлов в `ui` | 308 |
| Строк в `ui` | ~106 000 |
| Файлов ≥ 500 строк во всём `app2/src` | 115 |
| Файлов ≥ 1000 строк | 16 |
| Самые крупные | `ui/playlist/popup.rs` 1738, `storage/tests.rs` 1625, `ui/player.rs` 1620, `ui/music/collections/list.rs` 1566, `ui/design_system/icons.rs` 1450, `ui/music/collections/views.rs` 1445, `ui/music/detail.rs` 1321, `ui.rs` 1310 |

Спецификация считает нормой 200–300 строк, 400–500 — поводом для
ревью. Формально это не гейт, но 16 файлов за 1000 строк — устойчивый
долг. `ui/playlist/popup.rs` и `ui/music/collections/*` стоит разбивать
по действиям и представлениям, а не по типам.

### A4. Дублирование FFT и спектральных примитивов

Два независимых FFT:

- `playback/quality/decode/spectrum.rs` — офлайн-оценка среза для
  качества файла;
- `ui/fluid_glass/audio/spectrum.rs` — визуализация.

Разные окна, частоты и потребители. Дублирование терпимо, но эталон
FFT и тесты стоит вынести в общий примитив, иначе исправление в одном
месте не попадает в другое.

### A5. Поиск локальной медиатеки — O(n)

`local_library_matches` использует `instr(mediadeka_normalize(...), ?)`
по всей таблице, без индекса по выражению. На 10 000 путей это
незаметно, на 100 000 — полноценный скан на каждое слово. Подробно:
[TIM-45](search-technologies.md).

### A6. Наблюдение за папками на не-Windows

На Linux/macOS watcher отсутствует, поэтому после каждого скана
`next_scan` равен 2 секундам. Спецификация локальной медиатеки говорит
о полном скане каждые 10 минут. Это функциональное расхождение и
прямая нагрузка на IO. Подробно: [TIM-49](platforms.md).

### A7. Зависимость от внутренних API площадок

Spotify (Pathfinder/spclient), Яндекс Музыка (`api.music.yandex.net`),
YouTube Music (`WEB_REMIX`), SoundCloud (`api-v2`) — внешние
контракты без SLA. Архитектурно адаптеры изолированы, но риск
деградации продукта высок. Подробно: [TIM-48](provider-matrix.md).

### A8. Нет спецификаций у части модулей

В `INDEX` нет отдельных документов для `appearance`, `visual`,
`telemetry`, `profile`, `playlist` и `media_session`. Часть контрактов
размазана по `module-boundaries`, `database`, `executors` и
`desktop-controls`. Это не обязательно ошибка, но затрудняет проверку
«кто владеет правилом».

### A9. Резервирование миграций

`MIGRATIONS` содержит 65 записей; версия — позиция в массиве
(`user_version = index + 1`). 64–65 MusicScope уже implemented; далее 66–68
`domain.canonical-identity`, 69 `media.personalization`, 70
`media.madok-wave/audio`. Предложения этой волны: 71 — поиск,
72 — видео; следующий свободный — 73. Конкретные номера подтверждает
LEAD/координатор миграций, реестр ведётся в
`persistence/database.md`. Миграция 70 по плану создаёт `track_audio` и
`track_analysis_attempt`, поэтому TIM-56 не вводит отдельную
миграцию. Любая новая схема (поиск, видео, DSP-настройки) должна
сначала обновить реестр, иначе появится конфликт.

### A10. Гейт комментариев проверяет только изменённые строки

`cargo xtask quality --comments` сканирует `git diff HEAD` и новые
файлы. Старые комментарии в `playback/quality/decode/spectrum.rs` и
`ui/fluid_glass/audio/loopback.rs` не ловятся, пока файл не изменён.
При касании этих файлов комментарии нужно удалить или перенести в
спецификацию.

## Приоритеты

| Приоритет | Наблюдение | Почему сейчас |
| --- | --- | --- |
| P0 | A6 watcher 2 с | Постоянная нагрузка на IO и батарею; расхождение с контрактом |
| P0 | A9 резерв миграций | Блокирует поиск, видео и другие схемы |
| P1 | A5 поиск O(n) | Станет заметно на больших медиатеках |
| P1 | A2 документация модулей | Дешёвая правка, снижает риск ошибок агентов |
| P2 | A3 размер UI | Дорого, но не блокирует продукт |
| P2 | A4 дублирование FFT | Локальный рефакторинг при следующем касании |
| P3 | A1 циклы | Фундаментально, требует отдельного ADR и бюджета |
| P3 | A7 внешние API | Продуктовый риск, не решается рефакторингом |
| P3 | A8 отсутствующие спецификации | Писать по мере изменения модулей |

## Рекомендации

1. Обновить `module-boundaries.md` и `overview.md`: привести таблицу
   владельцев и список модулей к 19 модулям `lib.rs`, добавив
   `localization`, `shared_listening` и `updates`. Это минимальная
   фактическая правка.
2. Исправить watcher и обновить `media/local-library.md`: либо
   нативный watcher, либо polling 10 минут с backoff. Убрать
   недокументированные 2 секунды.
3. Предложить 71 под поиск и 72 под видео; 73 — следующий свободный.
   Конкретные номера подтверждает LEAD/координатор миграций; не менять
   64–70.
4. Ввести бюджет на размер файла в ревью: новые файлы > 400 строк —
   обоснование, > 800 — разбиение. Не ломать существующие разом.
5. При следующем касании `spectrum.rs` вынести общий FFT-примитив и
   эталонный тест.
6. Добавить в `quality --architecture` проверку, что список модулей в
   `module-boundaries.md` совпадает с графом. Сейчас такого гейта нет.
7. Для внешних API ввести еженедельный smoke-тест адаптеров на
   контролируемых ответах; не выдавать его за живую приёмку.

## Риски аудита

- Метрики строк зависят от способа подсчёта; тесты и фикстуры включены.
- Граф `xtask` статический: он не видит динамических вызовов через
  трейты и `cfg`, поэтому циклы могут быть неполными.
- Оценки стоимости рефакторинга не измерялись.
- Часть наблюдений (A6) требует воспроизведения на Linux/macOS.

## Открытые вопросы

- Допустимо ли оставить цикл `storage ↔ доменные модули` как
  архитектурный компромисс.
- Нужен ли отдельный слой репозиториев или достаточно текущего
  `Store`.
- Где владелец правил `telemetry`, `appearance`, `visual`.
- Нужен ли общий `analysis`-модуль для FFT и дескрипторов.
- Какие модули считаются «продуктовыми», а какие — инфраструктурой.

## NOT VERIFIED

- Реальная стоимость рефакторинга `ui` и `storage`.
- Влияние 2-секундного скана на Linux/macOS в измеримом выражении.
- Полнота статического графа для `cfg`-веток и трейтов.
- Отсутствие скрытых циклов через макросы и re-export.
- Число документов и точный результат гейтов до прогона.

## Следующий шаг

Отдельным небольшим PR исправить A2 (документация модулей) и A6
(watcher), затем согласовать с LEAD миграцию 71 под поиск. A1 и A3
вынести в отдельные задачи с оценкой, не смешивая с продуктовыми
исследованиями.
