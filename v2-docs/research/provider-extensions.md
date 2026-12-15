---
id: research.provider-extensions
status: proposed
type: research
sources:
  - app2/Cargo.toml
  - app2/src/providers.rs
  - app2/src/providers/catalog.rs
  - app2/src/providers/streams.rs
  - app2/src/providers/transport.rs
  - app2/src/providers/transport/budget.rs
  - app2/src/model/provider.rs
  - app2/src/music/independent/source.rs
  - app2/src/acquisition/sources/search.rs
  - app2/src/acquisition/sources/endpoints.rs
  - app2/src/acquisition/sources/network/torznab.rs
  - app2/src/storage/vault.rs
  - app2/src/state/recovery.rs
  - app2/xtask/src/architecture.rs
depends_on:
  - integrations.provider-contract
  - integrations.authentication
  - integrations.http-transport
  - security.credentials
  - architecture.module-boundaries
related:
  - research.musicscope-composition
  - research.recording-recognition
  - quality.license-audit
  - persistence.database
---

# TIM-111: безопасная архитектура расширений провайдеров

## Вопрос и критерии

Нужно расширять список источников Mediadeka, не превращая приложение в
доверенную среду для произвольного кода. Сейчас провайдер — вариант
закрытого `ProviderId` и часть основного crate. Сторонний плагин должен
получать только явно разрешённые возможности, не видеть чужие credentials и
не иметь прямого доступа к SQLite, UI и файловой системе.

Критерии:

- изоляция кода расширения от процесса приложения;
- capability-модель: сеть, профиль, запись, файлы — только по манифесту;
- credentials не попадают в плагин;
- падение/зависание плагина не ломает остальные источники;
- подпись, версия API и отзыв;
- Windows, Linux, macOS;
- техническая совместимость с продуктом; вопросы прав —
  `OWNER_REVIEW_REQUIRED`.

## Что уже есть и что мешает

| Факт | Путь |
| --- | --- |
| `ProviderId` — закрытый enum из шести вариантов | `app2/src/model/provider.rs` |
| `ProviderId::ALL` используется в UI, storage, telemetry, бюджетах, artwork, playback | `app2/src/ui/welcome.rs`, `app2/src/storage.rs`, `app2/src/telemetry.rs`, `app2/src/providers/transport/budget.rs` |
| Диспетчеризация — `match (provider, credentials)` в каталоге и потоках | `app2/src/providers/catalog.rs`, `app2/src/providers/streams.rs` |
| Провайдер не может импортировать `music`, `ui`, `visual`; allowlist: `localization`, `model`, `profile`, `telemetry` | `app2/xtask/src/architecture.rs`, `v2-docs/architecture/module-boundaries.md` |
| Credentials — типизированный enum, включая токены и cookies | `app2/src/providers.rs` |
| Vault хранит credentials отдельно от SQLite | `app2/src/storage/vault.rs` |
| HTTP-бюджеты, `Retry-After`, отмена и таймауты уже централизованы | `app2/src/providers/transport.rs`, `app2/src/providers/transport/budget.rs` |
| В коде нет загрузчика плагинов, WASM, dylib или sandbox | поиск по `app2/src` |

Добавление нового встроенного провайдера затрагивает не только адаптер, но и
`ProviderId`, `Credentials`, `ProviderId::ALL`, `provider_index`, UI входа,
настройки, бюджеты, artwork, telemetry и тесты. Это приемлемо для
первопартийных источников, но не масштабируется на сторонние расширения.

## Матрица вариантов

| Вариант | Изоляция | Язык плагина | Полный провайдер | Credentials | Заявленная лицензия | Стоимость | Риск | Техническое решение |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Static adapter contract (сейчас) | нет, но код доверенный | Rust | да | в процессе | MIT | низкая | высокое доверие к коду | **оставить для first-party** |
| Flacora-style manifest + CLI | нет кода в процессе; отдельный executable | манифест + CLI | частично: поиск/загрузка/метаданные | может получить доступ к файлам/сети | заявлено GPL-3.0/MIT; права — `OWNER_REVIEW_REQUIRED` | средняя | произвольный executable, нет sandbox | **NO-GO как security model** |
| Declarative HTTP connector | нет кода; только шаблон запросов | JSON/YAML | частично: каталог/поиск, без сложной авторизации | host | MIT | низкая | ограниченная выразительность | **пилот для OpenSubsonic-совместимых** |
| WASM-плагин (Extism/Wasmtime) | да, sandbox + host functions | Rust/Go/JS/Python PDK | ограниченно: метаданные, lyrics, scrobbler, read-only каталог | host proxy, не в плагин | Extism BSD-3, Wasmtime Apache-2.0 | средняя | host API — новая attack surface | **GO только при 2+ use cases** |
| Out-of-process sidecar | да, отдельный процесс; нужен OS sandbox | любой | да, включая streaming и OAuth | pipe/env, лучше host proxy | зависит от sidecar | высокая | упаковка, lifecycle, IPC, сеть в обход | **условный GO для full provider** |
| Native dylib (`libloading`) | нет | C ABI | да | в процессе | зависит | низкая | ABI, краш, произвольный код | **NO-GO** |
| Встроенный скрипт (Lua/Rhai/JS) | зависит от runtime | скрипт | нет | в процессе | разная | средняя | sandbox сложнее, чем кажется | **NO-GO для provider** |

## Gate: два конкретных use case

Порог не означает «записаны два пожелания». Нужны два независимых,
конкретных источника, для каждого из которых необходимость подключаемого
исполняемого расширения подтверждена сценарием пользователя и проверкой
имеющегося контракта. Текущие два кандидата проверены по исходникам:

| Сценарий | Что уже делает приложение | Вывод для динамических расширений |
| --- | --- | --- |
| Гостевой поиск артистов и релизов, TIM-192 | Независимый `CatalogSource` диспетчеризует `search/detail` для MusicBrainz, iTunes, Deezer и Discogs отдельно от `ProviderId`; карты и поиск не требуют новой потоковой интеграции. Конкретный источник может быть недоступен без настройки. | Новый каталог метаданных расширяет встроенную ветку `CatalogSource`. Внешний исполняемый плагин не обоснован. |
| Подключение пользовательского источника разрешённых оригиналов, TIM-185/186 | Встроенная конфигурация принимает ограниченное число HTTPS endpoint для снимков и Torznab по профилю. Поиск Torznab использует повторную проверку регистрации, а найденная строка сама по себе не даёт разрешения на получение. Для совместимого домашнего сервера уже есть встроенный адаптер OpenSubsonic. | Новый экземпляр совместимого сервера добавляется как данные конфигурации, не как код. Новый протокол сначала оценивается как first-party адаптер. |

Ни один из этих сценариев не доказывает необходимость исполняемой платформы.
Сценарий «любой новый источник» не заменяет конкретного кандидата; расширение
метаданных не обосновывает полномочия полного провайдера. Scrobbling не считать
read-only: он записывает данные во внешний сервис.

## Срез архитектурного решения TIM-111

**Технический NO-GO для загрузки стороннего кода сейчас.** Оставить статические
провайдеры и типизированные, ограниченные конфигурации поддерживаемых
протоколов. Направление не требует нового runtime, маркетплейса, версии
распространения или изменения `ProviderId`. От Flacora переиспользуем только
идею явных контрактов и жизненного цикла; ни манифест, ни отдельный процесс
сами по себе не дают изоляции. Рекомендация пересматривается только после
двух описанных выше кандидатов, причём оба должны помещаться в одну
проверяемую границу полномочий. Для первого пилота допустимы только
публичные метаданные/тексты без записи и пользовательских секретов;
стриминг, управление аккаунтом и scrobbling остаются отдельными задачами.

До любого пилота зафиксировать в отдельном ADR и принять независимым ревью:

- версию API/DTO и режим отказа для неизвестных версий и полномочий;
  подпись и закреплённый хеш идентифицируют конкретного издателя/сборку,
  но не предоставляют разрешений;
- сохранение отдельно одобренных операций и профильной области; новые
  полномочия или другой издатель требуют нового согласия, отзыв прекращает
  будущие вызовы, отказ одного источника не прерывает работу остальных;
- модель угроз для ограниченного host API, ввода/вывода и ресурсов;
  запрет прямых файловых, сетевых и профильных полномочий для первого
  пилота, пределы времени/памяти, отмену и очищаемый журнал без данных
  источника;
- происхождение pinned runtime и артефакта, воспроизводимую сборку,
  обновление/откат/отзыв, уведомления и отдельное решение владельца об
  условиях распространения (`OWNER_REVIEW_REQUIRED`); размеры, старт,
  Windows/Linux/macOS packaging и подпись пакетов проверяются на
  фактических пакетах, не по сборке отдельного компонента.

В этой сверке изучены только исходники и уже сохранённые материалы TIM-35.
Новые runtime, PoC, загрузка, запуск стороннего кода и платформенная
приёмка не выполнялись. Текущие границы приняты в
[ADR-024](../decisions/ADR-024-provider-extension-boundaries.md).
Проект исполняемого модуля ниже остаётся вариантом для отдельного решения.

## Flacora как источник требований

В [контракте провайдеров](../integrations/provider-contract.md#разбор-flacora-v104)
уже разобрана модель Flacora v1.0.4: манифест CLI-расширения раздельно
описывает загрузчик, поиск ссылок, тексты и метаданные, указывает хосты,
исполняемый файл платформы и операции. Пользовательский трек передаётся в
очередь ссылкой; события процесса сообщают метаданные, качество, прогресс и
сохранённые файлы; очередь ограничена 1–4 активными задачами; отмена
завершает дерево процессов; временный каталог проверяется на принадлежность;
история хранит площадку, расширение, ссылку и качество.

Это полезный **формат требований** к sidecar-расширению: manifest, события,
очередь, отмена, пути, история. Это не security model: отдельный executable
получает доступ к сети/файлам и не становится безопасным от того, что
описан манифестом. Для TIM-111 Flacora — аргумент за sidecar + manifest,
но не за загрузку произвольного кода в процесс. Заявленная лицензия Flacora
v1.0.4 требует проверки: в `LICENSE` указана GPL-3.0, в `Cargo.toml` — MIT.
Код не используется и не копируется до решения владельца
(`OWNER_REVIEW_REQUIRED`).

## Reference-реализации

### Navidrome plugin system

Navidrome (GPL-3.0, HEAD `492172c13ee2723fdc37a06844f9270391a4283a`)
запускает `.ndp`-пакеты (zip с `manifest.json` и `plugin.wasm`) через Extism
Go SDK `1.7.1` и wazero `1.12.0`. Это ближайший к задаче пример:

- манифест объявляет `permissions` (http, storage, library, users, cache,
  scheduler, websocket, subsonicapi и др.);
- host functions регистрируются таблицей `hostServices`; каждая проверяет
  permission;
- HTTP-доступ ограничен `requiredHosts`; с версии 0.64 проверяется IP при
  dial, а не только имя: приватные/loopback/link-local адреса запрещены без
  явного IP/CIDR или `"*"` (`plugins/host_netguard.go`);
- library filesystem монтируется только при permission; storage — отдельный
  каталог плагина;
- плагин не получает пароли/email пользователей; users permission требует
  явного выбора пользователей;
- кэш компиляции WASM ограничен (`CacheSize`);
- падение загрузки плагина не останавливает сервер.

Код Navidrome не копируется; модель permissions + host functions + netguard +
per-plugin storage проверена реальным проектом и может быть воспроизведена
независимо. Правовой статус заимствования — `OWNER_REVIEW_REQUIRED`.

### Music Assistant

Music Assistant (Apache-2.0, HEAD
`c7e362a3635dcb84a9248b6bc16f314061593c16`) расширяется Python-провайдерами
в процессе сервера. Это удобно для first-party и вкладов сообщества, но не
является sandbox-моделью: провайдер — доверенный код. Для TIM-111 это
контрпример: in-process extensibility экономит силы, но не подходит для
недоверенных плагинов.

### Extism / Wasmtime

- Extism `1.41.0` — BSD-3-Clause, Rust SDK и PDK; host functions, manifest,
  memory limits; удобен для быстрого PoC.
- Wasmtime `51.0.1` — Apache-2.0 WITH LLVM-exception; `Config` поддерживает
  `consume_fuel`, `epoch_interruption`, memory limits, async; больше контроля,
  но больше кода host.
- WASM не даёт сеть и файлы сам по себе: всё, что нужно плагину, проходит
  через host functions. Это одновременно защита и цена: нужно спроектировать
  API, которое не превращается в «дай мне токен и сокет».

## Архитектурное решение

### Уровни расширяемости

1. **Tier 0 — встроенные провайдеры.** Текущий закрытый enum. Доверенный
   код, полный доступ к контрактам, проходит обычное ревью.
2. **Tier 1 — декларативный connector.** Манифест с хостами, путями,
   отображением JSON → `MusicPage`/`StreamOffer`; без произвольного кода.
   Подходит для OpenSubsonic/Jellyfin-совместимых и простых HTTP-каталогов.
   Не подходит для OAuth-танцев, подписи запросов и нестандартных форматов.
3. **Tier 2 — WASM-плагин.** Песочница для metadata/lyrics/scrobbler и
   read-only каталога. Рекомендуемый первый шаг для сторонних расширений.
4. **Tier 3 — sidecar.** Полный провайдер в отдельном процессе с OS sandbox:
   AppContainer/Job Object на Windows, seccomp/landlock на Linux,
   sandbox-exec/App Sandbox на macOS. Только если продукту действительно нужны
   сторонние streaming-провайдеры.
5. **Native dylib не рассматривается.** Нет изоляции, нестабильный ABI,
   невозможно безопасно отозвать.

### Контракт плагина (proposed)

```rust
pub(crate) struct PluginManifest {
    pub id: String,                 // reverse-dns, стабильный
    pub name: String,
    pub version: String,            // semver, проверяется host
    pub api_version: u16,
    pub capabilities: Vec<PluginCapability>,
    pub permissions: PluginPermissions,
    pub min_host_version: String,
}

pub(crate) enum PluginCapability {
    Metadata,
    Lyrics,
    Scrobbler,
    CatalogRead,
    StreamResolve,
}

pub(crate) struct PluginPermissions {
    pub http_hosts: Vec<HostRule>,      // host, optional CIDR, methods
    pub profile_ids: Vec<String>,       // пусто = ни один
    pub read_library: bool,
    pub write_playlist: bool,
    pub storage_bytes: u64,
}
```

Правила:

- `api_version` несовместим — плагин не загружается, а не «пытается».
- `permissions` показываются пользователю при установке и при каждом
  расширении; новая версия с новыми permissions требует повторного согласия.
- Плагин подписан Ed25519; проверяются manifest+wasm, SHA-256, trust store.
  Автообновление без участия пользователя запрещено.
- Плагин не получает `Credentials`, `Store`, `ProviderId` и URL vault.
  Вместо этого — opaque `CredentialHandle` и host function, которая
  выполняет запрос от имени профиля.
- Profiles изолированы: handle привязан к `(plugin_id, provider, profile_id)`;
  plugin не может запросить другой профиль.
- Все ответы плагина валидируются как untrusted DTO: длины, ID, URL scheme,
  MIME, duration, размер тела; ошибка — `InvalidResponse`, не паника.
- Host functions: `http_request`, `kv_get/set`, `log`, `now`, `cancel_flag`,
  `emit_page`, `emit_stream`. Нет `open`, `exec`, `sql`, `ui`, `spawn`.
- HTTP: только HTTPS, allowlist хостов, повторная проверка после редиректа,
  запрет private/loopback без явного разрешения, лимит тела, таймаут,
  отмена, общий бюджет провайдера.
- Ресурсы: fuel/epoch timeout, memory limit, максимум один вызов на плагин,
  лимит ответа, запрет рекурсивных вызовов host functions.
- Падение/таймаут: плагин помечается `Faulted`, источник скрывается, остальные
  работают. Повторный запуск только вручную после проверки доверия и прав.
- Логи: без токенов, cookies, тел ответов и путей; plugin_id и код ошибки.

### Credentials и OAuth

OAuth и refresh выполняет host. Плагин получает только результат запроса
или короткоживущий handle. Это не даёт плагину украсть refresh token, но
оставляет риск: вредоносный плагин может делать запросы от имени
пользователя в разрешённые хосты. Поэтому:

- permissions `http_hosts` обязательны и видны;
- запись (like/playlist) — отдельное permission;
- для read-only плагинов write запрещён по умолчанию;
- пользователь может отозвать плагин и все его handles одной операцией;
- аудит: кто, когда, какой профиль, какой хост, без тел.

### Streaming

Плагин не должен получать аудио в своё адресное пространство и не должен
подписывать URL секретами, которые ему не принадлежат. Для `StreamResolve`
плагин возвращает URL/заголовки, host проверяет схему, хост, размер,
редиректы и передаёт плееру; для DRM/лицензированных источников плагин не
может обойти ограничения площадки. Если нужен полноценный streaming-
провайдер, это Tier 3 sidecar, а не WASM.

## Ограничения и угрозы

- WASM не защищает от side-channel, логических ошибок, SSRF через host
  proxy, resource exhaustion и вредоносных метаданных. Host functions — это
  новый API-контур, который нужно ревьюить как сетевой.
- Плагин может вернуть URL на `file://`, `http://localhost` или внутренний
  IP; host обязан проверять схему, DNS и IP после каждого редиректа.
- Плагин может вернуть огромный JSON/строку; лимиты обязательны.
- Подпись не спасает от скомпрометированного издателя; trust store и отзыв
  нужны, но не заменяют permission-модель.
- WASM-модуль может быть скомпилирован с багом/уязвимостью runtime; версия
  runtime должна обновляться, как libmpv/FFmpeg.
- Кросс-платформенная сборка: Wasmtime добавляет native code и увеличивает
  бинарь; на Android/iOS политика загрузки кода может запрещать JIT/WASM —
  для Android это отдельное решение, не автоматически.
- Полный провайдер через WASM потребует десятков host functions; это
  превращает sandbox в мини-ОС и увеличивает риск. Поэтому full provider —
  sidecar/встроенный, а не WASM.
- Лицензии плагинов не контролируются; marketplace должен требовать
  SPDX-идентификатор и LICENSE, но ответственность остаётся у пользователя.

## Заявленные лицензии

Заявленные лицензии — непроверенные upstream-факты. Правовой статус —
`OWNER_REVIEW_REQUIRED`; таблица фиксирует техническое использование, а не
юридическую совместимость.

| Компонент | Заявленная лицензия | Техническое использование | Вопрос владельцу |
| --- | --- | --- | --- |
| Extism | BSD-3-Clause | PoC read-only WASM | Подтвердить условия и уведомления |
| Wasmtime | Apache-2.0 WITH LLVM-exception | production host после аудита | Подтвердить NOTICE и условия |
| Navidrome | GPL-3.0 | reference only; код не копируется | Допустимо ли использование как reference |
| Music Assistant | Apache-2.0 | reference/идеи; in-process не копируется | Подтвердить условия |
| Плагины сообщества | разные | manifest + LICENSE + trust; не контролируются | Определить политику допуска плагинов |

Добавление Wasmtime — значимая зависимость; по директиве нужен ADR и запись
в `quality/license-audit.md` до реализации. Заявленная лицензия не становится
подтверждённой без решения владельца.

## Оценка ресурсов

| Работа | Оценка |
| --- | --- |
| WASM host: manifest, permissions, fuel/epoch, memory, cancellation | 3–5 недель |
| Host HTTP proxy, SSRF guard, бюджеты, credentials handles | 2–3 недели |
| Подпись, trust store, установка/отзыв, UI permissions | 2 недели |
| DTO-валидация, тесты, документация, packaging | 2 недели |
| Итого read-only PoC | 6–8 недель |
| Полный provider sidecar + OS sandbox | 8–12 недель |
| Бинарный размер | +10–20 МБ (оценка, не измерено) |
| Память на плагин | 5–20 МБ (оценка, не измерено) |
| Время загрузки | кэш компиляции WASM обязателен; без него старт заметно медленнее |

Оценки — инженерные; сборка Wasmtime/Extism и замер размера не выполнялись.

## Технические Go / No-Go и права

Решения ниже — технические и архитектурные. Заявленные лицензии и права на
использование не подтверждены; для них действует `OWNER_REVIEW_REQUIRED`.

- **NO-GO сейчас:** строить общую платформу плагинов. Два разобранных
  сценария переиспользуют текущие контракты; двух независимых требований
  именно к исполняемому расширению не найдено.
- **GO:** оставить static adapter contract для first-party провайдеров;
  улучшить его документацию, версионирование DTO и тесты, не добавляя
  загрузчик кода.
- **Условно после прохождения порога и отдельного ADR:** узкий read-only
  WASM PoC для публичных metadata/lyrics, с явными ограничениями и подписью;
  scrobbling не входит в этот профиль полномочий.
- **GO после PoC:** декларативный connector для OpenSubsonic/Jellyfin-
  совместимых источников, если он закрывает сценарий без кода.
- **Условный GO:** sidecar для full provider, только с OS sandbox и
  отдельным threat model; не в текущей волне.
- **NO-GO:** native dylib; Flacora-style произвольный executable как
  security model; in-process JS/Lua-плагины с полным доступом; WASM-плагин
  с raw credentials; автоматическая загрузка/обновление плагинов; полный
  streaming-провайдер через WASM; копирование кода Navidrome без решения
  владельца.

## Критерии приёмки PoC

1. Плагин без permission не открывает сеть, файл и БД; попытка возвращает
   типизированную ошибку.
2. Плагин с `http_hosts = ["api.example.com"]` не может достучаться до
   `127.0.0.1`, `169.254.169.254`, `file://` и приватного IP после редиректа.
3. Плагин не получает токен: в памяти host есть handle, в WASM — только
   opaque ID; дамп памяти плагина не содержит refresh token.
4. Зависание/паника плагина не мешает встроенным провайдерам; повторный
   запуск возможен только вручную.
5. Новая версия с дополнительным permission не включается без согласия.
6. Подпись/хеш не совпали — плагин не загружается.
7. `cargo xtask quality --architecture` не пропускает импорт `music/ui` из
   plugin host; host не получает права `providers` на UI.

## Открытые вопросы / NOT VERIFIED

- Нужен ли продукту full third-party provider или достаточно metadata/
  lyrics; ответа Linear нет.
- Wasmtime/Extism на всех целевых платформах, включая Android, не собран и
  не измерен.
- Влияние Wasmtime на размер/время сборки и на macOS notarization не
  проверено.
- Модель допуска плагинов и ответственность за них — `OWNER_REVIEW_REQUIRED`;
  агент не выносит юридический вывод.
- Совместимость с GPUI/executor-моделью: host functions не должны блокировать
  foreground; конкретная интеграция не спроектирована.
- Реальная стоимость поддержки plugin API (версии, миграции) не измерена.

## Передача LEAD

1. Решить, что входит в TIM-111: только first-party расширяемость или
   сторонние плагины. Это разные по риску задачи.
2. При сторонних плагинах — ADR на sandbox, permissions, credentials и
   подпись; без ADR код не начинать.
3. Первый PoC — read-only metadata/lyrics, не full provider.
4. Обновить `quality/license-audit.md` (Wasmtime/Extism) и
   `architecture/module-boundaries.md` (новый plugin host) до реализации.
5. Не менять `ProviderId` на строковый ключ без отдельного ADR: это затронет
   маршруты, кэш, storage и UI.

## Источники

- [Navidrome plugins README](https://github.com/navidrome/navidrome/blob/master/plugins/README.md)
- [Navidrome netguard](https://github.com/navidrome/navidrome/blob/master/plugins/host_netguard.go)
- [Navidrome go.mod](https://github.com/navidrome/navidrome/blob/master/go.mod)
- [Navidrome plugin docs](https://www.navidrome.org/docs/usage/features/plugins/)
- [Music Assistant server](https://github.com/music-assistant/server)
- [Extism](https://github.com/extism/extism) ·
  [Host functions](https://extism.org/docs/concepts/host-functions/)
- [Wasmtime](https://github.com/bytecodealliance/wasmtime) ·
  [Config](https://docs.wasmtime.dev/api/wasmtime/struct.Config.html)
- [Провайдеры MusicScope](../media/musicscope-providers.md)
- [Контракт провайдеров](../integrations/provider-contract.md)
