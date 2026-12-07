---
id: quality.beta-release-readiness
status: active
type: audit
sources:
  - v2-docs/USER-ACTIONS.md
  - v2-docs/quality/license-audit.md
  - v2-docs/quality/ci-wave.md
  - v2-docs/quality/testing-strategy.md
  - v2-docs/integrations/release-updates.md
  - scripts/Build-Release.ps1
  - scripts/Check-Desktop-Release.sh
depends_on:
  - quality.quality-gates
  - quality.ci-wave
  - quality.license-audit
  - quality.testing-strategy
  - quality.user-actions
  - integrations.release-updates
used_by:
  - quality.external-acceptance
related:
  - quality.external-acceptance
  - quality.visual-matrix
  - quality.performance-baseline
---

# Готовность пользовательского Beta

Аудит TIM-52 на 2026-12-07. База — `main` `eb3cfe4f`; проверяемая
интеграционная ветка — `wave/integration-2026-12-07` `038f580e`. Рабочее
дерево аудита — `task/TIM-52-beta-release-audit` в отдельном worktree.
Аудит не публикует релиз, не меняет CI и не снимает внешние критерии.

## Решение о границах Beta

Предлагается считать Beta настольным релизом Windows x64, Ubuntu 24.04 x64 и
macOS 15 arm64. Обязательное ядро — запуск, локальная медиатека, поиск,
очередь, история, настройки, миграции профиля и работа с источниками, которые
подтверждены без платной подписки. Внешние интеграции с закрытым доступом,
платным членством, конкретным оборудованием или партнёрским соглашением
остаются в Beta явно помеченными как экспериментальные либо переносятся на
после Beta. Решение утверждает LEAD до сборки релиз-кандидата; отдельные
интеграции не блокируют независимые функции.

Текущее состояние не позволяет объявить Beta без исправлений ниже:
лицензионная упаковка пакетов не закрыта, а Spotify в Development Mode
требует allowlist.

## Утверждённые решения владельца (2026-12-07)

Владелец утвердил границы Beta. Решения не отменяют обязательные дефекты
упаковки и не ослабляют критерии R1–R13.

| Вопрос | Решение |
| --- | --- |
| Основной продукт | Настольное приложение Mediadeka |
| Платформы | Windows x64, Linux x64, macOS arm64 после подтверждения пакетов |
| Spotify | Экспериментальная интеграция с ограниченным доступом; не входит в обязательное ядро |
| Apple Music, TIDAL, Deezer | После Beta |
| Last.fm | Индивидуальное подключение пользователя сохраняется |
| ListenBrainz | Необязательная интеграция |
| DLNA и Cast | Экспериментальные функции; Cast вне desktop-пакета |
| Обновление приложения | Ручная установка и проверка SHA-256 на первом Beta |
| Платные сервисы | Новые платные интеграции и подписки не подключаются без отдельного согласования |
| libmpv/FFmpeg | Обязательный аудит лицензий и исправление упаковки до релиз-кандидата |
| Visual C++ Runtime | Исправить требование установки и проверить чистую Windows |
| Защита `main` | Включена 2026-12-07: обязательный PR, strict-checks, запрет force push, удаления и bypass |

Следствие для R8: ручная установка без автоматического запуска установщика
достаточна для первого Beta при честно указанных ограничениях. Если приложение
начнёт запускать установщик, подпись и аттестация возвращаются в обязательные
критерии. Следствие для R9: необязательные платные интеграции не блокируют
выпуск, но не должны выглядеть полностью поддержанными в release notes.

Подтверждённые блокеры упаковки ведутся отдельными карточками и связаны с
TIM-66. Они не останавливают разработку независимых продуктовых функций.

## Матрица обязательных критериев

| ID | Критерий | Класс | Состояние | Доказательство или действие | Владелец |
| --- | --- | --- | --- | --- | --- |
| R1 | Зафиксированы версия, тег, объём релиза и release notes | Обязательный | NOT VERIFIED | TIM-66; заметки и известные ограничения ещё не собраны для кандидата | Release Coordinator |
| R2 | Пакет собран из чистого коммита, есть `build-info.json` и SHA-256 | Обязательный | PARTIAL | `v0.2.1-preview`: `build-info.json` содержит `6d14c070`, версию `0.2.1`, feature `embedded-dxbc`; SHA-256 совпал с `SHA256SUMS.txt`. Для нового кандидата прогон повторить | Release Coordinator |
| R3 | Обязательные проверки CI зелёные на проверяемом дереве | Обязательный | PARTIAL | На `eb3cfe4f` checks `check`, `linux-x64`, `macos-arm64` — `success`. Кандидат волны ещё не собран | CI-владелец |
| R4 | Серверная защита `main` включена | Обязательный | PASS | 2026-12-07 включены обязательный PR, strict-проверки `check`, `linux-x64`, `macos-arm64`, запрет force push, удаления и bypass (`enforce_admins=true`) | Владелец репозитория |
| R5 | Чистая установка проверена на Windows, Linux и macOS | Обязательный | PARTIAL | Артефакты и `Check-Desktop-Release.sh` существуют; для кандидата нужен новый прогон с записью SHA и хешей. Windows EXE импортирует `VCRUNTIME140.dll` и `VCRUNTIME140_1.dll`, которых нет в ZIP; README не требует Visual C++ Redistributable | Release Coordinator (упаковка/документация) и QA Engineer (проверка) |
| R6 | Обновление с предыдущей версии сохраняет профиль, откат определён | Обязательный | NOT VERIFIED | Нет автоматической резервной копии профиля перед миграцией; старая версия отвергает более новую схему `NewerVersion`. Нужен сценарий «копия профиля → обновление → откат» | QA Engineer |
| R7 | Лицензии и исходники сторонних компонентов упакованы корректно | Обязательный | FAIL | Windows ZIP не содержит лицензию и исходники libmpv/FFmpeg; Linux DEB содержит LGPL-текст и исходники mpv, но использует FFmpeg Ubuntu с `--enable-gpl`. См. [аудит лицензий](license-audit.md) | Rust Developer |
| R8 | Подлинность установщика соответствует фактическому сценарию обновления | Условный | FAIL | Windows EXE `NotSigned`, у релиза нет аттестации, `immutable=false`. Если приложение не запускает установщик, достаточно честно указать ручную установку; запуск установщика требует доказательства | Release Coordinator |
| R9 | Нет обязательной платной зависимости для ядра Beta | Обязательный | PARTIAL | Локальная медиатека и бесплатные источники не требуют покупки. Полное воспроизведение Spotify требует Premium, ключ Soloist и Development Mode | LEAD |
| R10 | Основные сценарии не регрессировали | Обязательный | PARTIAL | Волновые тесты и прошлые нативные прогоны есть; нужен повтор на кандидате: чистый профиль, локальный трек, поиск, очередь, история, настройки | QA Engineer |
| R11 | Данные и приватность защищены при обновлении и сбоях | Обязательный | PARTIAL | TIM-172 не выполнен; нужен компактный сценарий целостности SQLite, offline и перезапуска | QA Engineer |
| R12 | Пользовательская документация и известные ограничения актуальны | Обязательный | PARTIAL | Корневой и пакетный README перечисляют три платформы и ручную установку, но `v2-docs/README.md` во введении называет только Windows x64, а `SPEC.md` всё ещё указывает пакет `0.1.3`. Нужны Beta-заметки и единая матрица платформ | Release Coordinator |
| R13 | Независимая финальная приёмка релиз-кандидата | Обязательный | NOT STARTED | TIM-126 | Code Reviewer |

## Условные и внешние критерии

| ID | Критерий | Класс | Состояние | Что разблокирует | Владелец |
| --- | --- | --- | --- | --- | --- |
| E1 | Spotify OAuth для произвольных пользователей Beta | Условный | BLOCKED | Development Mode допускает 5 пользователей и требует Premium у владельца приложения; extended quota доступен организациям. Нужен закрытый Beta, собственный client ID пользователя или одобрение Spotify | Владелец Spotify-приложения |
| E2 | Spotify Connect на живом устройстве | Экспериментальный | WAITING_FOR_CREDENTIALS | Premium-профиль, OAuth с `user-read-playback-state` и `user-modify-playback-state`, управляемое устройство | Владелец профиля |
| E3 | Полное воспроизведение Spotify через Soloist | Экспериментальный | WAITING_FOR_ACCESS | Ключ Soloist, Premium, изолированный выход и живой трек на трёх ОС | Владелец профиля |
| E4 | Apple Music | После Beta | WAITING_FOR_ACCESS | Членство Apple Developer, Media ID и ключ MusicKit, подписка Apple Music | Владелец Apple Developer |
| E5 | TIDAL | После Beta | WAITING_FOR_ACCESS | Регистрация клиента с доступом `THIRD_PARTY`, OAuth, поддерживаемая страна | Владелец TIDAL-клиента |
| E6 | Deezer | После Beta | WAITING_FOR_ACCESS | Регистрация приложений Deezer закрыта; нужно одобрение после открытия | Владелец Deezer-приложения |
| E7 | Общий вход Last.fm | Условный | WAITING_FOR_CREDENTIALS | API-ключ Mediadeka; с 2026-12-01 регистрация нового ключа требует Last.fm Pro. Индивидуальный ключ пользователя работает | Владелец Last.fm |
| E8 | DLNA на реальном рендерере | Экспериментальный | WAITING_FOR_HARDWARE | UPnP MediaRenderer в той же сети; пассивный замер 2026-12-04 дал 0 объявлений | Владелец оборудования |
| E9 | Google Cast | Вне Beta для desktop | OUT OF SCOPE | Android-клиент не входит в настольные пакеты Beta; Mi Box возвращает `2281` до запуска приёмника | Android QA |
| E10 | Версия без цензуры Яндекс Музыки | Экспериментальный | ACTION_REQUIRED | Исходная запись FckCensor и подтверждённая альтернатива Яндекс Музыки | Владелец профиля |
| E11 | Массовые операции площадок | Экспериментальный | WAITING_FOR_CREDENTIALS | Тестовый аккаунт с правом записи плейлистов и лайков | Владелец профиля |
| E12 | Перенос окна между мониторами с разным DPI | Условный | WAITING_FOR_HARDWARE | Физические мониторы 100% и 150% или воспроизводимый эквивалент | Владелец стенда |
| E13 | Полный прогон PowerShell UI Automation | Условный | PARTIAL | Интерактивный Windows-профиль; часть сценариев зависит от Soloist и живого аккаунта | QA Engineer |
| E14 | Физический D3D11 device loss | Условный | NOT VERIFIED | Согласованный стенд и сценарий сброса драйвера; synthetic test не заменяет | Performance Engineer |

## Сверка с блокерами TIM-66

Linear сейчас отмечает перечисленные карточки как блокирующие TIM-66. Аудит
предлагает разделить их: часть остаётся обязательной, часть становится
условной или доказательной. Изменение связей `blocks` утверждает LEAD.

| Linear | Остаток | Класс Beta | Решение |
| --- | --- | --- | --- |
| TIM-27 | Единый статус сохранения языка и интеграций | Обязательный | Входит в R10/R11: настройки не должны показывать ложное «Сохранено» |
| TIM-31 | Материалы и состояния контролов | Обязательный для изменённых экранов | Базовая матрица контролов Beta; полный аудит после релиза |
| TIM-32 | 119 экранов и состояний | Условный | Обязателен для экранов, заявленных в Beta; остальные — с обоснованным `TODO`/`N/A` |
| TIM-143 | Компактный fullscreen 801×401 и шапка smart-плейлиста | Обязательный | Локальный сценарий без внешнего оборудования; закрыть до кандидата |
| TIM-30 | D3D11, RAM/VRAM, device loss | Условный | Raw traces и бюджеты — до релиза; физический device loss — E14 |
| TIM-38 | Мини-плеер, трей и обновления | Обязательный | Мини-плеер и трей в R10; установщик — R8 |
| TIM-28 | Массовый выбор, мини-плеер, sync | Обязательный для UI | Локальные и Jellyfin-операции в R10; живые площадки — E11 |
| TIM-29 | Время сборки и проверок | Доказательный | Не блокирует Beta; бюджеты фиксируются отдельно |
| TIM-172 | Устойчивость профиля, навигации и фоновых задач | Обязательный | R11; компактный loopback-сценарий без живых аккаунтов |
| TIM-64 | Защита Quality Gates от чужого EXE и фикстур | Обязательный | R2/R3: provenance, чистый target и явные пути |

## Проверенные факты на 2026-12-07

### Релизные артефакты

- Последний релиз — [v0.2.1-preview](https://github.com/starsinc1708/mediadeka/releases/tag/v0.2.1-preview),
  опубликован 2026-12-04, `isPrerelease=true`, `isImmutable=false`.
- Windows ZIP: SHA-256 `1ab4ed1efef908a8d3018ecaec6d1e1184d1a684436fe42457da61130fd3f4f7`;
  `mediadeka.exe` — `ae33abd106b01cd3b8af5a51ec7e4fa593351d151a398374736b2698c58bd674`.
  Authenticode: `NotSigned`.
- В ZIP есть `LICENSE`, `licenses/GPUI-LICENSE.txt`, `licenses/GPUI-NOTICE.txt`,
  `build-info.json`, `libmpv-2.dll` (102 764 544 байта). Лицензии и исходников
  libmpv/FFmpeg нет.
- Windows EXE импортирует `VCRUNTIME140.dll` и `VCRUNTIME140_1.dll`; в ZIP
  этих файлов нет. Минимальная версия Windows в README не указана, требование
  Visual C++ Redistributable не описано. Чистая установка на VM без runtime
  не подтверждена; `icuuc.dll` относится к компонентам современной Windows.
- Linux DEB: SHA-256 `87ee66bda83ec875ee90f1ba720f3590c311c828f7dcf5948ece7cd6403f9dc6`.
  Внутри `/usr/share/doc/mediadeka/`: MIT `copyright`, GPUI-тексты,
  `libmpv-LICENSE.LGPL` (26 410 байт) и `libmpv-source.tar.gz` (3 561 474 байта).
  Текста GPL для FFmpeg Ubuntu и его исходников нет.
- `gh release verify v0.2.1-preview` не нашёл аттестаций.

### Лицензионные обязательства распространяемых сборок

Проверено независимо на скачанных ассетах `v0.2.1-preview` 2026-12-07.

- **Windows ZIP.** Содержит `mediadeka.exe`, `libmpv-2.dll`, `LICENSE`,
  GPUI-тексты и `build-info.json`. `mediadeka.exe` импортирует
  `VCRUNTIME140.dll` и `VCRUNTIME140_1.dll`; самих DLL в архиве нет. Текста
  лицензии и исходников libmpv/FFmpeg нет. `Get-Libmpv.ps1` закрепляет
  `mpv-dev-lgpl`, но версия и configure flags FFmpeg внутри DLL не
  зафиксированы. Для LGPL обязательны текст, уведомление, исходники ровно
  поставленной сборки и возможность замены; для FFmpeg нужно подтвердить
  LGPL-сборку. Это дефект упаковки, а не доказанное нарушение.
- **Linux DEB.** Содержит `libmpv.so.2`, `libmpv-LICENSE.LGPL` и
  `libmpv-source.tar.gz`. FFmpeg в пакет не входит: `Depends` указывает на
  системные `libavcodec60`, `libavfilter9`, `libavformat60`, `libavutil58`,
  `libswresample4`, `libswscale7` из Ubuntu 24.04, собранные с
  `--enable-gpl`. Само наличие GPL-зависимости не является нарушением:
  дистрибутив поставляет лицензию и исходники своих пакетов. Решение нужно
  для совместимости динамической линковки `libmpv` с GPL-включённым FFmpeg
  (позиция FSF) и для честного описания зависимости в release notes.
- **macOS ZIP.** Собственная сборка FFmpeg с `--disable-gpl --disable-nonfree
  --disable-version3`; лицензия и исходники входят в пакет. Обязательства
  LGPL для динамической линковки выполнены.
- **Вывод.** Windows-пакет требует исправления; Linux-пакет требует
  юридического решения о GPL-совместимости и документирования зависимости,
  а не срочной замены всех библиотек. macOS-пакет соответствует заявленной
  схеме.

### Ветка и CI

- `main` = `eb3cfe4f`; на нём `check`, `linux-x64`, `macos-arm64` завершились
  `success`.
- `branches/main/protection` включена 2026-12-07: обязательный PR,
  strict-проверки `check`, `linux-x64`, `macos-arm64`, запрет force push и
  удаления и bypass (`enforce_admins=true`). Пост-merge `Main merge verification`
  остаётся детектором, не pre-merge гейтом.
- На момент аудита открытых PR нет; интеграционный PR волны создаётся после
  консолидации. Ветка волны содержит политику [CI волны](ci-wave.md).

### Внешние API без учётных данных

Проверка только чтением; секреты не использовались.

| Сервис | Запрос | Ответ |
| --- | --- | --- |
| Spotify | `GET /v1/me` | 401, нужен access token |
| Spotify | `GET /v1/me/player/devices` | 401 |
| Apple Music | `GET /v1/catalog/us/search` | 401, нужен developer token MusicKit |
| TIDAL | `GET /v2/searchResults` | 401, нужен Authorization |
| Deezer | `GET /api/search` | 200; публичный поиск работает, регистрация приложений закрыта |
| Last.fm | `auth.getToken` с тестовым ключом | 403, `error=11` |
| MusicBrainz | `GET /ws/2/recording` | 503 «busy» (временное состояние, не блокер) |
| lrc.red | `GET /api` | 200 |
| ListenBrainz | `GET /1/stats/sitewide/artists` | 200 |

### Spotify Development Mode

Официальная страница [Quota modes](https://developer.spotify.com/documentation/web-api/concepts/quota-modes)
на 2026-12-07 подтверждает: владелец Development Mode приложения обязан иметь
Premium; приложение допускает до 5 авторизованных пользователей, каждый должен
быть в allowlist; extended quota доступен только организациям (с мая 2025) и
требует действующий сервис и не менее 250 тыс. MAU. Встроенный client ID
`65b708073fc0480ea92a077233ca87bd` в `app2/src/providers/spotify.rs` означает,
что все пользователи Beta попадают в это ограничение, пока не задан собственный
`MEDIADEKA_SPOTIFY_CLIENT_ID`. Обходной путь для закрытого Beta — allowlist;
для публичного Beta нужен собственный client ID у пользователя или одобрение
Spotify.

### Оборудование

Последний пассивный замер 2026-12-04 на активном интерфейсе: 0 объявлений
DLNA MediaRenderer и 0 объявлений Google Cast. Mi Box возвращал код сокета
`2281` до запуска приёмника. Новых данных на 2026-12-07 нет; статус
`WAITING_FOR_HARDWARE` сохраняется.

## Обязательные исправления до релиз-кандидата

1. Закрыть лицензионную упаковку. Windows ZIP: добавить LGPL-текст libmpv
   и FFmpeg, уведомление, исходники ровно поставленной сборки и возможность
   замены; зафиксировать версию и configure flags FFmpeg внутри DLL. Linux
   DEB: принять решение по динамической линковке `libmpv` с GPL-включённым
   FFmpeg Ubuntu — перейти на LGPL-сборку FFmpeg либо документировать
   GPL-зависимость и её условия; macOS сохраняет текущую LGPL-схему.
   Отслеживается [TIM-176](https://linear.app/timofey-argus/issue/TIM-176/beta-upakovka-licenzij-i-ishodnikov-libmpvffmpeg-dlya-windows-i-linux),
   которая блокирует TIM-66.
2. Устранить Windows runtime-gap: добавить `VCRUNTIME140.dll` и
   `VCRUNTIME140_1.dll` в пакет либо описать установку Visual C++ Redistributable
   и минимальную версию Windows в README; проверить на чистой VM. Владелец —
   Release Coordinator, проверка — QA Engineer. Отслеживается
   [TIM-180](https://linear.app/timofey-argus/issue/TIM-180/beta-windows-runtime-vcruntime140-i-minimalnaya-versiya-os),
   которая блокирует TIM-66.
3. Защита `main` включена 2026-12-07: обязательный PR, strict-checks
   `check`, `linux-x64`, `macos-arm64`, запрет force push, удаления и bypass.
4. Зафиксировать кандидата, собрать пакеты и повторить `Check-Desktop-Release.sh`
   на трёх ОС с записью SHA, хешей и `build-info.json`.
5. Пройти сценарий обновления и отката: копия профиля, обновление с `v0.2.1`,
   проверка данных; при откате — восстановление копии, поскольку схема
   forward-only.
6. Закрыть TIM-143: нативный прогон 801×401 и обычного размера, вход/выход
   fullscreen, достижимость виртуализированной строки и неизменность шапки
   smart-плейлиста.
7. Обновить README/Beta-заметки: поддерживаемые платформы, ручная установка,
   известные ограничения, экспериментальные интеграции, отсутствие
   автоматического запуска установщика.
8. Передать кандидата на независимую приёмку TIM-126.

## Зафиксированные решения по Beta

1. **Формат Beta.** Закрытый Beta с allowlist Spotify. Публичный Beta с
   встроенным client ID без собственного client ID пользователя или одобрения
   Spotify невозможен.
2. **Spotify в ядре.** Полное воспроизведение Spotify необязательно для Beta:
   оно требует Premium, Soloist-ключа и живой приёмки на трёх ОС.
3. **Установщик.** Ручная установка и проверка контрольных сумм. Подпись и
   аттестация включаются только при появлении запуска установщика из
   приложения; иначе R8 переходит в обязательные.
4. **DLNA и Cast.** DLNA — экспериментальный вывод с честной пометкой; Cast
   исключён из desktop Beta, так как Android-пакеты не входят в релиз.
5. **Провайдеры после Beta.** Apple Music, TIDAL и Deezer не блокируют Beta;
   Last.fm сохраняет индивидуальное подключение; ListenBrainz необязателен.
6. **Живые операции площадок.** Массовые лайки и плейлисты остаются
   экспериментальными до появления тестового аккаунта с правом записи.

## Передача в Linear

Комментарий для TIM-52:

> Аудит готовности Beta завершён на `eb3cfe4f` / волне `038f580e`.
> Обязательные блокеры: лицензионная упаковка libmpv/FFmpeg (Windows и Linux),
> Windows runtime `VCRUNTIME140*`, защита `main`, кандидат с чистым CI и smoke
> на трёх ОС, сценарий обновления/отката, TIM-143, release notes и независимая
> приёмка TIM-126. Внешние интеграции (DLNA, Cast, Spotify Connect, Soloist,
> Apple, TIDAL, Deezer, Last.fm, оборудование) вынесены в условные или
> экспериментальные. Spotify Development Mode ограничен 5 пользователями;
> Beta остаётся закрытым с allowlist, публичный Beta требует собственного
> client ID или одобрения Spotify. Результаты:
> `v2-docs/quality/beta-release-readiness.md` и
> `v2-docs/quality/external-acceptance.md`.

Созданные карточки: [TIM-176](https://linear.app/timofey-argus/issue/TIM-176/beta-upakovka-licenzij-i-ishodnikov-libmpvffmpeg-dlya-windows-i-linux)
«Упаковка лицензий и исходников libmpv/FFmpeg» (Rust Developer) и
[TIM-180](https://linear.app/timofey-argus/issue/TIM-180/beta-windows-runtime-vcruntime140-i-minimalnaya-versiya-os)
«Windows runtime VCRUNTIME140 и минимальная версия ОС» (QA Engineer); обе
блокируют TIM-66. TIM-66 — решения по границам Beta и release notes; TIM-126 —
приёмка после исправлений R4–R7; TIM-99/127/128/129/98/34 — остаются внешними
и не блокируют Beta; TIM-39 — DLNA экспериментальный, Cast вне desktop Beta;
TIM-143 обязателен до кандидата; TIM-144/145 — условные критерии качества и
не заменяют обязательные R1–R13.

Связи `blocks` TIM-176/TIM-180 → TIM-66 созданы 2026-12-07. Остальные связи
сверены по Linear; проект, статус и зависимости каждой карточки подтверждены
перед изменением.

## Evidence

Команды и источники: `gh release view`, `gh release verify`, `gh api
repos/starsinc1708/mediadeka/branches/main/protection`, `gh api
repos/starsinc1708/mediadeka/rulesets`, `gh run list`, `gh issue view`,
`Get-FileHash`, `Get-AuthenticodeSignature`, `ar`/`zstd` для DEB, официальные
страницы Spotify, Apple, TIDAL, Deezer, Last.fm и GitHub. Секреты не
передавались; пользовательские данные не изменялись.
