---
id: notes.astra-engineering
status: active
type: handoff
sources:
  - v2-docs/WORK-STATUS.md
related:
  - cache.architecture
  - media.audio-pipeline
  - quality.work-status
---

# Производительность, кэш и технические контракты

## Что изменилось

- **GPUI и графика:** переиспользуются результаты фильтра умных плейлистов, подготовленные строки меню и буферы измерений; графическая работа пропускается для пустой области. Экспериментальная маска дока не опубликована.
- **Кэш и предзагрузка:** сжатая обложка не копируется для каждого размера; готовая палитра переиспользуется. Устранены двойной учёт старого растра и нарушение очереди вытеснения. В бюджет текстов включены переводы. Предзагрузка учитывает отмену, профиль сервера, режим повтора и дубликаты запросов.
- **SQLite, транспорт и воспроизведение:** переиспользуются подготовленные удаления при пакетах файлов, отменённый прогресс не наследуется другой задачей, отброшенные HTTP-ответы освобождаются до паузы. Убраны лишняя очистка PCM и FFT при запросе только амплитуды; внешний тракт без сигнала не имитирует спектр.
- **Звук и диагностика:** уточнено поведение кроссфейда при буферизации, паузе, конце входящего трека и таймере сна. Настройки сохраняют последний измеренный объём кэша до нового удачного замера.

Связанные карточки: TIM-92, TIM-109, TIM-125, TIM-156, TIM-159. Замеров FPS, VRAM/RAM, задержек и энергопотребления для этой волны нет. Поздняя SQL-правка нечёткого поиска не опубликована.

Контракты: [кэш](../cache/architecture.md), [аудиотракт](../media/audio-pipeline.md), [готовность к приёмке](verification.md).

## Реестр отдельных изменений

Оригинальные заголовки Git сохранены, чтобы каждое изменение можно было найти по SHA. Для коротких записей без явного номера карточки основной контекст указан выше.

| Коммит | Изменение | Linear |
| --- | --- | --- |
| [`28a28da9`](https://github.com/starsinc1708/mediadeka/commit/28a28da996b7dcdae5911d4354e3d3d5d307b58a) | Avoid copying compressed artwork when rendering another DPI variant | — |
| [`55ffedfe`](https://github.com/starsinc1708/mediadeka/commit/55ffedfe1f7c943850afce872642ecc6b2b53189) | Reuse a resident artwork palette without decoding a sample variant | — |
| [`63f2035e`](https://github.com/starsinc1708/mediadeka/commit/63f2035e3b963431ba2b109ae87ce79c99e52121) | Reuse bounded frame timing buffers in live diagnostics | — |
| [`eb61f7f4`](https://github.com/starsinc1708/mediadeka/commit/eb61f7f4723a5a21b8423346b4dbb58ad9c19e02) | Perf audio: reuse PCM bytes and read only published visual samples | — |
| [`af4a3ea0`](https://github.com/starsinc1708/mediadeka/commit/af4a3ea05c400f531b97a720bb8ba6f8d613064d) | Skip Fluid Glass submissions when the canvas has zero extent | — |
| [`c2eda4b9`](https://github.com/starsinc1708/mediadeka/commit/c2eda4b94eb420f92dc819a44129e95b708110f2) | Perf audio: skip FFT when visual consumers only need amplitude | — |
| [`b122d60a`](https://github.com/starsinc1708/mediadeka/commit/b122d60af0ed58f74c1af66e27a9a6d5a21a8448) | TIM-92 Keep search invalidation atomic with cache publication | [TIM-92](https://linear.app/timofey-argus/issue/TIM-92) |
| [`1b698cfc`](https://github.com/starsinc1708/mediadeka/commit/1b698cfcb8b3fa74efdf283214192e13a22b78d3) | TIM-159: finish normally when staged crossfade promotion fails | [TIM-159](https://linear.app/timofey-argus/issue/TIM-159) |
| [`db0f0d31`](https://github.com/starsinc1708/mediadeka/commit/db0f0d315a3143d020b3e22e3d9fbc16b8aca2c8) | TIM-125 Link search history and cache behavior to their implementation | [TIM-125](https://linear.app/timofey-argus/issue/TIM-125) |
| [`d6cc3b45`](https://github.com/starsinc1708/mediadeka/commit/d6cc3b451bd1e048a9333f1d6d29a1d9f22b723b) | TIM-92 Avoid decoding unchanged stale playlist snapshots twice | [TIM-92](https://linear.app/timofey-argus/issue/TIM-92) |
| [`2fffbe9c`](https://github.com/starsinc1708/mediadeka/commit/2fffbe9c6301eb4c43347830edb9c71ff5e2f488) | TIM-109 expose video audio ownership to production visualization | [TIM-109](https://linear.app/timofey-argus/issue/TIM-109) |
| [`9e4f0ced`](https://github.com/starsinc1708/mediadeka/commit/9e4f0ceddbf8fa337ac45faf029cd69076446d41) | TIM-109 clear reactive visuals when PCM capture fails | [TIM-109](https://linear.app/timofey-argus/issue/TIM-109) |
| [`2e65bc93`](https://github.com/starsinc1708/mediadeka/commit/2e65bc93219a4928168361f28a83b692e849cd52) | TIM-125 align video and ListenBrainz contracts with deferred evidence | [TIM-125](https://linear.app/timofey-argus/issue/TIM-125) |
| [`0c32d100`](https://github.com/starsinc1708/mediadeka/commit/0c32d100ef8fa263a3f405be8b9d7dcfce64bb1d) | Show measured artwork cache usage in settings (TIM-156) | [TIM-156](https://linear.app/timofey-argus/issue/TIM-156) |
| [`f7cd0211`](https://github.com/starsinc1708/mediadeka/commit/f7cd02113c78710d01361c6efbc16f5b6b164b1d) | Keep queued-only metadata prefetch below current-track priority (TIM-92) | [TIM-92](https://linear.app/timofey-argus/issue/TIM-92) |
| [`30e4de4d`](https://github.com/starsinc1708/mediadeka/commit/30e4de4dffc37762051edb0da85e66c544e06daa) | TIM-159 honor elapsed sleep deadline during prepared handoff | [TIM-159](https://linear.app/timofey-argus/issue/TIM-159) |
| [`33d60148`](https://github.com/starsinc1708/mediadeka/commit/33d60148f2d42d6a126ce406c815d8a456a653ec) | Require a valid local audio file for offline availability (TIM-92) | [TIM-92](https://linear.app/timofey-argus/issue/TIM-92) |
| [`79857267`](https://github.com/starsinc1708/mediadeka/commit/79857267510852c110812c5101637a13290ae81c) | TIM-159 handle staged playback events before crossfade promotion | [TIM-159](https://linear.app/timofey-argus/issue/TIM-159) |
| [`29433de2`](https://github.com/starsinc1708/mediadeka/commit/29433de2439b28ceff4372af7798ccd71d0b8da1) | Reconcile metadata prefetch when queue repeat changes (TIM-92) | [TIM-92](https://linear.app/timofey-argus/issue/TIM-92) |
| [`8fbe5fdc`](https://github.com/starsinc1708/mediadeka/commit/8fbe5fdc9e42f6c48430e0e0257453d9aaff1599) | TIM-125 Align video catalog graph and product documentation with implemented slices | [TIM-125](https://linear.app/timofey-argus/issue/TIM-125) |
| [`9c72188d`](https://github.com/starsinc1708/mediadeka/commit/9c72188d2376160c98beb75b74c4610cceadf9d2) | TIM-109 Explain why audio visualization pauses during playback | [TIM-109](https://linear.app/timofey-argus/issue/TIM-109) |
| [`e7854839`](https://github.com/starsinc1708/mediadeka/commit/e7854839a5d0da842f3a3abc2d43d7abc823f0be) | TIM-92 Require a current account for offline metadata availability | [TIM-92](https://linear.app/timofey-argus/issue/TIM-92) |
| [`f7e48c2c`](https://github.com/starsinc1708/mediadeka/commit/f7e48c2cb63b01e4dd5b4eebc8a4e7abe632b780) | TIM-159 Avoid handing off a crossfade to a buffering track | [TIM-159](https://linear.app/timofey-argus/issue/TIM-159) |
| [`5121b12b`](https://github.com/starsinc1708/mediadeka/commit/5121b12be5f8ae87b96ec66b3c49c14394b9183a) | TIM-109 Explain hidden player visualization in compact windows | [TIM-109](https://linear.app/timofey-argus/issue/TIM-109) |
| [`92462d79`](https://github.com/starsinc1708/mediadeka/commit/92462d794a42b1180ecd64f62650b06c8c04d50f) | TIM-125 Separate prefetch limits and offline acceptance in the product spec | [TIM-125](https://linear.app/timofey-argus/issue/TIM-125) |
| [`5e5afee3`](https://github.com/starsinc1708/mediadeka/commit/5e5afee35e71b14245491144ed189b7c332257ac) | TIM-159 Reconfirm crossfade compatibility after audio format changes | [TIM-159](https://linear.app/timofey-argus/issue/TIM-159) |
| [`b69f8203`](https://github.com/starsinc1708/mediadeka/commit/b69f8203590a76e5e399f7316a742228a8e2d8cd) | TIM-92 Count only distinct direct targets in related metadata prefetch | [TIM-92](https://linear.app/timofey-argus/issue/TIM-92) |
| [`88cdce52`](https://github.com/starsinc1708/mediadeka/commit/88cdce52d03fa00f74c00d1987615e29ef6bc786) | TIM-159 Honor resume when a crossfade ends before the next poll | [TIM-159](https://linear.app/timofey-argus/issue/TIM-159) |
| [`af67ebaa`](https://github.com/starsinc1708/mediadeka/commit/af67ebaa762a6066c55b34113233396f0244075b) | TIM-92 Retry a resident artwork miss after its cooldown | [TIM-92](https://linear.app/timofey-argus/issue/TIM-92) |
| [`bf450f1f`](https://github.com/starsinc1708/mediadeka/commit/bf450f1f43cfc55a64b4bcb57da1263b151dc516) | TIM-92 Keep duplicate recordings out of the lyrics prefetch window | [TIM-92](https://linear.app/timofey-argus/issue/TIM-92) |
| [`30dde879`](https://github.com/starsinc1708/mediadeka/commit/30dde8798f81297df5c094f310c43dac609105ef) | TIM-125 Document the session audio visualization in the Fluid Glass product spec | [TIM-125](https://linear.app/timofey-argus/issue/TIM-125) |
| [`79e51874`](https://github.com/starsinc1708/mediadeka/commit/79e51874882459551c93d2c6bb27a03a85eb0fc8) | Keep playlist failure cache scoped to the shared read leader | — |
| [`52d1d6e0`](https://github.com/starsinc1708/mediadeka/commit/52d1d6e01db265ca09ee1c2a5030d6f95a987a70) | Avoid double-counting stale artwork during replacement | — |
| [`882a7f7e`](https://github.com/starsinc1708/mediadeka/commit/882a7f7e0f313fbfca621e72a5c6a4b7a760ad8e) | TIM-109 Keep unavailable audio route visible in reduced motion | [TIM-109](https://linear.app/timofey-argus/issue/TIM-109) |
| [`e389655f`](https://github.com/starsinc1708/mediadeka/commit/e389655f785c9f96974d74b16b5b105a14b7edce) | TIM-125: distinguish implemented command palette from network search concepts | [TIM-125](https://linear.app/timofey-argus/issue/TIM-125) |
| [`774cff0f`](https://github.com/starsinc1708/mediadeka/commit/774cff0f3b8637c9f98d08c6d8d2a3924fff70bf) | Skip account and snapshot lookup for cancelled metadata prefetch | — |
| [`8ee279c7`](https://github.com/starsinc1708/mediadeka/commit/8ee279c727fe55f6035af88ffa02e80c1db665b1) | Keep the last measured artwork cache size during refresh | — |
| [`a2dd6375`](https://github.com/starsinc1708/mediadeka/commit/a2dd637548613391da75b5e6944964cdae4138e7) | Preserve FIFO eviction order for stale artwork | — |
| [`996be87c`](https://github.com/starsinc1708/mediadeka/commit/996be87c21ca4209fa1fdc511370d37a480817c0) | Require an explicit profile for server-scoped metadata prefetch | — |
| [`538693d2`](https://github.com/starsinc1708/mediadeka/commit/538693d229a727fa77b30e51b43990fc8a5f1940) | Account for embedded translations in the lyrics memory cache | — |
