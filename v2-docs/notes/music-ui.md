---
id: notes.astra-music-ui
status: active
type: handoff
sources:
  - v2-docs/WORK-STATUS.md
related:
  - gui.interaction
  - gui.musicscope-ux
  - media.local-search
  - integrations.listenbrainz
---

# Музыкальный интерфейс и интеграции

## Что изменилось

- **MusicScope и навигация:** компактный селектор, отдельные профили, статусы повторной загрузки, прокрутка к активному пункту и возврат фокуса. «Вся история» не перезаписывает фильтр журнала. Полный поиск сохраняет контекст, историю и прокрутку; Ctrl+K открывает точную сущность без непрошеного запуска.
- **Медиатека и Fluid Glass:** общая логика действий, фильтров и шапок артистов, альбомов и плейлистов; квадратные музыкальные обложки, свет вокруг обложки, компактные меню. При обновлении видимые строки и выбор не заменяются пустотой.
- **Плеер и настройки:** устойчивый порядок действий в mini-player и полноэкранном режиме, открытие правой панели и читабельный источник сигнала. В EQ раздельные сохранение и назначение, защита черновика при импорте, клавиатурное раскрытие графика. Параметры оформления показывают фактическое состояние применения и причины паузы эффектов.
- **Тексты, история и вход:** перевод TTML показывается только при явной разметке; старый снимок истории остаётся при ошибке. ListenBrainz различает согласия чтения и отправки, повреждённый ответ не выдаёт за пустую историю. Для гостя и входа уточнены действия отмены, отказа, повтора и возврата.

Связанные карточки: TIM-68, TIM-71, TIM-78, TIM-79, TIM-106 и TIM-158. ListenBrainz outbox не считается активированным; закрытия задач нет.

Контракты: [интерфейс](../gui/interaction.md), [поиск](../media/local-search.md), [аудиотракт](../media/audio-pipeline.md), [ListenBrainz](../integrations/listenbrainz.md).

## Реестр отдельных изменений

Оригинальные заголовки Git сохранены, чтобы каждое изменение можно было найти по SHA. Для коротких записей без явного номера карточки основной контекст указан выше.

| Коммит | Изменение | Linear |
| --- | --- | --- |
| [`fa0589bd`](https://github.com/starsinc1708/mediadeka/commit/fa0589bdf7b09950f3befea2633592d5107d6908) | UI-first: retain playlist rows and selection during refresh | — |
| [`02cca8d5`](https://github.com/starsinc1708/mediadeka/commit/02cca8d559bff790ed008cce5645db952887716d) | UI-first: distinguish playlist refresh, errors and empty search | — |
| [`81e62e0e`](https://github.com/starsinc1708/mediadeka/commit/81e62e0e653914fe1d1329fa57872442f02510b2) | TIM-78/TIM-79: retarget search and palette without widening account scope | [TIM-78](https://linear.app/timofey-argus/issue/TIM-78), [TIM-79](https://linear.app/timofey-argus/issue/TIM-79) |
| [`b9844615`](https://github.com/starsinc1708/mediadeka/commit/b984461518d9d03ddf0c6d3fa9d693153c7969e1) | Give the right panel stable keyboard-accessible mode switches | — |
| [`006505c4`](https://github.com/starsinc1708/mediadeka/commit/006505c4fc05d4523c967179c3ca1ca5ff3069c2) | Keep inspector scroll per track and compact queue actions | — |
| [`26ccf194`](https://github.com/starsinc1708/mediadeka/commit/26ccf194d41c5f081ebd3d5f3ad0e1cb568a3ed2) | Share responsive header metrics across artists, albums and playlists | — |
| [`415765ac`](https://github.com/starsinc1708/mediadeka/commit/415765acf130296287039cee29b384030ed8cbda) | TIM-78: require explicit link submission after context changes | [TIM-78](https://linear.app/timofey-argus/issue/TIM-78) |
| [`26a08fed`](https://github.com/starsinc1708/mediadeka/commit/26a08fed86088258def159908e6ebc3ee307abf7) | UI Home: put resume and owned music ahead of recommendations | — |
| [`82640cb8`](https://github.com/starsinc1708/mediadeka/commit/82640cb8c6cfbb3c4e5b5f87a02e60a0417b30e2) | UI settings align group rhythm, switches, and inline feedback | — |
| [`707e23dd`](https://github.com/starsinc1708/mediadeka/commit/707e23dd156f0c67acc2986c16dc0804f3ab1cd8) | UI settings align responsive connection and diagnostics action rows | — |
| [`03b2661e`](https://github.com/starsinc1708/mediadeka/commit/03b2661e1de1560c6e8f0aef74b7cedbdbad1668) | UI-first: keep library collections and smart playlists visible during sync | — |
| [`bd3700f8`](https://github.com/starsinc1708/mediadeka/commit/bd3700f8d3da5be9017b2cd50622b90f36fca698) | UI-first: distinguish smart retry and invalidate stale playback affordances | — |
| [`5afd7e34`](https://github.com/starsinc1708/mediadeka/commit/5afd7e34e3b99ae3f9a3d77e6fdfbb13f697deaf) | UI separate ListenBrainz account access, permissions, and history states | — |
| [`d2d29025`](https://github.com/starsinc1708/mediadeka/commit/d2d29025d9b109d66983f395eb39861b5e177740) | Keep dock content at its final width during the reveal | — |
| [`1d22de9a`](https://github.com/starsinc1708/mediadeka/commit/1d22de9a39753e47b65b7bdd1b64209f84b9e724) | UI-first: consistently group musical context menu actions | — |
| [`59ba19f4`](https://github.com/starsinc1708/mediadeka/commit/59ba19f4d32bf4eee7eb0140bd903364b1c274d3) | Include create and shuffle in the menu taxonomy | — |
| [`76b0d904`](https://github.com/starsinc1708/mediadeka/commit/76b0d9041551acbad79197e8fb21194d72114016) | Unify playback controls and keep music-detail actions reachable on narrow headers | — |
| [`a391adab`](https://github.com/starsinc1708/mediadeka/commit/a391adabdc3db1073535fd5b6991f8d249fb892f) | UI-first: reuse library pin controls across cards and rows | — |
| [`21d7bff0`](https://github.com/starsinc1708/mediadeka/commit/21d7bff0cc8726f8c1ea1eaf19cedb611da7f48c) | UI Home: keep service and cache cues legible in a narrow layout | — |
| [`91695341`](https://github.com/starsinc1708/mediadeka/commit/91695341dcac8bb7982e10ab65ecf0911b52a347) | UI Home: keep shelf pagination readable and keyboard reachable at narrow sizes | — |
| [`7a0934bc`](https://github.com/starsinc1708/mediadeka/commit/7a0934bc580c9f870271e4a40f0d8dc43c0dd1b2) | Budget player tools for reduced DIP width without hiding controls | — |
| [`070cf4d7`](https://github.com/starsinc1708/mediadeka/commit/070cf4d717347089d2754375ec5d8e00d43af9fd) | UI-first: cap music menus and keep keyboard scroll on action rows | — |
| [`9c58d78f`](https://github.com/starsinc1708/mediadeka/commit/9c58d78fd0d3510983c8e37d43048bbc23d29d7b) | Remove per-menu dividers superseded by action organization | — |
| [`fc2cca26`](https://github.com/starsinc1708/mediadeka/commit/fc2cca26fde0e908d52a4491f4d7e126c16fd314) | Unify artwork-local lighting and secondary metadata in music detail headers | — |
| [`3ee1e6e2`](https://github.com/starsinc1708/mediadeka/commit/3ee1e6e2ef1c6c881d911b4c1184332d2956c842) | UI-first: unify library filter controls and remove duplicate reset actions | — |
| [`d1afc06d`](https://github.com/starsinc1708/mediadeka/commit/d1afc06d1ee42ab405f623bd31023c5e35e605a5) | UI-first: keep listening history usable across refresh failures | — |
| [`59e15b06`](https://github.com/starsinc1708/mediadeka/commit/59e15b0654834397d896093a2b91905e480760ad) | UI onboarding clarify sign-in methods and guest entry | — |
| [`641798b2`](https://github.com/starsinc1708/mediadeka/commit/641798b241235d72750c00de8ea15ce6233c4b65) | Search: open exact current result identity without implicit playback | — |
| [`5c8f6d9b`](https://github.com/starsinc1708/mediadeka/commit/5c8f6d9b1ddb2f1da6d2495d013e7b5bf4e96d4d) | Show verified playback source and observed signal in the track inspector | — |
| [`5dda34e7`](https://github.com/starsinc1708/mediadeka/commit/5dda34e75f7c6d3971ac353d046863293eb62309) | Keep mini-player controls reachable in short windows | — |
| [`e6a5ca53`](https://github.com/starsinc1708/mediadeka/commit/e6a5ca53c960283143313c31f820914394ef4e81) | UI-first: retain listening statistics for the same scope during refresh | — |
| [`629672e1`](https://github.com/starsinc1708/mediadeka/commit/629672e18217f7ed9c812b4c73321bc4bea10459) | UI-first: reuse equalizer curve and distinguish invalid drafts | — |
| [`a3dfe300`](https://github.com/starsinc1708/mediadeka/commit/a3dfe3007f49bea4174ac2fa3e9a67fa891d5be5) | UI onboarding distinguish access failures and guest recovery actions | — |
| [`982a3111`](https://github.com/starsinc1708/mediadeka/commit/982a3111ee48a284b81eac5205b6846125e17c78) | Search: give quick results stable keyboard identity and a full-search action | — |
| [`b93966ad`](https://github.com/starsinc1708/mediadeka/commit/b93966ad0d4b49542cecb3fc5976b863c14b3e8a) | Protect the fullscreen lyrics lane and controls in a short viewport | — |
| [`2d73da06`](https://github.com/starsinc1708/mediadeka/commit/2d73da0691051522a3508406939cd49646fb7fa3) | Present actual lyric source, sync mode and retained refresh state | — |
| [`5147fb43`](https://github.com/starsinc1708/mediadeka/commit/5147fb4328101c5e84ff6893cf4f76c201b74f20) | Keep desktop window actions readable in constrained chrome | — |
| [`5f72f5cd`](https://github.com/starsinc1708/mediadeka/commit/5f72f5cd6d45f988aa724c03714d63521a11b93b) | UI onboarding preserve keyboard recovery through guest and profile choice | — |
| [`a8afe6e7`](https://github.com/starsinc1708/mediadeka/commit/a8afe6e71d41b58f798f9b09e76ffca53edbdff6) | Preserve keyboard order for mini-player controls across layout changes | — |
| [`7041dd42`](https://github.com/starsinc1708/mediadeka/commit/7041dd420f2b746f406f4b6c923aadbb100801f8) | UI-first: choose playback output and expose observed signal in sound settings | — |
| [`5f19f4a1`](https://github.com/starsinc1708/mediadeka/commit/5f19f4a138c84aa130fb616133b56b4e3dde88d4) | Display explicitly tagged TTML translations without altering original timing | — |
| [`d190e8b2`](https://github.com/starsinc1708/mediadeka/commit/d190e8b214a24ed6f809dda2a9a5d8f98b27540a) | Search: preserve the scope, scroll and result focus of each history entry | — |
| [`a7f5042f`](https://github.com/starsinc1708/mediadeka/commit/a7f5042fbcc878a28b550cff658abe60a18dfb62) | UI explain when an in-flight sign-in can be cancelled | — |
| [`263f0a61`](https://github.com/starsinc1708/mediadeka/commit/263f0a610d0dfa7f2ccf036f9a7d3ad11965d7ed) | Finish composing original and translated lyric rows | — |
| [`1622a004`](https://github.com/starsinc1708/mediadeka/commit/1622a004bbc9072fec36021789208f4e48e65a67) | Restore desktop focus after native listening fullscreen exits | — |
| [`7f7afbae`](https://github.com/starsinc1708/mediadeka/commit/7f7afbae53db69e98d9787b01e703af9308c236b) | UI-first: separate EQ draft saving and device assignment | — |
| [`daa4625d`](https://github.com/starsinc1708/mediadeka/commit/daa4625d12ce1d836bea22b625cfefd2f418fc64) | UI Station: show real playback state and enforce available station actions | — |
| [`4fb319c8`](https://github.com/starsinc1708/mediadeka/commit/4fb319c83e24c1cd01857d1683ac2bca93b0c66c) | UI-first: defer selector buffers until the popover is open | — |
| [`cd600127`](https://github.com/starsinc1708/mediadeka/commit/cd6001274dfff905783019c0758a0fb39224a3af) | Performance: reuse library rows while building playback and local-group queues | — |
| [`e9dfea4f`](https://github.com/starsinc1708/mediadeka/commit/e9dfea4fd91c84333977ddb781be2f1cc7b865dc) | GPUI: prepare visible playlist destinations when menu inputs change | — |
| [`6260c560`](https://github.com/starsinc1708/mediadeka/commit/6260c560b02110ada313becc3279887449c23ff5) | Use prepared menu rows from mouse activation and explicit search terms | — |
| [`e8e50726`](https://github.com/starsinc1708/mediadeka/commit/e8e50726cba783ea552d12d6ec1490962e95c1ba) | Performance: reuse prepared deletes inside folder change batches | — |
| [`eec5fb05`](https://github.com/starsinc1708/mediadeka/commit/eec5fb05ae4a3ed2c9c1b117eb169e754f7926cf) | Runtime discard cancelled shared-read progress before restarting followers | — |
| [`a4b307fd`](https://github.com/starsinc1708/mediadeka/commit/a4b307fde78624790aa5cf15e5794e17abe7b642) | Transport release discarded responses before retry waits | — |
| [`604ccc8c`](https://github.com/starsinc1708/mediadeka/commit/604ccc8cc56b57b902db755b29918fbe120d7c0d) | GPUI: share prepared smart-playlist filter results between header and rows | — |
| [`41c7d04d`](https://github.com/starsinc1708/mediadeka/commit/41c7d04d86783b83990a87a09aa59592044082c7) | TIM-79: let keyboard and pointer leave the command palette naturally | [TIM-79](https://linear.app/timofey-argus/issue/TIM-79) |
| [`e1111733`](https://github.com/starsinc1708/mediadeka/commit/e111173353e3c0fc4e2abb8d859c062251cea1b4) | Keep MusicScope shortcut focus on a visible surface | — |
| [`d913d0ec`](https://github.com/starsinc1708/mediadeka/commit/d913d0ecadd8968913878a55c3434f99b37a2c16) | TIM-158: announce read-only EQ points as nonadjustable | [TIM-158](https://linear.app/timofey-argus/issue/TIM-158) |
| [`d798baaa`](https://github.com/starsinc1708/mediadeka/commit/d798baaa45c635bceabe720c2028154461260852) | TIM-158: keep EQ accessibility contract as its own paragraph | [TIM-158](https://linear.app/timofey-argus/issue/TIM-158) |
| [`00649f05`](https://github.com/starsinc1708/mediadeka/commit/00649f0577d917a0d9ca012d0121a124e8b67579) | Keep pending mixes isolated to the selected music scope | — |
| [`5b4e6ee3`](https://github.com/starsinc1708/mediadeka/commit/5b4e6ee3f1321e646208c81b56d2ebf2bdefb505) | TIM-71 distinguish stale ListenBrainz snapshots from successful refresh | [TIM-71](https://linear.app/timofey-argus/issue/TIM-71) |
| [`b8b7e77a`](https://github.com/starsinc1708/mediadeka/commit/b8b7e77a770c6c62960e0d68e86d1f8f46793319) | Name the toolbar address input for its active mode | — |
| [`b634457d`](https://github.com/starsinc1708/mediadeka/commit/b634457db4399b62285277a28bccfa1b5e53c7df) | TIM-106 Align appearance settings tab order with the visual layout | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`d04192ae`](https://github.com/starsinc1708/mediadeka/commit/d04192ae7bd63f72a3dd2a1e4630503664e733a3) | TIM-106 Explain why dispersion is unavailable in appearance settings | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`ad0c1dd7`](https://github.com/starsinc1708/mediadeka/commit/ad0c1dd7a421a2939d8b7c0c48612af19544f0c1) | Keep the palette selection visible as results arrive | — |
| [`b6998b02`](https://github.com/starsinc1708/mediadeka/commit/b6998b02842b466b73892785ed1556bc48782bed) | TIM-158 explain invalid drafts on the accessible EQ graph | [TIM-158](https://linear.app/timofey-argus/issue/TIM-158) |
| [`994af916`](https://github.com/starsinc1708/mediadeka/commit/994af91610a751ec7b27020041deac40a079bc14) | Keep ListenBrainz history scoped to its displayed account | — |
| [`07586ab1`](https://github.com/starsinc1708/mediadeka/commit/07586ab18eacccd2dd119cc518ea8c0bbd46a247) | TIM-106 Clear draft and validation when exact appearance input is disabled | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`a072807b`](https://github.com/starsinc1708/mediadeka/commit/a072807b3d1809657032273ef1b979af839ef8a8) | Preserve the current palette on a repeated Ctrl+K | — |
| [`d8bfef93`](https://github.com/starsinc1708/mediadeka/commit/d8bfef93c11b403ff1bd7e14c0ea9ea6f1887ec2) | TIM-79 Reset palette scroll on a new search context | [TIM-79](https://linear.app/timofey-argus/issue/TIM-79) |
| [`96ef335a`](https://github.com/starsinc1708/mediadeka/commit/96ef335a2c589b3eb25c089211521d9f7dcaac19) | TIM-106 Match the shader gallery accessible name to its visible action | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`01e5b2ab`](https://github.com/starsinc1708/mediadeka/commit/01e5b2abe6daab924cf3bb8d001defc3fafcc4cf) | TIM-71 Keep read failures next to the ListenBrainz history controls | [TIM-71](https://linear.app/timofey-argus/issue/TIM-71) |
| [`67ceca0e`](https://github.com/starsinc1708/mediadeka/commit/67ceca0e2e2c062086858e3c0b0294c68ad0a031) | TIM-79 Announce palette result group and source on keyboard selection | [TIM-79](https://linear.app/timofey-argus/issue/TIM-79) |
| [`062d4fd2`](https://github.com/starsinc1708/mediadeka/commit/062d4fd228b6038c9013d462bd338a11272dd523) | TIM-68 Keep connection notices out of space keyboard typeahead | [TIM-68](https://linear.app/timofey-argus/issue/TIM-68) |
| [`78a66569`](https://github.com/starsinc1708/mediadeka/commit/78a66569223ebe62fbaacea9fbe6544ddfb284f7) | TIM-106 Do not expose actions on disabled visual editor controls | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`4484921f`](https://github.com/starsinc1708/mediadeka/commit/4484921f0a0cf0be54f1949c1e6a66eef941d1e7) | TIM-71 Show history loading beside the ListenBrainz read action | [TIM-71](https://linear.app/timofey-argus/issue/TIM-71) |
| [`c80e77e3`](https://github.com/starsinc1708/mediadeka/commit/c80e77e3770bfecc3b0fec280a638d8bef3b6861) | TIM-79 Leave pasted addresses out of the saved-catalog palette search | [TIM-79](https://linear.app/timofey-argus/issue/TIM-79) |
| [`1ac5b568`](https://github.com/starsinc1708/mediadeka/commit/1ac5b56838cf2c157e6418300441e0ec0acc3d8c) | TIM-68 Keep MusicScope behind the active Soloist dialog | [TIM-68](https://linear.app/timofey-argus/issue/TIM-68) |
| [`ee30d9d6`](https://github.com/starsinc1708/mediadeka/commit/ee30d9d61c8421e9b860aefc9fabb00bc9828dae) | TIM-106 Make appearance palette and track layout inert behind dialogs | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`e96f409c`](https://github.com/starsinc1708/mediadeka/commit/e96f409caa319c48370cc725d04b24441b195461) | Disambiguate namesake MusicScope profiles in the selector | — |
| [`866a7855`](https://github.com/starsinc1708/mediadeka/commit/866a78555329da493172b464fd7828e1d3cea672) | TIM-158 Keep renamed EQ drafts separate from output assignments | [TIM-158](https://linear.app/timofey-argus/issue/TIM-158) |
| [`dada850e`](https://github.com/starsinc1708/mediadeka/commit/dada850e4e4675726fed43e118301098f52d922c) | Announce ListenBrainz history loading and outcomes in one live status | — |
| [`96b517c8`](https://github.com/starsinc1708/mediadeka/commit/96b517c8f30973ef4f68478420753277a6a1421a) | TIM-106: keep appearance actions in place when confirming preset copy | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`0d84421f`](https://github.com/starsinc1708/mediadeka/commit/0d84421f0c62d29fae07bbe3751e73989ad605c1) | TIM-158 Preserve the draft name when importing EQ settings | [TIM-158](https://linear.app/timofey-argus/issue/TIM-158) |
| [`ab467e02`](https://github.com/starsinc1708/mediadeka/commit/ab467e028ba377c35f1fb870e772876e6036ce7e) | Keep MusicScope focus on the rail after confirming a source | — |
| [`b09ae633`](https://github.com/starsinc1708/mediadeka/commit/b09ae63305cb16d6f77f6a402f086e5ab6fa3b26) | Deduplicate saved and catalogue Yandex tracks within the same profile | — |
| [`00b1d3bd`](https://github.com/starsinc1708/mediadeka/commit/00b1d3bdc903a8c682f78aad9a29f6276757833d) | Show Home refresh status when retrying a failed first feed | — |
| [`9a69cb18`](https://github.com/starsinc1708/mediadeka/commit/9a69cb18b1f1c74174e30a7da15b4deeddc15b6a) | TIM-106: keep visual preset confirmation scoped to the copied settings | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`28c410fb`](https://github.com/starsinc1708/mediadeka/commit/28c410fb74a8481a2793f3a48ed9fa21235417b0) | Keep ListenBrainz preview timestamps aligned with long titles | — |
| [`543eb7dc`](https://github.com/starsinc1708/mediadeka/commit/543eb7dc12f960e61642a432c8a81b9adf6b9fac) | Reveal the active row in the MusicScope menu | — |
| [`6f908050`](https://github.com/starsinc1708/mediadeka/commit/6f90805090772f0bc6a704db30420244d14bb078) | TIM-158 Discard EQ file import results after a draft edit | [TIM-158](https://linear.app/timofey-argus/issue/TIM-158) |
| [`e5fa4719`](https://github.com/starsinc1708/mediadeka/commit/e5fa4719c9fc20019f614a61034d63a08bee81f1) | TIM-106: clear corrected visual percentage errors before submit | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`157a06f2`](https://github.com/starsinc1708/mediadeka/commit/157a06f2ad7586bb2a9a3f44440980378a3f19a3) | Report active profile retries in the MusicScope menu | — |
| [`e3cfb283`](https://github.com/starsinc1708/mediadeka/commit/e3cfb283f7e4a9117a80530a08c22f0ce25b1855) | Reject malformed nonempty ListenBrainz history snapshots | — |
| [`11009ce9`](https://github.com/starsinc1708/mediadeka/commit/11009ce955c992ac09f345b120aab583603bfee9) | TIM-158 Reveal the EQ graph on keyboard focus | [TIM-158](https://linear.app/timofey-argus/issue/TIM-158) |
| [`c906b18d`](https://github.com/starsinc1708/mediadeka/commit/c906b18df0bb0ae017b8e779d17862ed906ad083) | TIM-106: explain visual audio status when optics are suspended | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`ff413d4c`](https://github.com/starsinc1708/mediadeka/commit/ff413d4ca07f5ebc66becea99895305df528330f) | Preserve the journal filter when opening all history from Home | — |
| [`10960c5c`](https://github.com/starsinc1708/mediadeka/commit/10960c5cfbfab3ee87b35e4fd752764a91627b2b) | Keep ListenBrainz history reads active when sending is disabled | — |
| [`139c00a7`](https://github.com/starsinc1708/mediadeka/commit/139c00a70631ca6533b02360d7598e4f9406a399) | TIM-106: explain reduced motion in the appearance preview | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
| [`671b2daf`](https://github.com/starsinc1708/mediadeka/commit/671b2daf6ed4da111a04402171ecb05f66905f3e) | TIM-158 Announce the device and preset in EQ assignment actions | [TIM-158](https://linear.app/timofey-argus/issue/TIM-158) |
| [`0cc26e5e`](https://github.com/starsinc1708/mediadeka/commit/0cc26e5ed24770480683a96f7d0c8972a047a6a2) | Keep ListenBrainz history blocked while read revocation is pending | — |
| [`45b75071`](https://github.com/starsinc1708/mediadeka/commit/45b75071392aed3a5690cf6146fe1745c1797a9c) | TIM-106: resume pending appearance saves without reporting success | [TIM-106](https://linear.app/timofey-argus/issue/TIM-106) |
