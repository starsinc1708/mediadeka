---
id: notes.astra-video
status: active
type: handoff
sources:
  - v2-docs/WORK-STATUS.md
related:
  - media.video-library
  - media.local-video
---

# Видеотека и видеоплеер

## Что изменилось

- **Локальный каталог:** индексация учитывает жёсткие ссылки, подмену файла, переподключение корня и неполный обход. Скрытые или непредставимые пути не обрывают просмотр соседних файлов; после плохого локального постера пробуется следующий.
- **Каталог и карточка:** пустые состояния не возникают во время загрузки, фокус показывается в прокрутке, длинные названия доступны целиком через подсказку и диктор. Хранятся разные позиции прокрутки списка и деталей, а доступные варианты источника различаются.
- **История и провайдеры:** более полная привязка истории, прогресса и постеров Jellyfin к нужным эпизодам и профилям; отдельные ошибки TorrServer. Проверка исчезнувшего локального файла не останавливает музыку до успешного открытия.
- **Видеоплеер:** доступны только поддерживаемые действия дорожек, глав и перемотки; уточнены Tab, полноэкранный Esc, повтор после EOF, позиция и переход к следующему эпизоду.

Связанные карточки: TIM-80, TIM-81, TIM-95, TIM-96, TIM-110 и TIM-160. Не считать этим закрытыми пользовательские списки просмотра, реальные проверки провайдеров или полную матрицу возможностей плеера.

Контракты: [видеотека](../media/video-library.md), [локальный видеоплеер](../media/local-video.md).

## Реестр отдельных изменений

Оригинальные заголовки Git сохранены, чтобы каждое изменение можно было найти по SHA. Для коротких записей без явного номера карточки основной контекст указан выше.

| Коммит | Изменение | Linear |
| --- | --- | --- |
| [`3da9422b`](https://github.com/starsinc1708/mediadeka/commit/3da9422b9fc5a346b86de0e9bf6154f49939ed2b) | TIM-80: reconcile hard-link aliases before applying partial video scans | [TIM-80](https://linear.app/timofey-argus/issue/TIM-80) |
| [`df2c1c89`](https://github.com/starsinc1708/mediadeka/commit/df2c1c899a72c0ff80bd3fd5599d31dcbc8ec8da) | TIM-95 Distinguish an empty local video catalog on Overview | [TIM-95](https://linear.app/timofey-argus/issue/TIM-95) |
| [`82eb34f8`](https://github.com/starsinc1708/mediadeka/commit/82eb34f813d9eb68bfb0c250b6d00d9b900c9451) | Present only playable actions in video detail rows | — |
| [`d4b8d072`](https://github.com/starsinc1708/mediadeka/commit/d4b8d072b0137c479f5549e373efe3a7a612b7eb) | TIM-160: finalize accessible action rows in video details | [TIM-160](https://linear.app/timofey-argus/issue/TIM-160) |
| [`624aa207`](https://github.com/starsinc1708/mediadeka/commit/624aa2070bae56ce9788f88664b26e13fe21a73c) | TIM-81 distinguish missing TorrServer catalog entries from outages | [TIM-81](https://linear.app/timofey-argus/issue/TIM-81) |
| [`37e86dbe`](https://github.com/starsinc1708/mediadeka/commit/37e86dbed7233efa5e08df3b292555307dc89774) | TIM-96 restart video load timeout on episode advance | [TIM-96](https://linear.app/timofey-argus/issue/TIM-96) |
| [`4d6514d7`](https://github.com/starsinc1708/mediadeka/commit/4d6514d765243f17edd467833876e326be7a46db) | TIM-110 Rank watch states before filtering Continue Watching | [TIM-110](https://linear.app/timofey-argus/issue/TIM-110) |
| [`92a5813f`](https://github.com/starsinc1708/mediadeka/commit/92a5813f50d92dc17b0cd9e0747891482480ae59) | TIM-160 Reveal focused playback rows within video detail | [TIM-160](https://linear.app/timofey-argus/issue/TIM-160) |
| [`2616f820`](https://github.com/starsinc1708/mediadeka/commit/2616f820b3fce6e8220072c01fb5e5310f3fcc0d) | Keep grouped Jellyfin movies in the video catalog | — |
| [`424bea67`](https://github.com/starsinc1708/mediadeka/commit/424bea6789db4596a564aa3f1a9ae1fc2098c4f4) | TIM-80 Rebind watcher when a video root resolves elsewhere | [TIM-80](https://linear.app/timofey-argus/issue/TIM-80) |
| [`361b3493`](https://github.com/starsinc1708/mediadeka/commit/361b3493335ccdd8c12be1b4c761e0b7d631e2fa) | TIM-95 Distinguish episode and progress in video playback rows | [TIM-95](https://linear.app/timofey-argus/issue/TIM-95) |
| [`a9b7df30`](https://github.com/starsinc1708/mediadeka/commit/a9b7df303ea730f06a1972d843d002eade3fce44) | TIM-80 Retry video index refresh notification when the channel is full | [TIM-80](https://linear.app/timofey-argus/issue/TIM-80) |
| [`f39fa7cc`](https://github.com/starsinc1708/mediadeka/commit/f39fa7ccfa03f4be9ce07899e823fffc9cee5311) | Show video resume save failures before old track notices | — |
| [`c376ce1e`](https://github.com/starsinc1708/mediadeka/commit/c376ce1e13db2b538f528e715fdc7448c948b8dd) | TIM-160 Keep detail playback focus keyed by the item across reloads | [TIM-160](https://linear.app/timofey-argus/issue/TIM-160) |
| [`8a2c7bf7`](https://github.com/starsinc1708/mediadeka/commit/8a2c7bf7d048bbbe6b6644e0ee4264c90dbec0a9) | TIM-80 Skip numbered season directories when inferring a title | [TIM-80](https://linear.app/timofey-argus/issue/TIM-80) |
| [`e168ad92`](https://github.com/starsinc1708/mediadeka/commit/e168ad9205c9ba1a472f7da9df8c3a0c9a68082c) | TIM-95 Avoid false empty movie and series states | [TIM-95](https://linear.app/timofey-argus/issue/TIM-95) |
| [`75c14173`](https://github.com/starsinc1708/mediadeka/commit/75c14173963c25da13d227d190eb752dba781382) | TIM-110 Read video history title and episode from the same binding | [TIM-110](https://linear.app/timofey-argus/issue/TIM-110) |
| [`c993fc44`](https://github.com/starsinc1708/mediadeka/commit/c993fc44b694fdeee11784d24784148adc90c34f) | TIM-96 Reveal focused track and chapter controls | [TIM-96](https://linear.app/timofey-argus/issue/TIM-96) |
| [`f45aec07`](https://github.com/starsinc1708/mediadeka/commit/f45aec07dff925a20a34445819d45758018aad3e) | TIM-160 Distinguish same-name local movie variants | [TIM-160](https://linear.app/timofey-argus/issue/TIM-160) |
| [`f495f8d6`](https://github.com/starsinc1708/mediadeka/commit/f495f8d657c51de0b01bbc7fc3a526718d50d2a2) | TIM-80 Preserve full video names with generic first words | [TIM-80](https://linear.app/timofey-argus/issue/TIM-80) |
| [`1aae8902`](https://github.com/starsinc1708/mediadeka/commit/1aae89020fa8b0e212036afdeb42332215dac845) | TIM-95 Keep local folder refresh focused by source identity | [TIM-95](https://linear.app/timofey-argus/issue/TIM-95) |
| [`6eeb575c`](https://github.com/starsinc1708/mediadeka/commit/6eeb575ceb9b0167b4123f83a87bf23d8e82db9c) | TIM-96 Explain unavailable external subtitles before file selection | [TIM-96](https://linear.app/timofey-argus/issue/TIM-96) |
| [`0a0d8ade`](https://github.com/starsinc1708/mediadeka/commit/0a0d8adedffc6a1e359969c59950e052ecd8e00f) | TIM-110 Apply the shared progress policy to Continue | [TIM-110](https://linear.app/timofey-argus/issue/TIM-110) |
| [`04f1edc1`](https://github.com/starsinc1708/mediadeka/commit/04f1edc1e44966fc4a17278d0a48178296fa9c1d) | TIM-160 Show saved video position without a known duration | [TIM-160](https://linear.app/timofey-argus/issue/TIM-160) |
| [`089da058`](https://github.com/starsinc1708/mediadeka/commit/089da0587526ceace80deca77ed3d46d35d77739) | TIM-80 Do not treat vanished observed entries as a complete scan | [TIM-80](https://linear.app/timofey-argus/issue/TIM-80) |
| [`e7ece232`](https://github.com/starsinc1708/mediadeka/commit/e7ece23246434891b0242ead1681b7fc9ae355be) | TIM-96 Disable chapter jumps when seeking is unavailable | [TIM-96](https://linear.app/timofey-argus/issue/TIM-96) |
| [`b43bf200`](https://github.com/starsinc1708/mediadeka/commit/b43bf2002e7bd305033c8092e967d856dc799055) | TIM-80 Reconcile watcher state after a failed manual rescan | [TIM-80](https://linear.app/timofey-argus/issue/TIM-80) |
| [`b1dc5122`](https://github.com/starsinc1708/mediadeka/commit/b1dc5122d37cbd232bdda50bb3f53c2fb0000279) | TIM-110 Show the latest profiled copy of each video episode | [TIM-110](https://linear.app/timofey-argus/issue/TIM-110) |
| [`9c80f5f6`](https://github.com/starsinc1708/mediadeka/commit/9c80f5f6314de54640ddd8169fa2ca3dd4e21282) | TIM-160 Include the season in accessible episode labels | [TIM-160](https://linear.app/timofey-argus/issue/TIM-160) |
| [`7c5e2a38`](https://github.com/starsinc1708/mediadeka/commit/7c5e2a38aa6a056405c1cc09bcdf6d6930affc63) | Expose disabled video transport actions to assistive technology | — |
| [`57fafdd9`](https://github.com/starsinc1708/mediadeka/commit/57fafdd93095d5af114d7c1d8099975c5262ffa7) | Keep archived video timestamps from blocking folder reconciliation | — |
| [`ed1125a9`](https://github.com/starsinc1708/mediadeka/commit/ed1125a90fa2a0e9642dab6a1407e88f2e82ca4a) | Keep focused video sidebar links visible in short windows | — |
| [`976d1d2d`](https://github.com/starsinc1708/mediadeka/commit/976d1d2d88026de4c55d346870bff4229850d042) | Bind Jellyfin poster jobs to the indexed title | — |
| [`c9358313`](https://github.com/starsinc1708/mediadeka/commit/c93583134443487181562e1d945852a941f0378d) | Keep source and progress visible for duplicate video filenames | — |
| [`052723f1`](https://github.com/starsinc1708/mediadeka/commit/052723f1dc4c7a3d3dc01ed88c432b5635119a00) | Detect same-stamp video file replacement in Unix fallback scans | — |
| [`2fdc6aa2`](https://github.com/starsinc1708/mediadeka/commit/2fdc6aa27a86819bb502d0dc78ba40261b48aed5) | TIM-96 Keep video track and chapter tab order in visual sequence | [TIM-96](https://linear.app/timofey-argus/issue/TIM-96) |
| [`117144cb`](https://github.com/starsinc1708/mediadeka/commit/117144cb90b971ba39759059e0a0b6e86e73559f) | Defer video browse empty states until data is settled | — |
| [`67e12df2`](https://github.com/starsinc1708/mediadeka/commit/67e12df2bc1edd0c511f31963272defd981a917c) | Keep the compact video detail header readable and accessible | — |
| [`e1c7841a`](https://github.com/starsinc1708/mediadeka/commit/e1c7841a5d5ed3c101cbf6e1c2bfb0dd63f8693a) | Keep completed checkpoints in the video history event | — |
| [`ec10cffc`](https://github.com/starsinc1708/mediadeka/commit/ec10cffca6f97aacc012262a404ff14872ca0951) | Disable folder refresh controls during video indexing | — |
| [`c068f3cf`](https://github.com/starsinc1708/mediadeka/commit/c068f3cf03d83c1a66b0dc55b63514f50cb45be5) | Fall back when a local video poster cannot be used | — |
| [`c9be18a2`](https://github.com/starsinc1708/mediadeka/commit/c9be18a251709740809f81f06eb8880798c8873c) | Keep long season and episode names readable in video details | — |
| [`dac76116`](https://github.com/starsinc1708/mediadeka/commit/dac76116537c3006d2507630d9eb42b2a6aa3709) | TIM-96 Ignore held Escape after leaving video fullscreen | [TIM-96](https://linear.app/timofey-argus/issue/TIM-96) |
| [`5d20956f`](https://github.com/starsinc1708/mediadeka/commit/5d20956f90ae667744df695986eb6abfa572014a) | Reveal focused video poster cards when tabbing through the catalog | — |
| [`99392bd6`](https://github.com/starsinc1708/mediadeka/commit/99392bd680f6bda78de464d19b3fcbb0adbab202) | Ignore excluded paths before batching video watcher changes | — |
| [`5b7fe01b`](https://github.com/starsinc1708/mediadeka/commit/5b7fe01b1f42de04f75e9dd8182cadd53f881b5b) | TIM-96 Expose disabled seek slider state to assistive technology | [TIM-96](https://linear.app/timofey-argus/issue/TIM-96) |
| [`a702ccd0`](https://github.com/starsinc1708/mediadeka/commit/a702ccd082a294c04571958cf5f6af058283780d) | Avoid interrupting music for missing video detail files | — |
| [`0723be5c`](https://github.com/starsinc1708/mediadeka/commit/0723be5c4360c1d9e7ae556fd3f2a14282608b8a) | Distinguish current video section from the last section in settings | — |
| [`031316cf`](https://github.com/starsinc1708/mediadeka/commit/031316cfc54b41060f0da624fefd55d0a37a7bc3) | Skip local video paths that cannot produce an exact locator | — |
| [`f0b068e1`](https://github.com/starsinc1708/mediadeka/commit/f0b068e126499da953e87f47dd45b2b0a72e99d9) | Restore video catalog scroll when leaving title details | — |
| [`d481a4dd`](https://github.com/starsinc1708/mediadeka/commit/d481a4dde8cb8c344f85bc29ec526661ee5fd37f) | TIM-96 Resume explicitly when playing an ended video | [TIM-96](https://linear.app/timofey-argus/issue/TIM-96) |
