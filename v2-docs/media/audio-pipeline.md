---
id: media.audio-pipeline
status: implemented
type: architecture
sources:
  - app2/src/playback.rs
  - app2/src/playback/output.rs
  - app2/src/playback/capabilities.rs
  - app2/src/playback/autoeq.rs
  - app2/src/playback/mpv.rs
  - app2/src/playback/sound_preferences.rs
  - app2/src/playback/transitions.rs
  - app2/src/playback/worker.rs
  - app2/src/playback/worker/driver.rs
  - app2/src/playback/worker/driver/equalizer.rs
  - app2/src/playback/worker/driver/transition.rs
  - app2/src/storage/sound_preferences.rs
  - app2/src/ui/settings/sound.rs
  - app2/src/ui/settings/sound/equalizer.rs
  - app2/src/ui/player.rs
depends_on:
  - media.desktop-sound
  - decision.desktop-audio-input
  - integrations.soloist
  - media.dlna-output
  - persistence.database
  - gui.localization
related:
  - decision.audio-output-modes
  - research.audio-dsp
  - media.audio-analysis
---

# Аудиотракт настольного плеера

Единый контракт пути сигнала: от выбранного источника до конечного
устройства вывода. Контракт описывает один движок, один декодер и один
внутренний выход. Второй независимый аудиотракт не создаётся.

## Тракт

```mermaid
flowchart LR
    Source[Источник записи] --> Resolve[Выбор источника]
    Resolve --> Decode[Декодирование libmpv]
    Decode --> Pcm[Доступность PCM]
    Pcm --> Dsp[DSP: ReplayGain и af]
    Dsp --> Mix[Микширование и переходы]
    Mix --> Output[Устройство и backend]
    Output --> External[Внешний рендерер]
```

| Стадия | Владелец | Контракт | Не входит |
| --- | --- | --- | --- |
| Фактический источник | воркер, `resolve` | `SoundSource`, `QueueEntry` | выбор каталога и метаданных |
| Декодирование | libmpv | `current-tracks/audio`, `audio-params` | офлайн-анализ в `analysis` |
| Доступность PCM | ADR-012 | `PlaybackCapabilities::pcm` | публичные DTO провайдера |
| DSP | воркер, `af`-граф | `EqualizerSettings`, `ReplayGain` | таблицы анализа и эмбеддинги |
| Микширование | libmpv и `Transitions` | `TransitionPlan`, `set_blend_gain` | рендеринг видео |
| Конечное устройство | libmpv, DLNA, Soloist | `AudioDevice`, `PlaybackMode` | кодирование для Cast |
| Возможности backend | `PlaybackCapabilities` | `AudioSupport` | обещания интерфейса |
| Состояние и управление | `Playback`, `Command`, `Frame` | generation/sequence | UI-состояние экранов |

## Источник и PCM

Фактический источник фиксируется как `SoundSource`: `LocalFile`, `Cached`,
`Download`, `Stream`, `Link` или `Soloist`. Метаданные очереди сохраняются
при смене поставщика звука; журнал и статистика относятся к фактическому
источнику. Выбор источника описан в [звуке плеера](desktop-sound.md).

PCM — это декодированные отсчёты, а не кодированный файл. В текущем коде
`PlaybackCapabilities::pcm` всегда `Unavailable`: ни один продуктивный
источник не передаёт PCM в отдельный вход. Разрешённый вход обязан
предоставить формат кадров, частоту и каналы, ограниченный буфер с
обратным давлением, сигнал завершения и прерываемое чтение; эти условия
закреплены в [ADR-012](../decisions/ADR-012-desktop-audio-input.md).

Прототип в `wip/backup-2026-12-04` технически пригоден как основа для
такого входа: ограниченный буфер 250 мс, проверка отмены раз в 50 мс,
обратное давление на производителя, `mpv_stream_cb_add_ro` и `rawaudio`.
Ветка не восстанавливается и PCM-вход не включается без разрешённого
источника. [Оценка прототипа](../quality/backup-audit-2026-12-07.md#оценка-pcm-реализации).

## Декодирование и сигнал

libmpv декодирует файл или поток и сообщает три независимых среза:

- исходный формат контейнера: `current-tracks/audio/demux-samplerate`, кодек
  и битрейт;
- формат после декодера: `audio-params/format`, `samplerate`, `channel-count`;
- формат, переданный аудио API: `audio-out-params/*`.

`SignalFormat` хранит эти значения отдельно от `AudioQuality`. Совпадение
кодеков не доказывает lossless-происхождение, а формат PCM не доказывает
bit-perfect.

## DSP

Обработка остаётся декларативной и живёт в `af`-графе libmpv. Именованный
фильтр `@mediadeka-equalizer` содержит запас по усилению
(`volume=-XdB`) и параметрические полосы `equalizer=f=:t=q:w=:g=`.
Ошибка добавления снимает фильтр, чтобы не оставлять частичную цепочку.

| Возможность | Реализация | Граница |
| --- | --- | --- |
| ReplayGain | опция `replaygain=no|track|album` | защита по peak; нет EBU R128 и true peak |
| Эквалайзер | именованный `af`-фильтр, до 12 полос и предусиление | применяется к основному и входящему потоку |
| AutoEQ | разбор `ParametricEQ.txt` в профиль | только пиковые фильтры `PK` |
| Сведение | второй экземпляр libmpv и `volume-gain` | только локальные и кэшированные файлы |
| Gapless | `loadfile append` и hook `on_before_start_file` | совместимый локальный альбом |
| Нормализация громкости | `lavfi=[loudnorm=…]` по выбору | выключена по умолчанию, меняет динамику |

DSP меняет сигнал. Любой эффект, усиление или ресемплинг исключает
bit-perfect для текущего выхода.

## Эквалайзер, AutoEQ и профили

```rust
struct EqPreset {
    preamp_db: f64,
    bands: Vec<EqBand>,
}

struct EqBand {
    frequency_hz: f64,
    gain_db: f64,
    q: f64,
}
```

`EqPreset` хранит от 1 до 12 полос и предусиление. Диапазоны: 20–20 000 Гц,
−12…12 дБ и Q 0,1–12; предусиление −30…12 дБ. Старые профили с массивом
из трёх полос читаются как профиль без предусиления.

Запас по усилению считается один раз. Отрицательный `preamp_db` — это общий
запас (AutoEQ уже учитывает подъёмы полос). Неотрицательный `preamp_db`
добавляется поверх запаса по положительным усилениям полос. Цепочка
начинается с `volume=-X dB`, затем идут параметрические
`equalizer=f=:t=q:w=:g=`. Замена цепочки снимает прежний именованный
фильтр до добавления нового; ошибка добавления тоже снимает фильтр.

AutoEQ-профиль разбирается из `ParametricEQ.txt`: `Preamp:` и строки
`Filter N: ON PK Fc … Gain … Q …`. Отключённые фильтры пропускаются,
полочные `LS`/`HS` отклоняются, потому что текущий эквалайзер их не
воспроизводит. Импорт из буфера обмена заполняет редактор; имя, сохранение
и привязка к выходу остаются явными действиями пользователя.

Профиль наушников или устройства — это именованный `EqPreset` и его
привязка к конкретному выходу (`EqualizerSettings::outputs`). Пункт
`auto` имеет собственное назначение; выход без назначения играет без
фильтра. Удаление пресета удаляет все его привязки в той же записи.

## Нормализация громкости

`Normalization::Loudness` добавляет отдельный именованный фильтр
`@mediadeka-loudness` с `loudnorm=I=-16:TP=-1.5:LRA=11`. По умолчанию
режим выключен: он меняет динамику и не заменяет ReplayGain по тегам.
В bit-perfect оба фильтра снимаются.

## Микширование и переходы
libmpv владеет микшированием каналов (`audio-channels=auto-safe`). Сведение
запускает второй экземпляр и снижает уровень уходящего трека через
`volume-gain`; позиция передаётся поколением загрузки и ревизией перехода.
Устаревшая подготовка отменяется ручным переходом, сменой устройства или
сменой режима вывода.

## Выход и backend

Устройство выбирается по идентификатору libmpv: `auto`, `wasapi/{GUID}`,
`coreaudio/...`, `pipewire/...`, `pulse/...`, `alsa/...`, `jack/...`.
Внешние режимы управляют своим выходом: Soloist открывает системное
устройство сам, DLNA и Cast работают через рендерер. Внешний тракт не
получает локальные `fft`, `dsp`, `equalizer`, `crossfade` и `gapless`.

`PlaybackCapabilities` публикует независимые флаги `AudioSupport`:
`Unknown`, `Unavailable` или `Available`. Значение относится к активному
выходу и не переносится на другой backend.

## Режимы вывода

```rust
enum OutputMode {
    Shared,
    Exclusive,
    BitPerfect,
}
```

| Режим | libmpv | DSP | Громкость | Что подтверждается |
| --- | --- | --- | --- | --- |
| `Shared` | `audio-exclusive=no` | разрешён | доступна | backend поддерживает эксклюзивный запрос |
| `Exclusive` | `audio-exclusive=yes` | разрешён | доступна | backend принял эксклюзивный запрос |
| `BitPerfect` | `audio-exclusive=yes` | отключён | зафиксирована 100% | сигнал не изменён на программном пути |

Режим хранится в профиле звука (`SoundPreferences::output_mode`) как
`snake_case`; старые профили без поля читаются как `Shared`. Громкость
пользователя запоминается при входе в bit-perfect и восстанавливается при
выходе.

Bit-perfect отключает эквалайзер, ReplayGain, сведение и изменение
громкости. Gapless остаётся доступным: непрерывное воспроизведение не
меняет отсчёты. Внешние режимы игнорируют `OutputMode`.

## Матрица маршрутов

| Маршрут | PCM-вход | DSP и EQ | Exclusive | Bit-perfect | Громкость | Устройство |
| --- | --- | --- | --- | --- | --- | --- |
| Локальный файл, кэш, загрузка | декодируется внутри libmpv | да | да (WASAPI) | подтверждается по формату | плеер | выбор libmpv |
| Сетевой поток | декодируется внутри libmpv | да | да (WASAPI) | подтверждается при совпадении формата | плеер | выбор libmpv |
| Soloist | нет | нет, обработка у демона | нет | нет | WebSocket демона | системное устройство Soloist |
| DLNA и Cast | нет | нет | нет | нет | RenderingControl или рендерер | рендерер |
| Будущий PCM по ADR-012 | да, после разрешённого источника | да | да | подтверждается | плеер | выбор libmpv |

## Подтверждение

Запрос режима и подтверждение разделены. Ядро не выдаёт намерение за
результат.

- `exclusive`: `Available` только на подтверждённом backend. Сейчас это
  `wasapi` на Windows: libmpv принял `audio-exclusive=yes`. Другой backend
  на Windows — `Unavailable`; Linux и macOS — `Unknown`, потому что их
  эксклюзивный режим не проверен.
- `bit_perfect`: `Available`, только если одновременно подтверждены
  эксклюзивный backend, `volume=100`, `mute=no`, пустой `af`,
  `replaygain=no` и равенство `audio-params` с `audio-out-params`.
  Иначе — `Unavailable`; если эксклюзивный backend не подтверждён или
  неизвестен — `Unknown`.

Подтверждение обновляется при открытии входа, событии
`audio-params`/`audio-out-params` и перезапуске файла. После смены режима
или устройства состояние сбрасывается в `Unknown` и не берётся из прежнего
выхода. Аппаратное подтверждение эксклюзивного захвата устройства не
входит в это состояние: оно требует отдельного сравнения сигнала на
устройстве и помечено `NOT VERIFIED`.

## Состояние и управление

`Playback` владеет намерением и очередью, воркер — движком и выходом.
Команды идут через `Command`, состояние возвращается в `Frame` с
`generation` и `sequence`; запоздалый кадр не меняет актуальное состояние.
Смена режима вывода и настроек эквалайзера не запускает движок в пустом
плеере.

`Command::OutputMode` применяется к текущему выходу без перезагрузки трека
через `audio-reload`. `Command::Load` передаёт режим при первом открытии,
поэтому ленивый запуск воркера сохраняет выбранный тракт.

## Инварианты

- Один декодер и один внутренний выход; второй экземпляр существует только
  для сведения.
- Bit-perfect не оставляет применённых фильтров, усиления и ReplayGain.
- Ошибка фильтра или режима не роняет воркер и не оставляет звук в
  неверном состоянии.
- Подтверждение относится к текущему выходу и сбрасывается при остановке,
  ошибке и передаче звука внешнему рендереру.
- Настройки читаются и пишутся в профиль без запуска движка.
- Внешний рендерер не получает локальные DSP-возможности.

## Проверки

Ревизия кода `c448c206`, Windows x64, libmpv
`v0.42.0-169-gb7339522c` (client API 2.6), FFmpeg `N-129133-g1328c5613`,
2026-12-07. Байтовые измерения сделаны напрямую через libmpv с файловым
выходом `ao=pcm`, а не через прогон приложения.

| Проверка | Метод | Результат |
| --- | --- | --- |
| Прозрачность программного пути | `ao=pcm`, 1000 Гц, s16/44100/2, `volume=100`, `replaygain=no`, без `af` | 176400 из 176400 байт совпали, 0 отличий |
| Реальность DSP | тот же вход с `lavfi=[equalizer=f=1000:t=q:w=1:g=-6]` | 173398 из 176400 байт отличаются, peak 12000 → 8570 |
| Разбор `af` | `equalizer`, `alimiter`, `acompressor`, `loudnorm`, `crossfeed`, `dynaudnorm`, `firequalizer` | все графы приняты libmpv этой сборки |
| Опции вывода | `audio-exclusive`, `audio-device`, `audio-samplerate`, `audio-format`, `audio-channels`, `audio-pitch-correction` | присутствуют и записываются |
| Многополосный граф | `volume=-6.20dB` и три `equalizer` с AutoEQ-параметрами | граф принят, `af` подтверждён |
| Границы полос | 20 Гц и 20 000 Гц, Q 1 и 12, усиления +12 дБ | граф принят libmpv |
| Нормализация | `lavfi=[loudnorm=I=-16:TP=-1.5:LRA=11]` | граф принят libmpv |
| Запас по усилению | `volume=-12 dB` и `equalizer=g=12` | peak 12000, без запаса — 32767 (клиппинг) |

Измерение выполнено на файловом выходе `ao=pcm` и не затрагивало
пользовательское устройство. Тесты `playback::` проходят локально.

## NOT VERIFIED

- Аппаратное открытие WASAPI в эксклюзивном режиме и его поведение при
  занятом устройстве.
- Совпадение сигнала на физическом выходе с исходным файлом.
- Стоимость `af`-фильтров и задержка при переключении устройства.
- Поведение эксклюзивного режима на Linux и macOS.
- Набор фильтров в поставке libmpv на Linux и macOS.
- Задержка и CPU-стоимость `loudnorm` в реальном времени.
- Точность AutoEQ-профилей с полочными фильтрами: они отклоняются.

## Implementation

- `app2/src/playback/output.rs`
- `app2/src/playback/capabilities.rs`
- `app2/src/playback/autoeq.rs`
- `app2/src/playback/sound_preferences.rs`
- `app2/src/playback/mpv.rs`
- `app2/src/playback/worker/driver.rs`
- `app2/src/playback/worker/driver/equalizer.rs`
- `app2/src/ui/settings/sound.rs`
- `app2/src/ui/settings/sound/equalizer.rs`
