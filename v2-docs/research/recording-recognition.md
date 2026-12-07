---
id: research.recording-recognition
status: proposed
type: research
sources:
  - app2/Cargo.toml
  - app2/src/model/page.rs
  - app2/src/music.rs
  - app2/src/music/sound.rs
  - app2/src/music/service/release/evidence.rs
  - app2/src/music/links/musicbrainz.rs
  - app2/src/storage/music.rs
depends_on:
  - domain.canonical-identity
  - integrations.musicbrainz
  - media.local-library
  - quality.license-audit
  - persistence.database
related:
  - decision.canonical-identity
  - media.audio-analysis
  - integrations.provider-contract
  - security.credentials
  - research.musicscope-composition
---

# TIM-147: распознавание музыкальных записей

## Вопрос и критерии

Нужен способ отличить локальный файл без MBID/ISRC от известной записи и
найти дубликаты внутри медиатеки, не нарушая правила
[канонической идентичности](../domain/canonical-identity.md#fingerprint-и-similarity).

Критерии:

- работает на Windows, Linux и macOS без обязательного сетевого сервиса;
- не отправляет аудио и не требует учётной записи для локального режима;
- не подтверждает издание, версию или remaster по отпечатку;
- имеет понятный технический статус, а вопросы прав вынесены владельцу;
- укладывается в бюджет MusicBrainz;
- даёт измеримую точность и стоимость на локальном корпусе.

Границы: код, документация и релизы проверены 2026-12-07. Живые запросы
AcoustID не выполнялись: нет ключа приложения и пользовательского ключа.
Локальный опыт выполнен на синтетическом аудио и не заменяет измерение на
пользовательской музыке. Продуктовый план относит распознавание к
долгосрочным возможностям; это исследование не поднимает приоритет и не
вводит функцию в текущую волну.

## Проверенные ревизии

| Компонент | Ревизия | Заявленная лицензия (не проверена) | Источник заявленной лицензии |
| --- | --- | --- | --- |
| Chromaprint | tag `v1.6.2`, `51620b63d0302e604e21acd66d7dfa69977e3d53` | LGPL-2.1 в целом; собственный код MIT | `LICENSE.md`, `README.md`, `src/chromaprint.h` |
| AcoustID server | `832e898eaabb897589764b7c9bde776a505426b3` | MIT | `LICENSE` |
| AcoustID web service | страница от 2026-12-07 | сервис: non-commercial; база: CC BY-SA 3.0, MB-mapping CC0 | `acoustid.org/webservice`, `/license`, `/database`, `/privacy`, `/stats` |
| audfprint | `dpwe/audfprint`, HEAD 2019-09-24 | MIT | `LICENSE` |
| Dejavu | `worldveil/dejavu`, HEAD 2024-04-22 | MIT | `LICENSE.md` |
| Panako | HEAD `2026-09-17` | AGPL-3.0 | `license.txt`, `README.textile` |
| Olaf | HEAD `2026-10-16` | AGPL-3.0 | `LICENSE` |
| chromaprint-next | crate `0.1.0`, repo HEAD `6eb8d2aba5ff171a2d54bd613e9342c26654d25c` | MIT AND LGPL-2.1-or-later | `README.md`, `docs/benchmarks.md`, crates.io |
| audiofp | crate `0.4.7`, repo HEAD `d2107b7eee034a56ee81590b24d07e8383390ab3` | MIT | `README.md`, `Cargo.toml` |
| `chromaprint` (Rust bindings) | crate `0.2.0`, 2022 | MIT, но требует нативную LGPL-библиотеку | crates.io |

## Матрица вариантов

| Вариант | Что даёт | Точность / покрытие | Стоимость интеграции | Платформы | Заявленная лицензия | Риск | Техническое решение |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Chromaprint + AcoustID lookup | отпечаток локального файла → recording MBID | 88,2 % поисков находят совпадение; только 30,6 % AcoustID связаны с MusicBrainz | средняя: нативная LGPL-библиотека или Rust-порт, клиент API, ключи, кэш | Win/Linux/macOS | Chromaprint LGPL-2.1, сервис non-commercial, ключ пользователя с 2027 | сеть, приватность, неполное покрытие, смена API | **условный GO** |
| Chromaprint + собственный индекс | дубликаты и near-duplicate только внутри своей медиатеки | высокая для того же мастера; не находит неизвестную запись | средняя: хранение отпечатков, сравнение, порог | Win/Linux/macOS | LGPL-2.1 | ложные совпадения при разных версиях; нет внешней базы | **GO, локальный режим** |
| `chromaprint-next` | bit-identical Rust-порт Chromaprint | заявлена побитовая совместимость; бенчмарк 2× быстрее C на M1 Max | средняя: новая зависимость, alpha `0.1.0` | Rust, все целевые | MIT + LGPL-2.1 | молодой проект, 14 звёзд, мало независимых проверок | **пилот, не production** |
| `audiofp` | Wang/Panako/Haitsma, свой matcher | нет совместимости с AcoustID; качество зависит от собственной базы | средняя | Rust, все целевые | MIT | молодой проект; нет БД и проверенного корпуса | **технически не для MBID**, применим для локального dedupe-пилота |
| audfprint | landmark fingerprint, собственный индекс | 66,0 % при 1 % FPR; 7,1 % при +2 полутона; 85,2 % re-record | высокая: Python/NumPy, свой индекс | Python | MIT | 2019, тяжёлый для desktop, нет Rust | reference; поставка — `OWNER_REVIEW_REQUIRED` |
| Dejavu | landmark fingerprint + MySQL/Postgres | 100 % для точного файла; устойчивость к шуму ограничена | высокая: Python + БД | Python | MIT | не для идентификации неизвестной записи; БД | **технически не для неизвестной записи**, reference |
| Panako | устойчив к speed/pitch | research-grade; сильные стороны на сдвиге скорости | высокая: Java, LMDB, ffmpeg | JVM | AGPL-3.0 | патенты Shazam | технически возможен; права и патенты — `OWNER_REVIEW_REQUIRED` |
| Olaf | компактный C fingerprint | research-grade | высокая: C, собственная сборка | C | AGPL-3.0 | — | технически возможен; права — `OWNER_REVIEW_REQUIRED` |
| AcoustID без Chromaprint | нет | — | — | — | — | API требует fingerprint | **неприменимо** |

Заявленные лицензии не проверены владельцем. «NO-GO» в таблице означает
техническую непригодность или отклонённый технический вариант, а не
юридический запрет. Правовой статус каждого варианта —
`OWNER_REVIEW_REQUIRED`; решение по использованию принимает владелец.

Числа audfprint/Chromaprint взяты из независимого benchmark 2026-10-02
([arXiv:2610.04151v1](https://arxiv.org/html/2610.04151), раздел 5.3):
Recall@1 0,805 у Chromaprint и 0,851 у audfprint; при пороге 1 % ложных
срабатываний — 0,704 и 0,660; на сдвиге +2 полутона — 0,006 и 0,071; на
simulated re-record — 0,451 и 0,852. Это подтверждает: Chromaprint хорош для
точного/почти точного файла и плох для pitch/speed и перезаписи.

## AcoustID: факты, влияющие на продукт

- Сервис бесплатен только для некоммерческого использования. Коммерческое
  использование требует отдельного соглашения через `acoustid.biz`.
- Ограничение — около 3 запросов/с на пользователя; при превышении HTTP 429,
  код 14 `too_many_requests`; сервис может замедлять и при соблюдении лимита.
- Нужен `client`-ключ приложения. Для lookup с 2027-01-01 обязателен
  пользовательский ключ; без него — ошибка 21 `user_key_required`. Ключ можно
  получить копированием или через link-flow; он не должен находиться в коде
  приложения.
- `POST /v2/lookup` принимает `duration` всего файла, `fingerprint` и
  `meta=recordingids`; ответ содержит AcoustID, score и recording MBID.
  Несколько recording ID — нормальная ситуация, не доказательство.
- Статистика на 2026-12-06: 77,1 млн AcoustID, 95,2 млн отпечатков,
  22,5 млн recordings; 88,2 % поисков находят совпадение; только 30,6 %
  AcoustID связаны с MusicBrainz. У 6,69 % AcoustID два recording MBID,
  у 1,30 % — три, у 0,44 % — четыре, у 0,53 % — пять и более.
- Заявлено, что база отпечатков и метаданных — CC BY-SA 3.0, кроме
  MusicBrainz–AcoustID mapping, который CC0. Это не мешает онлайн-lookup;
  включение выгрузки базы в поставку — `OWNER_REVIEW_REQUIRED`.
- Приватность: отправляются IP, User-Agent, отпечаток, длительность и ключи;
  fingerprint и метаданные submissions публикуются без связи с аккаунтом;
  серверные логи — 14 дней, счётчики — 90 дней. Загрузка аудио не требуется,
  но отпечаток всё равно является сетевым следом.

## Chromaprint: формат и локальный опыт

- Вход — PCM 16-bit, 1–2 канала; библиотека сама ресемплирует. Отпечаток —
  массив 32-bit subfingerprints; один элемент ≈ 123,8 мс, то есть около
  8 элементов/с и 32 байта/с в raw-виде.
- `fpcalc` по умолчанию считает первые 120 с, но отдаёт полную длительность;
  для AcoustID нужна длительность всего файла.
- Raw fingerprint пригоден для сравнения; base64/compressed — для передачи.
  Сравнение — не побитовое равенство, а выравнивание и доля совпавших
  subfingerprints; порог калибруется отдельно.

Изолированный опыт: Windows, `ffmpeg 9.0.2-full_build-www.gyan.dev`,
синтетический chirp 180 с, 44,1 кГц, stereo. Команды и результаты:

```text
ffmpeg -i chirp.flac -f chromaprint -fp_format raw chirp.fp.raw
```

| Вход | Время | Размер | Байт/с | Совпадение subfingerprints |
| --- | --- | --- | --- | --- |
| FLAC 180 с | 135–173 мс | 5 728 B | 31,8 | база |
| MP3 128 kbps, тот же сигнал | 131 мс | 5 728 B | 31,8 | 99,37 % точных 32-bit элементов |
| 30-с фрагмент с 60-й секунды | — | 884 B | — | лучшее выравнивание 60,04 с, 70,1 % элементов |

Границы доказательства: синтетический сигнал, одна машина, один кодек; это
подтверждает формат, скорость и устойчивость к перекодированию, но не
точность на реальной музыке. Для 10 000 треков по 4 минуты — около 76 МБ
raw-отпечатков; для 100 000 — около 760 МБ. Время 0,14–0,17 с на 3 минуты
означает около 25 минут одного потока на 10 000 треков; с четырьмя
воркерами — около 6 минут, без учёта декодирования разных форматов.

### Известные, неизвестные и ложные совпадения

| Класс | Пример | Ожидаемое поведение |
| --- | --- | --- |
| Известная запись | локальный FLAC совпадает с AcoustID, один recording MBID | кандидат с score; пользователь подтверждает; связь создаётся только после подтверждения |
| Неизвестная запись | AcoustID не нашёл или нет recording MBID | `NoLink`/`not_found`; отрицательный кэш 24 ч; не считать ошибкой файла |
| Ложное совпадение | remaster/live/cover/другой микс дал высокий score | `Candidate`, не `SameRecording`; связь не создаётся; оба claim сохраняются |
| Неоднозначность | один AcoustID → два recording MBID | `Ambiguous`; пользователь выбирает или отказывается; не кэшировать как `not_found` |
| Конфликт | AcoustID даёт MBID A, тег/ISRC даёт MBID B | `Conflict`; связь не создаётся; требуется сильное доказательство |

Порог score не задаётся этим исследованием. Для калибровки нужен корпус:
точные копии, перекодирование, remaster, live, radio edit, cover, шум,
обрезка, разные издания. До калибровки любой score — только ранжирование.
Это соответствует правилу
[ADR-014](../decisions/ADR-014-canonical-identity.md#alternatives): fingerprint
не является источником идентичности.

### Связь с существующим resolver

`MusicPage.isrc`, `release_details.musicbrainz_release_id`, `PlaylistTrack` и
`music/service.rs` уже умеют проверять ISRC, release MBID, UPC и треклист.
AcoustID-кандидат не вызывает `verify` автоматически и не создаёт
`ConfirmedLink`: он добавляется в набор кандидатов для пользователя. После
подтверждения запись может пройти обычный путь MusicBrainz, но только при
наличии независимого доказательства. Иначе остаётся `IdentityClaim` с
`provenance = Fingerprint` и `confidence = Candidate`.

### UX

1. Пользователь выбирает локальный трек → «Определить запись».
2. Показывается, что будет отправлено: отпечаток, длительность, ключ
   приложения; аудио не отправляется.
3. Если ключа пользователя нет — предложить связать AcoustID или отменить.
4. Результат: список кандидатов с названием, исполнителем, альбомом,
   recording MBID и score; кнопки «Подтвердить», «Это не та запись»,
   «Искать вручную».
5. Подтверждение создаёт claim/связь по правилам identity; отказ сохраняет
   `Rejected`, чтобы не предлагать снова без новых данных.
6. Ошибка сети/лимита показывается отдельно от «не найдено»; повтор не
   запускается автоматически.

## Архитектурное решение

1. **Локальный отпечаток — отдельный кандидатный сигнал.** Новый модуль
   `music/fingerprint` (proposed) принимает PCM локального файла, хранит
   `algorithm`, `algorithm_version`, `duration_ms`, `fingerprint` и
   идентичность файла (канонический путь, размер, `mtime`, SHA-256).
   Отпечаток не входит в `CatalogId`, не создаёт `CatalogEntity` и не
   участвует в выборе издания.
2. **Сеть — только по явному действию.** «Определить запись» для выбранного
   локального файла: вычислить отпечаток, проверить кэш, отправить один
   запрос AcoustID с `duration` и `meta=recordingids`, показать кандидатов.
   Автоматического прохода по медиатеке, фоновой отправки и отправки при
   импорте нет.
3. **Результат — `IdentityClaim` с `provenance = Fingerprint` и
   `confidence = Candidate`.** Score хранится только для ранжирования. Один
   кандидат с высоким score всё равно требует подтверждения пользователем или
   независимого ISRC/MBID. Несколько recording ID — `Ambiguous`, не
   `Confirmed`. Это уже закреплено в
   [ADR-014](../decisions/ADR-014-canonical-identity.md#alternatives) и
   [канонической идентичности](../domain/canonical-identity.md#provenance-и-confidence).
4. **Кэш lookup.** Положительный ответ — 30 суток, отрицательный — 24 часа,
   `Ambiguous` — 24 часа, временная ошибка не кэшируется. Ключ включает
   `fingerprint_hash`, `duration`, `algorithm_version`, `meta`, `user_scope`.
   Существующая `identity_lookup` не имеет `lookup_kind = acoustid`; это
   изменение контракта и миграции, требует согласования LEAD.
5. **Ключи.** `client`-ключ приложения — публичный, но хранится в одном месте
   и не логируется. Пользовательский ключ — только в vault, привязан к
   профилю, не попадает в SQLite, экспорт и логи. Отзыв ключа — удаление
   строки и кэша пользователя.
6. **Rate limit и отмена.** Не более 3 запросов/с на пользователя и не более
   одного одновременного lookup; `429` — пауза по `Retry-After`, иначе
   экспоненциальная; отмена проверяется до и после сети; UI-поток не
   блокируется.
7. **Приватность.** Отпечаток, путь, результат и score не пишутся в
   телеметрию и общие логи. Пользователь видит, что именно отправляется, и
   может удалить локальные отпечатки и кэш. Для сетевых потоков отпечаток не
   считается: аудио ещё не получено, а условия площадки могут запрещать
   анализ.

### Предлагаемые типы (proposed, не реализованы)

```rust
pub(crate) enum FingerprintAlgorithm {
    ChromaprintTest2,
}

pub(crate) struct LocalFingerprint {
    pub algorithm: FingerprintAlgorithm,
    pub algorithm_version: u16,
    pub duration_ms: u64,
    pub file_sha256: [u8; 32],
    pub raw: Vec<u32>,
}

pub(crate) struct FingerprintCandidate {
    pub acoustid: String,
    pub recording_mbid: Option<String>,
    pub score: f32,
    pub ambiguous: bool,
}
```

`FingerprintCandidate` не заменяет `ConfirmedLink` и не пишется в
`catalog_binding`. Преобразование в claim выполняет слой идентичности после
миграций 66–68.

## Ограничения и риски

- AcoustID заявляет отдельные условия для коммерческого использования;
  применимость к Mediadeka — `OWNER_REVIEW_REQUIRED`, агент не делает
  юридическую оценку.
- С 2027-01-01 lookup без пользовательского ключа не работает. Это меняет
  онбординг: пользователь должен связать AcoustID-аккаунт или вставить ключ.
- 30,6 % AcoustID связаны с MusicBrainz; для остальных 69,4 % запись можно
  определить, но нельзя получить recording MBID. Это не ошибка клиента, а
  предел данных.
- Score не является доказательством: 6,69 % AcoustID указывают на два
  recording MBID. Автоматическое объединение запрещено.
- Chromaprint плохо устойчив к pitch/speed и перезаписи; для live, remix,
  ускоренных версий и «каверов» результат будет `NoLink` или кандидат.
- Raw-отпечатки растут линейно: 76 МБ на 10 000 треков. Нужна политика
  удаления при удалении файла и ограничение размера.
- Нативная LGPL-библиотека технически требует динамической линковки или
  механизма перелинковки и уведомлений; статическая сборка требует
  object files/перелинковки. Достаточность и права — `OWNER_REVIEW_REQUIRED`.
- `chromaprint-next` — alpha с малым числом пользователей; его «bit-identical»
  заявление проверено только его авторами. Независимый тест обязателен.
- `fpcalc`/FFmpeg-путь зависит от сборки FFmpeg с `--enable-chromaprint`;
  текущий bundled FFmpeg/libmpv не гарантирует этот muxer.
- Патенты Shazam/Panako — потенциальный риск для некоторых алгоритмов;
  Chromaprint и audfprint в benchmark не помечены как патентно-обременённые,
  но это не проверено. Вопрос владельцу — `OWNER_REVIEW_REQUIRED`.

## Заявленные лицензии и техническая поставка

Заявленные лицензии — непроверенные upstream-факты. Правовой статус —
`OWNER_REVIEW_REQUIRED`; агенты не делают юридических GO/NO-GO.

| Вариант поставки | Техническое использование | Вопрос владельцу |
| --- | --- | --- |
| Chromaprint shared library | Возможно при dynamic linking | Достаточны ли upstream-текст, уведомление, исходники и возможность замены |
| Chromaprint static link | Требует object files или иного механизма перелинковки | Допустима ли такая поставка |
| `fpcalc` subprocess | Технически возможно; проверить сборку и состав файлов | Допустима ли конкретная сборка и её условия |
| `chromaprint-next` | Технически возможно после независимого теста; alpha | Подтвердить заявленную MIT + LGPL-2.1 и уведомления |
| `audiofp` | Технически возможно для локального пилота; нет AcoustID-совместимости | Подтвердить условия |
| audfprint/Dejavu | Только reference; Python/БД и не тот сценарий | Нужно ли использовать как reference |
| Panako/Olaf | Технически возможно, но Java/C и патентные риски | Допустимо ли использование с учётом AGPL и патентов |
| AcoustID DB download | Технически возможно | Допустима ли поставка базы и на каких условиях |

## Оценка ресурсов

| Работа | Оценка |
| --- | --- |
| Локальный fingerprint + хранение + удаление | 2–3 недели одного инженера |
| AcoustID client, ключи, кэш, отмена, rate limit | 2 недели |
| Интеграция с claims, UI выбора кандидата, тесты | 1–2 недели |
| Итого MVP (без CI и без миграций identity) | 5–7 недель |
| Постоянное хранение | ~76 МБ / 10 000 треков; ~760 МБ / 100 000 |
| Вычисление | 0,14–0,17 с / 3 мин на текущей машине; 10 000 треков ≈ 25 мин в один поток |
| AcoustID | 3 запроса/с; 10 000 запросов ≥ 56 мин при идеальном лимите, но пакетный проход запрещён |
| Бинарный размер Chromaprint | ~1 МБ (оценка из аудита лицензий); `chromaprint-next` — меньше, но alpha |

Оценки времени — инженерные, не измерены на полной сборке. CI не запускался.

## Техническое решение и права

- **Технически применимо:** локальный Chromaprint (или `chromaprint-next` после
  независимого теста) для duplicate detection и как кандидатный сигнал;
  хранение только локально; opt-in.
- **Технически применимо с ограничениями:** AcoustID lookup для локальных
  файлов при наличии пользовательского ключа и явного согласия; результат
  только `Candidate`. Права и non-commercial условия — `OWNER_REVIEW_REQUIRED`.
- **Технически отклонено:** автоматическое подтверждение записи/издания по
  score; фоновая отправка всей медиатеки; отправка аудио; статическая линковка
  Chromaprint без механизма перелинковки.
- **Не входит в текущую волну:** миграция `identity_lookup` под AcoustID и
  изменение `MusicPage`/`PlaylistTrack` без согласования LEAD и ADR-014.
- **Права:** использование Chromaprint, AcoustID, Panako/Olaf и базы AcoustID
  требует решения владельца. Агенты фиксируют заявленные лицензии, ссылки и
  технические варианты, но не выносят юридический вердикт.

## Открытые вопросы / NOT VERIFIED

- Точность на реальном корпусе Mediadeka (разные жанры, live, remaster,
  радио-версии) не измерена.
- Порог score и правило выбора между несколькими recording MBID не
  откалиброваны.
- Правовой статус коммерческой поставки Mediadeka и применимость условий
  AcoustID — `OWNER_REVIEW_REQUIRED`; это не проверено агентом.
- Поведение AcoustID при link-flow и отзыве пользовательского ключа —
  NOT VERIFIED (документация прочитана, живой запрос не выполнен).
- Наличие `--enable-chromaprint` в bundled FFmpeg/libmpv и лицензия
  конкретного `fpcalc` — NOT VERIFIED.
- `chromaprint-next` на Windows/Linux и на реальных 48 кГц файлах не
  проверялся; его бенчмарк — Apple M1 Max.
- Влияние fingerprint на размер профиля и время миграции при 100 000 треках —
  NOT VERIFIED.

## Передача LEAD

1. Подтвердить продуктовый статус (non-commercial) и допустимость AcoustID.
2. Выделить отдельный ADR на fingerprint: локальный режим, сетевой lookup,
   хранение, ключи, миграция.
3. Не включать fingerprint в обязательный путь воспроизведения и в
   автоматическое объединение.
4. Для реализации выбрать: нативная LGPL-библиотека с dynamic linking или
   `chromaprint-next` после независимого теста. Технический выбор фиксируется в
   ADR; вопросы прав — в `quality/license-audit.md`, решение за владельцем.
5. Перед миграцией согласовать `lookup_kind = acoustid`. `identity_lookup`
   входит в зарезервированные 66–68, отдельный номер для AcoustID не
   назначается. Реестр `persistence/database.md` фиксирует 70 — audio
   analysis и 71 — search; расхождение 70/71 закрыто.

## Источники

- [Chromaprint v1.6.2](https://github.com/acoustid/chromaprint/tree/v1.6.2) ·
  [LICENSE.md](https://github.com/acoustid/chromaprint/blob/v1.6.2/LICENSE.md) ·
  [README](https://github.com/acoustid/chromaprint/blob/v1.6.2/README.md)
- [AcoustID Web Service](https://acoustid.org/webservice) ·
  [License](https://acoustid.org/license) ·
  [Database](https://acoustid.org/database) ·
  [Statistics](https://acoustid.org/stats) ·
  [Privacy](https://acoustid.org/privacy)
- [AcoustID server](https://github.com/acoustid/acoustid-server)
- [Watermarks and Fingerprints benchmark, arXiv:2610.04151v1](https://arxiv.org/html/2610.04151)
- [audfprint](https://github.com/dpwe/audfprint) ·
  [Dejavu](https://github.com/worldveil/dejavu) ·
  [Panako](https://github.com/JorenSix/Panako) ·
  [Olaf](https://github.com/JorenSix/Olaf)
- [chromaprint-next](https://github.com/attilagyorffy/chromaprint-next) ·
  [audiofp](https://github.com/themankindproject/audiofp)
- [MusicBrainz AcoustID](https://musicbrainz.org/doc/AcoustID)
