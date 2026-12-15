---
id: quality.work-status
status: active
type: handoff
sources:
  - AGENTS.md
  - v2-docs/LEAD-PROTOCOL.md
---

# Состояние работы

## 0.4.0 Beta · 15 декабря 2026

### TIM-157 · Прямое добавление источника

На f2b10146 дерево совпадает с f4e4ce66 из PR #156. Проверки длинных путей,
включая отмену и импорт альбома, прошли вместе с квотами и проверкой
коллекций (13/13 в paired-tests-f4e4ce66/extra-bulk-and-long.log).
В одном из шести чистых профилей действие UIA Toggle оставило вход в
ручные источники выключенным. Наблюдения в
D:/mediadeka-build/TIM-157-100-owned-https-uia/owned-https-b5dcf7acde7b4a278b97e2accb4f6c5a.
В codex/TIM-157-download-entry LEAD выводит выбор файла и сохранённые
источники напрямую по [контракту загрузок](media/torrent-acquisition.md).
Проверить первый вход, дополнительные способы, ошибку контрольной суммы,
согласие и повторное открытие профиля на установленном Windows RC.

### TIM-186 · Длинный путь профиля на Windows

В [PR #155](https://github.com/starsinc1708/mediadeka/pull/155) на
7c8c9a64 прошли установка, откат, четыре парных проверки и выбор
HTTPS-оригинала из меню трека на чистом профиле. Дерево совпало с
8972492f в main. Дополнительная проверка с длинным путём выявила отказ
до соединения с пиром при отмене и получении альбома. На том же worker
длинный рабочий каталог дал WinError 267, а длинный путь записи с коротким
рабочим каталогом позволил получить точные 41 991 байт FLAC.
Логи в D:/mediadeka-build/beta-41a2-package/paired-tests-7c8c9a64.
Проверка отмены теперь использует вложенный профиль Windows. До интеграции
нужно повторить её и получение альбома с комплектным worker по
[контракту запуска](media/torrent-acquisition.md).

TIM-157 / TIM-186 · LEAD · `codex/TIM-157-track-sources`.
База [PR #154](https://github.com/starsinc1708/mediadeka/pull/154) в main
`b247ab9c`, дерево совпало с `7f69279a`. Варианты из карточки трека раньше
не включали закреплённые прямые оригиналы. На `74dcb1de` поиск учитывает
их вместе с торрент-каталогами. После ревью исключены совпадения по
префиксу, обрезанным или изменённым полям. Контракт в
[получении музыки](media/torrent-acquisition.md). Ревью APPROVED.

Windows · capture,embedded-dxbc · libmpv/null · тестовый профиль.
34 целевые проверки и 4 отдельных сценария импорта прошли. Проверены
два разных источника одной записи, отсутствие сети до согласия на локальном
стенде, замена разрешения и отзыв. Сохранённое разрешение найдено после
удаления входного JSON. HTTPS с сервера проекта передал тестовый FLAC,
повтор сохранил один трек, после отзыва подтверждено локальное воспроизведение.
Проверены fmt, строгий Clippy библиотеки и тестов, architecture/docs/comments.
Артефакты в `~/.codex/mediadeka-build/beta040-integration/evidence/74dcb1ded60cf09ea10bad336c1973b2a872b067/TIM-157`,
SHA-256 тестового EXE
`824a1642dbea4206ae4857085878dd4310bb1678b3c2edb4bd01e40b7eeb1373`.
Следующие проверки — установленный Windows RC и CI. Внешний пир
BitTorrent и сторонний каталог музыки в этом прогоне не участвовали.

TIM-28 / TIM-38 · LEAD · `codex/TIM-28-player-keyboard` · #64 / #10.
База [PR #153](https://github.com/starsinc1708/mediadeka/pull/153) в main
`98308aef`, дерево установщика `ed83bba5` совпало с main. Менялся стенд.
На `ed83bba5` фиксированное число Shift+Tab оставляло фокус на устройствах.
На `a3cf0837` и `9b61a62e` проверка реального фокуса открыла очередь в трёх
геометриях. Переход к текущей записи различает 24 повтора. На `9b61a62e`
два запуска мини-плеера восстановили в новом процессе размер 360×152 DIP,
положение с отклонением до 0,34 DIP и закрепление. Использованы сообщения
окна и проверка областей перетаскивания, без физической мыши.
Ревью APPROVED, fmt, Clippy примера, architecture/docs/comments прошли.
Артефакты capture,embedded-dxbc с libmpv/null в
`~/.codex/mediadeka-build/beta040-integration/evidence/9b61a62ea30a0a0c7e6cac6094f6470f82abe9a7/TIM-38`.
SHA-256 capture-window.exe
`1e1656faa0e3e4fbf83e256d0a5ecfab5a5baefa701a00f962dd0e4f6b35b371`.
Режим `--keep-system-motion` пропустил изменение системной анимации.
На том же SHA проверены два локальных источника в --sync-indicator
и меню Windows через адресное событие значка выделенному процессу.
Трей восстановил то же окно, воспроизвёл 1 → 2 → 1 и поставил на паузу.
После Quit и нового запуска сохранились три старта и позиция 1694 мс.
Протоколы в соседнем каталоге `4fa2bccb46dd717ce44ec779758d5ab3466be550/TIM-38`
в файлах tray5.log и sync/sync.json. Физический клик на панели Windows,
смена системной анимации и подписанное обновление остаются открытыми.

TIM-28 · `codex/TIM-28-library-focus` в [PR #154](https://github.com/starsinc1708/mediadeka/pull/154).
На `61677164` устранена потеря фокуса при сбросе сортировки стендом.
На `cdb7f9fa` исполнитель оставался в сетке портретов. После ревью
на `463e2d07` стенд открывает группу штатным маршрутом, проверяет
исходную страницу и активирует «К текущему треку» через Tab и Enter.
В умном плейлисте и альбоме фокус на строке 35, у исполнителя на 32.
ID, команды, поколение и ревизия очереди сохранены. Прошли
--library-stage4 wide в 1920×1080 и 800×400, частичный ответ и повтор
без дублей на локальном Jellyfin, fmt, Clippy примера, architecture/docs/comments.
Ревью APPROVED. Контракты desktop-controls и testing-strategy.
Артефакты capture,embedded-dxbc с libmpv/null в
`~/.codex/mediadeka-build/beta040-integration/evidence/463e2d07ee83252b0ab7102c872aaa7a50af6acd/TIM-28`.
SHA-256 capture-window.exe
`4833bca6a6c10100ccdc18bf52c3953174d69f0c777fc751a82a315fc12ba664`.
Запись в реальные коллекции не выполнялась. Следующий шаг — CI общего SHA.

TIM-165 / TIM-149 · LEAD · `codex/TIM-165-beta-local-library`.
База [PR #152](https://github.com/starsinc1708/mediadeka/pull/152) в main
`b2e4f749`, дерево установщика `eebc69ab` совпало с main. Сборка для
нативной приёмки ниже использует capture,embedded-dxbc и libmpv/null.

- На `8d9cba61` после открытия импорта из пустой медиатеки фокус получала
  страница. В `16c1791b` клавиатура открывает меню, выбирает папку и
  возвращает фокус кнопке импорта. Проверены обе геометрии гостевой оболочки
  и три геометрии каталога. Статическое ревью APPROVED, строгий Clippy,
  fmt, architecture/docs/comments прошли. Изолированные профили и отчёт
  в `~/.codex/mediadeka-build/beta040-integration/evidence/16c1791b225dd825e67302092be848509872fbd5/TIM-165`.
  SHA-256 capture-window.exe при проверке
  `9aa5dc0af462594c6c1300a9ff0efed7cb5814fe9bfe27d4c1ca467d310f671a`.
- На базе статус локальной волны был за пределами окна при 800×400.
  В `c59f868d` проверены видимые границы сообщения и фокус на «Для вас»
  при 96 и 144 DPI, в широком окне и на компактном «Обзоре». Кадры и
  provenance в `E:/mediadeka-build/beta040-c1/evidence/tim149-wave-notice-c59f868d`.
  Сценарий проверяет исчерпание на двух WAV. Ошибка пополнения и смена
  языка в момент сообщения требуют отдельной проверки.

Объединено в `f07e3337`. Дальше проверить совместную сборку и CI.
Установщик на `eebc69ab` не содержит этих изменений.

TIM-64 · LEAD · `codex/TIM-64-beta-profile` в
`~/.codex/worktrees/beta-64-smoke/mediadeka-open` на базе
[PR #151](https://github.com/starsinc1708/mediadeka/pull/151) `b50c45b2`.
Для указанного PR на Windows прошли 1566 тестов библиотеки (215 пропущено),
23 отдельные проверки, журнал быстрых стартов, ручной выбор Clean,
проверки прямого получения файла и два варианта Clippy.
Тестовый EXE в интеграционном target имеет SHA-256
`20eb20883fdabcfa400ed30b006c1fc4e876d23efd687db49b39c057926f476c`.

На `78e6d54f` независимое ревью TIM-64 APPROVED. Windows PowerShell 5.1
и PowerShell 7 через check-window отклонили непустой профиль и неверный
SHA-256 до запуска, контрольный файл сохранён. Логи в
`app2/target/acceptance/78e6d54f36b29af00d840317f0fe062c75da90c0-573a66c9-21df-463a-92f1-d089813558cf`.
Неверным бинарём служил xtask той же рабочей копии. Проверка не
подтверждает положительный запуск окна. Повторить запуск с миграцией
по [контракту](quality/artifact-provenance.md) и проверить интеграцию.

После [PR #149](https://github.com/starsinc1708/mediadeka/pull/149) и
[#150](https://github.com/starsinc1708/mediadeka/pull/150) база main
`d46e153d` совпала по дереву с проверенным `dced9eac`. Проверки трёх ОС и
сверка слияния прошли. Кандидат в
`D:/mediadeka-build/beta-41a2-package/dist-dced9eac` прошёл установку
на Windows 11 с VC++, два запуска гостя, перенос копии профиля 71→75 и
возврат копии. Этот пакет ещё не содержит следующих изменений.

TIM-100, TIM-186, [#60](https://github.com/starsinc1708/mediadeka/issues/60).
LEAD в `codex/TIM-100-beta-originals` и чат 03 в `codex/TIM-186-beta-bitrate`.
Контракты в [загрузках](media/torrent-acquisition.md) и
[ADR-020](decisions/ADR-020-bundled-torrent-worker.md). На чистом `d732b131`
в интеграционном target ниже прошли восемь проверок прямой передачи и
отказ для несовпадающего имени TLS в стенде каталога. Публичный FLAC проекта
импортирован без аккаунта через HTTPS, повтор сохранил один трек, после
отзыва новый процесс подтвердил LocalFile и продвижение с нулевым выводом.
Логи и SHA в `evidence/d732b131830c1cfbce0c6d4ddd5ebf76ccaf84f6`.
В `rate-proof.log` для Windows MDLT0003 зафиксированы 0,916, 3,522 и 6,805
МиБ/с при пределах 1, 4 и 8. В `3a221f18` исправлена диагностика запуска.
Далее проверить общую сборку, повторить упаковку и CI. Условия внешней
приёмки в [USER-ACTIONS](USER-ACTIONS.md). Публикация не согласована.

### Ход предыдущей волны

Оркестратор в `C:/git/mediadeka-open`, ветка `codex/TIM-182-beta-040`.
Чистая база пяти рабочих копий `41a2b27abb7dfbbcd0409af6d1b46fe5f2bb8715`
из волны [PR #146](https://github.com/starsinc1708/mediadeka/pull/146).
На старте 0/10 по [условиям выпуска](SPEC.md#условия-выпуска-040-beta).
Ранее проверенные компоненты требуют повторной проверки в установленном пакете.

| Чат и каталог в `~/.codex/worktrees` | Зона проверки | Пункты |
|---|---|---|
| 02 · beta-41a2-library | TIM-182, 188, 190, 86. Медиатека, каталог, локальные данные и волна | 1, 2, 6, 7, 9 |
| 03 · beta-acquisition | TIM-100, 157, 186, [#60](https://github.com/starsinc1708/mediadeka/issues/60). Получение и импорт | 3–5 |
| 04 · e4a2 | TIM-116, 190. Единые страницы, плеер и Editorial Glass | 7, 8 |
| 05 · beta-checkpoint-8-settings | Семь разделов настроек и автоматические значения | 8 |
| 06 · beta-package | TIM-66. Установка и обновление копии профиля | 10 |

Семь самостоятельных чатов пользовательской приёмки стартовали с
`95b6ab243acfac6269aef91236a52820ef24315a`. База содержит [PR #144](https://github.com/starsinc1708/mediadeka/pull/144).
Черновики [#147](https://github.com/starsinc1708/mediadeka/pull/147)
и [#148](https://github.com/starsinc1708/mediadeka/pull/148) проверяются отдельно.
Ветки имеют вид `codex/TIM-<номер>-beta040-c<чат>`. Первый номер в строке
определяет ветку. Живую проверку аккаунтов начинает чат 2, далее по одному
исполнителю. Реальные коллекции читаются без изменений.

| Чат | Worktree | Linear | Ответственность |
|---|---|---|---|
| 1 | cb6e | TIM-70, 28 | Общие команды, маршруты и порядок очереди |
| 2 | 5115 | TIM-190, 184 | Релизы, дискографии и пагинация каталога |
| 3 | 5e82 | TIM-188, 154 | Полнота коллекций, порядок и повторы |
| 4 | 82d6 | TIM-189, 36 | Идентичность версии и выбор источника |
| 5 | 0a57 | TIM-71, 88 | Фактический старт, история и скробблинг |
| 6 | 8c98 | TIM-92, 141 | Планирование предзагрузки и измерения кэша |
| 7 | b70c | TIM-159, 152 | Жизненный цикл потока и интервал перехода |

В [черновике #149](https://github.com/starsinc1708/mediadeka/pull/149)
сведены общие изменения. На `1896d5ec` проверены порядок миграций
73 (встроенные обложки) и 74 (настройки профиля), открытие формы
подтверждения источника из обычных загрузок и сохранение черновиков
при ошибке SQLite. Статическое ревью исправлений TIM-66 и TIM-157
APPROVED. На `08ab82cf0246f4a2c0f789d14e53cee0a353743b` прошёл
`cargo clippy --locked --features capture,embedded-dxbc,windows-torrent-worker --all-targets -- -D warnings`
в `C:/Users/starsinc/.codex/mediadeka-build/beta040-integration`.
После сведения изменений аудиопереходов и инспектора строгий Clippy прошёл
на `5bc699f9`. При объединении идентичных исправлений в `5790a857` дерево
не изменилось. Проверены fmt, architecture, gui, docs, comments.
Ревью `5790a857` CHANGES_REQUESTED. Открыты перепроверка версии при
замене подготовленного файла, подготовка одиночного повтора, обход
укороченных страниц дискографии и сверка доступности в аудите коллекций.
На этой ревизии идёт пробная сборка Windows с V5. Проверку миграции
расширили на заполненные схемы 72 и 73, требуется прогон.

TIM-188. При живом чтении подтверждены 19 плейлистов и 125 любимых
треков Spotify. В Яндекс Музыке после исправления обхода пропусков
в исходных индексах совпали все 15 плейлистов и 526 любимых треков,
в том числе порядок и 41 позиция проблемного плейлиста. На `afe0a16b`
проверены 1180 позиций Spotify, на `37060d97` — 809 позиций Яндекс Музыки.
Таблица в `E:/mediadeka-build/beta040-c3/acceptance/live-completeness-final.md`.
Локальный прогон Jellyfin прерван по тайм-ауту второй страницы. Чат 2 получил
окно живой приёмки после чата 3. Для Soloist допускается только
[бесшумная проверка](USER-ACTIONS.md#живая-приёмка-эквалайзера-и-аудиотракта).

Волна #144 вошла в `main` на `b46d0933`, дерево совпало с `38e2eecf`.
[Проверка слияния](https://github.com/starsinc1708/mediadeka/actions/runs/49413610034)
прошла. Удалены пять интегрированных веток #140–144 локально и в origin
и чистая рабочая копия sol-186-1213. TIM-154 в Done.

В #149 на `16d8e1f5` сведены исправления навигации и фокуса,
аудита коллекций, обновления исходов в истории и защиты файла при
автоматическом выборе. Независимое статическое ревью интерфейса,
коллекций и истории APPROVED. При сборке тестов исправлены сравнения
Page и CatalogId. Открыта защита ручного выбора до FileLoaded.
На `f07f0aa2` в отдельном профиле и libmpv ao=null проверены Яндекс Музыка,
локальный WAV и две записи Яндекс Музыки подряд. Четыре подтверждённых
старта, четыре записи истории, без оценки физического интервала.
Лог в `C:/Users/starsinc/.codex/mediadeka-build/beta040-c7/evidence/live-yandex-null-f07f0aa2.log`.

Интеграционный target тестов — `C:/Users/starsinc/.codex/mediadeka-build/beta040-integration`.
Флаги capture,embedded-dxbc,windows-torrent-worker. Прежний прогон на
D: остановлен до линковки, в приёмку не входит.

На `d225e1a5` прошли 19 отдельных проверок Windows с парой V5 в этом
target. Логи и provenance в `evidence/d225e1a5234c99188289e3806cf39562d7cce8e4`.
SHA-256 EXE `0325B9DE1FB38ED0AE03310B8EFD6A3F8D377E2C9F02DB36CE410F7C6BD8D588`.
Включены отложенный лайк и отказ, строгий источник и явный повтор,
обновление 8/72/73/74, предзагрузка, Jellyfin, поиск оригинала гостем,
импорт двух треков, повтор, pause/restart, отмена, завершение worker,
отказ без worker и libmpv ao=null после отключения локального сида.
Ревью TIM-70/188/189/71 APPROVED для проверенных исправлений. Рабочая
схема 75 хранит подтверждение отдельно от ожидающего лайка. Одноразовые
профили от `5a092f26` без времени подтверждения не переносить в пакет.
На `16d8e1f5` прошли 10/11 запусков матрицы UI. Повторить настройки после
`b90691b6` и компактный фокус текста после `915fd2f4`. Живое окно у чата 2.
Для сверки нужны SHA исполнителей, независимое ревью и результаты общей
сборки. Сравнить новый профиль без подписок с обновлённым, повторить запуск
после отключения сети. Отдельно указать границы стенда BitTorrent и
проверить наличие рабочего транспорта в поставляемом пакете.

### Повторная сверка 15 декабря

В [PR #149](https://github.com/starsinc1708/mediadeka/pull/149) на
`316b359e` исправлены чтение ordinal после миграции обложек и проверка
издания Яндекс Музыки. В том же target прошли 1558 тестов, 209 отдельных
сценариев исключены из стандартного запуска. Два независимых статических
ревью диапазона `d225e1a5..6653d687` дали APPROVED. При первом запуске
проверка ждала Home вместо стартовой вкладки треков, исправлена в
`c32f12a5`. Повтор на `34aaaca4` прошёл. В настройках возврат к разделу и списку
прошёл на трёх размерах, проверяется смена языка.

TIM-188, `1512313d`, повторное чтение сессий без записи. Spotify 19/19,
1181/1181 позиций, 125/125 любимых. Яндекс Музыка 15/15, 809/809 позиций,
526/526 любимых. Порядок, повторы и доступность совпали. Таблица в
`E:/mediadeka-build/beta040-c3/acceptance/live-completeness-strict-1512313d.md`.

TIM-186, отдельный запуск offline на `316b359e` один раз получил Win32 5
при чтении очереди, затем прошёл 5/5. В отдельном опыте с SQLite получено
165 временных отказов на 80 779 обходов, только на служебных файлах.
После изменения `63230482` изолированные функции прошли 160 303 обхода
без ошибки. Точный файл исходного отказа неизвестен. Статическое ревью
APPROVED. Повтор с V5 прошёл, нужна проверка в установленном пакете.
Внешние условия перечислены в [USER-ACTIONS](USER-ACTIONS.md).

### Проверки перед упаковкой

В target `C:/Users/starsinc/.codex/mediadeka-build/beta040-integration`
логи и SHA-256 лежат в `evidence/<полный SHA>`. На `3348bfaa` в обычной
конфигурации Windows без libmpv импорт FLAC завершился ошибкой. Тот же
EXE с закреплённой DLL прошёл. В `e6b61438` разделены проверка передачи
и обязательное декодирование в парной сборке. Ревью APPROVED. Конфигурация
`capture,embedded-dxbc` без DLL, `basic/library.log`, 1554/1554, 208 ignored.
Для EXE SHA-256 `4C049304A11593E5AA8A5C2EE8A14D84AD6F7E376799F5322583E5639E79C216`.

На `34aaaca4` с добавленным `windows-torrent-worker` и комплектным V5
прошли 23 отдельных сценария, в том числе оба полных HTTP-импорта,
восстановление, журнал, выбор кэша до FileLoaded и отказ без worker.
SHA-256 EXE `1249E9E48C5102E9C9E7630A5E8B7B5E3048CE162999491A153B70913BE822AD`.
Строгий Clippy всех целей, fmt, legacy, security, architecture, GUI,
docs, comments прошли. Аудит зависимостей показал 13 допустимых
предупреждений. Эти результаты не заменяют итоговый CI и установку.

TIM-92, Windows `95b6ab24` → `40dbf7b7`, по три прогона на локальном
стенде. Медиана Next → Playing 207 → 203 мс, тёплый кадр плейлиста
289,27 → 134,35 мс. Разная нагрузка не позволяет утверждать ускорение.
До открытия плейлиста число запросов Яндекс Музыки снизилось с одного
до нуля. Данные в `D:/mediadeka-build/beta040-c6/evidence/comparison.json`.

TIM-190, на `b1e76625` у четырёх альбомов Spotify совпали 74/74 позиции,
15 без источника. Две большие дискографии ограничены 30 изданиями каждая.
TIM-182, гостевой текстовый поиск открыл карточку артиста iTunes с восемью
альбомами. Отдельный переход через адрес артиста в `09f6367d` дошёл
до точного издания с пустым треклистом.

### Проверка исправлений в PR [#149](https://github.com/starsinc1708/mediadeka/pull/149)

На `50fa5ef3` гостевой переход по адресу артиста в новом профиле открыл
точное издание с 11/11 треками в исходном порядке. Источник не прислал
обложку. Свидетельство в `E:/mediadeka-build/beta-41a2-library-startup/discography-50fa5ef3/verification.json`.
На `13a0102b` загрузчик Spotify получил 163/163 издания вместо 30 в обзоре.
Девять страниц, 6,928 с, все ID сверены с исходными ответами. Это проверка
загрузчика одного артиста. Отчёт в `D:/mediadeka-build/beta040-c2/evidence/spotify-continuation-report.md`.

На `9b3faad0` чистая парная Windows-сборка в том же target прошла 23
отдельных сценария. SHA-256 тестового EXE
`55205B2B1510BF1AB639797BC7D1E07F2C44A55F5B825F4075DC46E01E8F0170`.
Включена проверка обложки второй дорожки после импорта альбома V5.
Все три предоставленных magnet распознаны парсером v1 на `ce81e72e`
в отдельном стенде без сети. Передача с публичных пиров не проверена.

В `a16a483e` сведены исправления фокуса меню TIM-70 (`a9740b36`),
карточки гостя TIM-116 (`a6e152c1`) и проверки уведомления при отказе
сохранения настроек (`39dcf763`). Независимое статическое ревью APPROVED.
Повторить общие проверки и установку на итоговой ревизии. До этого
свидетельства по отдельным направлениям не закрывают чек-лист выпуска.

### Установленный кандидат Windows и повторные проверки

TIM-66. В `D:/mediadeka-build/beta-41a2-package/dist-0f28a79a` сверены
8 контрольных сумм. Установщик чистой ревизии `0f28a79a` имеет SHA-256
`d38717468aa537d05e983a271ab6b5c7fce183bb117dbceb7aecf121a2651cf9`.
Видимый запуск с обновлённым стендом прошёл на Windows 11 26200. Чистый
профиль дважды открыл треки без входа. На тестовой копии 0.3.2 переход
71 → 75 сохранил девять групп данных и страницу истории. Два запуска
после миграции и один после возврата к Preview прошли. Свидетельство
в соседнем `acceptance-interactive-final-r2-0f28a79a/result.json`.
В ранних запусках скрытое окно не отдавало страницу, нулевой счётчик
SQLite считался пользовательской записью. Стенд теперь проверяет видимое
окно, сохранённый маршрут, исходный счётчик 77 и целостность копии.
Пакет предшествует исправлениям меню и настроек. Нужна повторная сборка.

На `c8abc481` библиотека Windows V5 прошла 1565 тестов, 214 пропущено.
Отдельно прошли 23 сценария, fmt и статические проверки. Строгий Clippy
с V5 прошёл на `bd400a2f`. TIM-182, на `2c5f85da` подтверждены текст
и фокус кнопки повтора в окне 800 × 400 при отказе записи. Кадр
`D:/mediadeka-build/beta-41a2-settings/native-2c5f85da/settings/settings-profile-compact-error.png`.

TIM-30, [#30](https://github.com/starsinc1708/mediadeka/issues/30).
В `evidence/212aae10e9ee5a2e4bd5538bc629b61449590912/perf` у основного
target сохранены launch и reopen для capture,embedded-dxbc. Первый
локальный экран GPUI 767,67 и 714,99 мс соответственно. По одному запуску,
без вывода о регрессии. Скрытый запуск не дал Present. Видимый
`--visibility-power` с нулевым аудиовыходом не получил спектр WASAPI.
Для повторения нужен тихий изолированный выход. Физический вывод и
показ кадров композитором не подтверждены.

## Сквозная приёмка · 13 декабря 2026

MAIN LEAD, `C:/git/mediadeka-open`, ветка `codex/TIM-154-transfer-wave`
от `76f9dcf9`. Продолжение активной волны ниже с тем же набором навыков.
[PR #139](https://github.com/starsinc1708/mediadeka/pull/139) вошёл в main
на `24422fc573a2416685b2d202cfd15fe46957c500`. Деревья совпали.
[Windows](https://github.com/starsinc1708/mediadeka/actions/runs/49034990013),
[Linux и macOS](https://github.com/starsinc1708/mediadeka/actions/runs/49034989960)
и [проверка main](https://github.com/starsinc1708/mediadeka/actions/runs/49037544780)
прошли. Подтверждены шесть новых Done в Linear — TIM-185, 61, 67, 182,
153 и 79. Освобождены 12 локальных и 11 удалённых веток и три чистые
рабочие копии первого набора. Вторая группа #140–143 объединена на
`f6c89b89`, синхронизирована с main на `e265f1b5`. Прошли fmt и проверки
legacy, architecture, security, gui, docs, comments. У cargo audit 13
допускаемых предупреждений. Зависимости этой группой не изменялись.
После слияния сверить итоговое дерево с проверенным HEAD в GitHub, затем
снять только интегрированные ветки и чистые рабочие копии этой группы.
Все измерения ниже получены из чистых рабочих деревьев Windows x64.

- **TIM-153**. [PR #140](https://github.com/starsinc1708/mediadeka/pull/140),
  Sol №2 APPROVED `e4f0b998`. В нативном сценарии восстановления проверены
  ошибки занятости профиля, несовместимости новой схемы, скрытие частных
  подробностей, повтор и переподключение. Корневой `app2/target`,
  capture,embedded-dxbc, SHA-256 тестового EXE
  `AE19763FFA9D1E2EE2EC12354A21F95A9FF6CB5F60A052F910E8A05AEA0D38FB`.
  [Контракт](gui/interaction.md), PNG, A11y, info.json и run.log в
  `D:/md-1213/lead-native-e4f0b998`. Строгий Clippy всех целей и профильные
  проверки прошли. Схема 72 занята smart-правилами. Для статистики
  ListenBrainz и анализа действуют [резервы 76 и 77](persistence/database.md#резервирование-миграций).
- **TIM-149 / TIM-88 / TIM-116**. [PR #142](https://github.com/starsinc1708/mediadeka/pull/142),
  Sol №2, LEAD APPROVED `1840c2e5`, дерево совпало с `93241bca`. Изолированный гость,
  800×400 DIP, 144 DPI, libmpv ao=null. Выключение персонализации
  сохранило недавние записи и очередь. Статистика показала 15 секунд за два
  прослушивания. Нет недоступного радио в меню локальной записи.
  После включения волна запустила очередь из двух WAV и сообщила об
  исчерпании. `D:/md-1213/sol116/debug/examples/capture-window.exe`,
  capture,embedded-dxbc, SHA-256
  `374643A27079A67CAE208B724E4E540BC85B7479EBE5C3830ED72082602700A9`.
  Подтверждения и шесть пар PNG/A11y в
  `D:/md-1213/sol116/acceptance/tim149-93241bca`.
  Открыты зависимости TIM-149, сравнение ранжирования TIM-84 на
  отложенном периоде и покрытие альбомов, жанров и импорта TIM-88.
- **TIM-79**. Sol №3 APPROVED код на `76f9dcf9`. На том же EXE штатный `--search-palette` прошёл
  в 800×400 и 1440×900. Ctrl+K, четыре группы локальной выдачи,
  стрелки, один активный пункт, объявление выбора и выход по Esc.
  Артефакты в `D:/md-1213/sol116/acceptance/tim79-93241bca`.
  В Windows CI предыдущей волны подтверждены раздельные недавние
  запросы гостя. Временный стенд на той же библиотеке в 800×400
  при 144 DPI проверил точный возврат фокуса, один список после повторного
  Ctrl+K и переход в настройки по Enter без воспроизведения. Команды
  и исходник сохранены рядом с отчётом, SHA-256 EXE
  `537D5D0F9CBB7AD6E9BF60E7999115028697EF33AAC4150AF95709A688D3307E`.
- **TIM-154 / TIM-73**. [PR #141](https://github.com/starsinc1708/mediadeka/pull/141),
  Sol №1, LEAD APPROVED `97ca3dda`. Фоновая запись лайка требует надёжной связи
  или актуального выбора пользователя. Проверены конфликт в локальном
  кэше, изоляция профиля и региона, потеря ответа и повтор без дублей.
  При уже имеющемся кандидате число поисков в контрольном переносе
  вернулось с четырёх к двум. Loopback 3/3, matching 3/3, ручной Exact 1/1,
  capture,embedded-dxbc, `D:/md-1213/sol153/mediadeka-test-97ca3dda.exe`,
  SHA-256 `A43EE5B9B2967CC8721A3CA8A195E1D75EBFD47B5951055BAF0336B2F31CFACD`.
  Зависимости TIM-70 и TIM-73 открыты. MusicBrainz WS/2 вернул 503,
  подробности в [USER-ACTIONS](USER-ACTIONS.md).
  TIM-70, Sol №1 CHANGES_REQUESTED на `76f9dcf9`. Новый профиль использует
  Automatic и локальное глобальное назначение лайка. Требования Linear
  о строгом выборе и назначениях по пространству расходятся с реализацией.
- **TIM-186 / TIM-100**. [PR #143](https://github.com/starsinc1708/mediadeka/pull/143),
  Sol №3, LEAD APPROVED `2282b4b2`. В `D:/md-1213/sol186/evidence`
  сохранены owned-http-provenance.json, owned-http-guards.log и
  owned-http-restart.log. Тестовый EXE в `D:/md-1213/sol186`,
  capture,embedded-dxbc,windows-torrent-worker, SHA-256
  `F0D49C429C502D7D4373EA0407A88332A3E5653CCBC05AFAE4404237E6B087C7`.
  После перезапуска без JSON источник сохранился. При повторе получен
  один оригинал с тем же SHA-256, воспроизведение офлайн доступно
  после отзыва. Подтверждён только HTTP 200 на 127.0.0.1 с повтором с нуля.
  Далее GUI, Range 206/416, сопоставление записей и извлечение обложки.
  TIM-100 зависит от TIM-35 и [Issue #60](https://github.com/starsinc1708/mediadeka/issues/60).

## Активная волна · 13 декабря 2026

MAIN LEAD, `codex/TIM-153-active-wave`, `C:/git/mediadeka-open`.
База main `119bbc70ff35348d5a5563a6cd2af700fe7d9377` ([PR #128](https://github.com/starsinc1708/mediadeka/pull/128)).
Отдельные worktree в `C:/Users/starsinc/.codex/worktrees/sol-<номер>-1213/mediadeka-open`.
Проверять текущие ветки и SHA перед продолжением. Для этой группы используются
Linear и PR, отдельных открытых технических Issues в проверенных карточках нет.
В работе workflow, docs-sync, quality-review, architecture-review, Rust, GPUI,
visual-acceptance, technology-research, profiling и defect-diagnosis.

- **Done +1, TIM-185**. Исследование `1a4178b6` вошло в [PR #123](https://github.com/starsinc1708/mediadeka/pull/123).
  На main проверены [источники и прогоны](research/local-first-acquisition.md),
  деревья `f423e980` и `8d192e66` совпадают, Windows/Linux/macOS успешны.
  Sol №3 APPROVED. Приёмка TIM-186 продолжается.
- **TIM-61 → TIM-102**. [PR #129](https://github.com/starsinc1708/mediadeka/pull/129)
  вошёл в волну на `c0f44159c341518741f77a3b900d45eda3532551` с деревом
  `3d3cac25`. [ADR-019](decisions/ADR-019-device-sync.md) принят после
  APPROVED Sol №2 и №3 на `16e06b6e`. На чистом `de076251` Windows x64
  `app2/target`, capture,embedded-dxbc, sync_protocol_proof и
  sync_local_transport 10/10, restart_proof.py 2/2 включая аварийный выход.
  SHA-256 тестовых EXE в `debug/build/mediadeka/*/out` соответственно
  `114B56BE305BC4DCF98F09B8AD2873DA8E3A4F40C99DA44CB8486E41DABE9D2C`,
  `2DBF6A04B6D29321183A3B31E7FCE6B6DE9372C2B92F5C5668078AB0D0B8E8CC`.
  [PR #138](https://github.com/starsinc1708/mediadeka/pull/138) на `0c9dd0c8`,
  Sol №2 APPROVED `72c535c6`. Пакет добавляет
  взаимную аутентификацию и передачу ключа в памяти. На чистом `481a547a`
  Rust 1.100 Windows x64, отдельный пакет mediadeka-device-sync без флагов,
  цель `D:/md-1213/sol102`, тестовый EXE в `debug/build/mediadeka-device-sync/8278d7f9acab36a3/out`
  SHA-256 `8BDC526B4FCB7C3664E7498EEEF21F60AA70BF7CEADD2C9D8D151D2A4AF1F6C0`.
  3/3, в том числе вектор libsodium. fmt, строгий Clippy, architecture/docs/comments
  успешны. На `72c535c6` восстановлено исходное ребро зависимостей cssparser-macros,
  metadata и сборка с --locked прошли, SHA-256 не изменился. Далее нужны QR,
  vault, журнал установки, обмен через папку и два профиля.
- **TIM-133**. [PR #132](https://github.com/starsinc1708/mediadeka/pull/132)
  вошёл на `da456901c84197f0b9f68f713b3b361f7ebde7f8`. Sol №1 APPROVED
  `5a6f8e4d`. [Методика и команды](media/audio-analysis.md#локальное-сравнение-onnx),
  чистый `05ce77b7`, артефакты `D:/md-1213/tim133`, Python EXE
  `C0E7F4802C2A2E06C5357D3CD0834717A0E859E9AAF18112E379DB4D79BA3709`.
  [PR #136](https://github.com/starsinc1708/mediadeka/pull/136) на `26ab5405`
  и [PR #137](https://github.com/starsinc1708/mediadeka/pull/137) на `d0a615b2`.
  Sol №1 APPROVED `8f2bcd41` и `690497e8`. На 18 тройках MagnaTagATune
  MusiCNN 18/18, EffNet 15/18 или 17/18. Чистый `daf9c276`, одинаковые
  SHA-256 выходов за три прохода на CPU Windows и Ubuntu через WSL2
  (Python SHA-256 `6AADB2FDB67D93EDADE833A074619E6BE6B060D25EF47B0CEBB6F0AA952BD410`).
  DirectML на чистых `f054ccfd` и `e882b819` даёт те же оценки, хеши
  отличаются от CPU. Данные в `D:/md-1213/tim133/magna`. Веса и корпус только
  локально. Открыты Stage 0, нативные Linux и macOS, совместимость tract/Candle.
- **TIM-182**. [PR #135](https://github.com/starsinc1708/mediadeka/pull/135)
  вошёл на `e79bb305`, Sol №2 APPROVED `0bc83a48`. Локальное владение
  и отзыв профиля в [ADR-014](decisions/ADR-014-canonical-identity.md).
  Уже пройденный сценарий последнего подключения из `1ae61d9b` проверен
  по `C:/git/release032/lib.log:1312`. Миграция claims остаётся предложением.
- **TIM-186 / TIM-100**. [PR #134](https://github.com/starsinc1708/mediadeka/pull/134)
  вошёл на `18e16b544c225fa6ea9542750b2f1e29c7b24d93`. Sol №3 APPROVED,
  чистый `796f03e2f9818726c0ff1bc596d4d555d2cbaf9f`, Windows x64,
  `app2/target/debug/build/mediadeka/e815b4ba3aa41dea/out/mediadeka-e815b4ba3aa41dea.exe`
  SHA-256 `5C66BD37DBAE8279C8E0BCF155E7BCFBA97D1BCE241225B3A287D675BEC4936E`,
  capture,embedded-dxbc. Четыре нативные проверки PCM прошли, журнал
  `D:/md-1213/lead-pcm`. fmt, Clippy всех целей с -D warnings,
  architecture/docs/comments успешны. [PR #133](https://github.com/starsinc1708/mediadeka/pull/133)
  на `6c24aca2`, Sol №3, LEAD APPROVED `8b8ea05e`. Публикация продолжает
  очередь после локальной ошибки. 10/10 jobs и 2/2 journal_replay,
  capture,embedded-dxbc,windows-torrent-worker. Тестовый SHA-256
  `D80EA6EC40FE018B22A92DB71E755991BF6BD4C13B63CD9BB6DB465A8DDCB64D`,
  артефакты `D:/md-1213/sol186/evidence`. Следующая ветка
  `codex/TIM-186-owned-http` для постоянного импорта из HTTP-каталога.
- **TIM-67 → TIM-153 / TIM-116**. [PR #130](https://github.com/starsinc1708/mediadeka/pull/130)
  вошёл на `6b33a8b5`. Sol №1, Sol №3 APPROVED `3e1ae83a`, LEAD APPROVED
  перенос импорта в тест на `198bc050`. Владелец одобрил барьер версии и
  восстановление из предварительной полной копии. На `3e1ae83a` прошли 13
  smart, 29 backup, 22 storage, два live пропущены. SHA-256 тестового EXE
  `80B3506A2DA87727A9B38B0F26F2885D2BEBF833A82B1D7780AD71D574EC332A`.
  CLI и GUI в `D:/md-1213/sol153/tim153-verified-w97uzqrv`, включая запуск
  старого процесса. Бинарь с правкой импорта до коммита, SHA-256
  `808ECB05D5432934B724911773D92700732A0E6F080DBB5CBAADA8B909C943FA`.
  Старый GUI отказывает общей ошибкой. CLI даёт точную причину.
  Не использовать алиасы старых EXE с совпадающими хешами как доказательство.
  [PR #131](https://github.com/starsinc1708/mediadeka/pull/131) на `acac6a2f`,
  LEAD APPROVED финальную дельту локализации `02aee575`. Sol №2,
  `D:/md-1213/sol116/acceptance`, capture,embedded-dxbc. Переход A → B
  с поздним ответом и перезапуском в 800×400 на `d760e7b3` и 1920×1080
  на `928c815c` восстановил 1235 и 2110 мс соответственно. Проверены
  четыре локальные подборки 96/144 DPI. Sol №3 APPROVED `928c815c`,
  SHA-256 `9830C1026C687D1DF40E26F5ED7BF8D04DFE80C1A9B6217A4CE2E1D97FE71E3F`.
  На `02aee575` штатные localization (ru/en/reopen-ru) и empty прошли,
  SHA-256 `47A5EE07C4D03A985095D396AB22B83ECDEFD42775A1CE98995C770B9A5FA34E`.
  Полная матрица источников, управление полками и зависимости TIM-116 открыты.

Дальше один полный CI для группы в main, сверка дерева и зависимостей.
После промежуточных merge обнаружены преждевременные Done в Linear.
Восстановлены In Review для TIM-61/67/100/153/182 и In Progress для
TIM-102/116/133/186. Повторно проверить статусы после итогового PR.
Без повторных прогонов для неизменённого кода. Следующие срезы —
автосверка лайков TIM-154, допуск локальной главной TIM-149 и HTTP TIM-186.

## 0.3.2 Preview · Spotify Native · 12 декабря 2026

База main 8205e50f, передача 5928c9ac. Состав выпуска в
[сравнении с 0.3.1](https://github.com/starsinc1708/mediadeka/compare/v0.3.1...v0.3.2).
TIM-154, TIM-155, TIM-119, TIM-122, TIM-91, TIM-141, TIM-126.
В 32362a56 исправлена ложная отметка создания при сбое до отправки.
После восстановления из SQLite незавершённая команда сохраняется только с
момента начала записи. [Контракт](integrations/provider-contract.md#перенос-и-синхронизация)
и [доступ к Spotify](integrations/http-transport.md#spotify-playlist-v2).

Локальная проверка дерева до коммита версии, Windows x64, app2/target,
capture,embedded-dxbc, журнал C:/git/release032. В тестах библиотеки 1510
успешных и 192 специальных пропущены по умолчанию. Все 1497 успешных
проверок 0.3.1 сохранены с учётом перемещения восьми тестов в playlist/web.
SHA-256 тестового EXE E9897000A1623DB9E0131B03080C44F2A8899C72F41D880AF262F1FDE4882A96.
Пройдены fmt, Clippy всех целей с -D warnings и шесть групп xtask quality.
В cargo audit 13 разрешённых предупреждений. Живая приёмка 9c683fdb ниже
относится к RC 1. Повторных действий с личными коллекциями для выпуска нет.

Итоговые проверки Windows x64, Linux x64 и macOS ARM64 выполняются в PR
ветки feature/spotify-native-integration в main. После сверки дерева слияния
для [пакетов выпуска](https://github.com/starsinc1708/mediadeka/releases/tag/v0.3.2)
нужны Windows paired с torrent-worker и libmpv, Linux/macOS package_only с
проверкой запуска. [Происхождение](quality/artifact-provenance.md) подтверждают
манифесты, SHA256SUMS.txt и запуски Actions для SHA слияния. Долгая сверка
лайков и публикация в открытый профиль не входят в подтверждённые сценарии.

## Spotify Native Integration · 12 декабря 2026

Ветка feature/spotify-native-integration от main 8205e50f (0.3.1, #127).
[TIM-154](https://linear.app/timofey-argus/issue/TIM-154),
[TIM-155](https://linear.app/timofey-argus/issue/TIM-155),
[TIM-119](https://linear.app/timofey-argus/issue/TIM-119),
[TIM-122](https://linear.app/timofey-argus/issue/TIM-122).
[Контракт](integrations/provider-contract.md#единый-адаптер-плейлистов-spotify)
объединяет библиотеку, экран, меню, пакетные операции и перенос.
[Транспорт](integrations/http-transport.md#spotify-playlist-v2) использует
существующий вход. Сроки пауз Web API и Playlist v2 в SQLite независимы.

### [Spotify Native RC 1 для Windows x64](https://github.com/starsinc1708/mediadeka/releases/tag/v0.3.1-spotify-native-rc.1)

Код и ZIP — 9c683fdbe67e28f80eac4f56c5e7babc4352a30f.
Сборка и приёмка с чистым git status --porcelain, target
C:/git/mediadeka-open/app2/target. Сборка Build-Release.ps1 -RequireClean,
x86_64-pc-windows-msvc/release/mediadeka.exe, embedded-dxbc, без torrent-worker.
Локальная копия — Downloads/Mediadeka-0.3.1-spotify-native-rc.1-windows-x64.zip.
Сверены build-info, DLL, Cargo.lock, исполняемый файл и SHA-256 актива GitHub.
При запуске из распакованного ZIP экспорт изолированного профиля guest прошёл.

| Артефакт | SHA-256 |
| --- | --- |
| ZIP | 31b2099c8ae8adc8d3dd0d78f1fe03751cc5b3e9054dc97687610ad32412f468 |
| mediadeka.exe | 47b561d94a4a48dd0792f8ab1b555e64ce70f67493ce7fc6b4db1b33f1317659 |
| Тесты библиотеки | 3543e7e9c5f5b1fec9953a4870f5d1d2d5dad08a94ecffcdf02a669a0f6db331 |
| capture-window.exe | 4a0a1a4511786eeecd86d4e9ed74788c380fe6a6bb87eee34edb3c0b8214a8d9 |

Журналы и .provenance вне Git в C:/git/spotify-native-acceptance.
Тесты и capture с capture,embedded-dxbc. Пройдены 1509 тестов библиотеки,
192 специальных пропущены по умолчанию. Отдельно выполнены live_native_playlist,
live_private_transfer и live_read (rc3native, rc3rt и rc3read).
Пройдены fmt, Clippy всех целей с -D warnings, xtask quality для legacy,
architecture, security, gui, docs, comments. У cargo audit 13 разрешённых
предупреждений, у release 6 предупреждений компилятора в существующем коде.
Снимки и деревья доступности uirc3-ru и uirc3-en, 800×400 DIP при 96/144 DPI,
AMD Radeon RX 6600M. Исправлены перекрытие плеером и фокус отмены.

При первом исследовании 5193a288 скрытие из rootlist оставляло чтение
по ссылке. Это подтверждено гостем на пустом тестовом объекте. Прежние
списки убраны из библиотеки. Эти прогоны не засчитываются как приватные.
На 6e4c40b8 добавлены проверка BLOCKED до заполнения, сверка ревизии
отображённого снимка и resulting_revisions. На 9c683fdb исправлено
возобновление частичной смены видимости. Независимое ревью подтвердило
исправления. В RC 1 публичный контроль виден гостю, тестовый список
возвращает 404 в данных embed. Проверены продолжение с прежним ID,
совпадение страницы и меню, повтор добавления, две страницы из 102
позиций, перестановка с повтором, конфликт, удаление 100 вхождений,
имя, описание, JPEG и очистка. Приватный перенос в обоих направлениях
Spotify ↔ Яндекс Музыка сохранил три позиции с повтором, повторная запись
добавила ноль. Один неоднозначный вариант выбран по исходному ID.
Повторное чтение подтвердило исходные размеры библиотек. Публичный режим
и запись лайков в RC не проверялись. Полный CI перенесён на PR версии 0.3.2.

## 0.3.1 Preview · TIM-119, TIM-141, TIM-154, TIM-155

[PR #127](https://github.com/starsinc1708/mediadeka/pull/127), feature/library-sync,
база main 5a280f04. Дизайн через #126, playback 0d2e243a через 300689b9,
перенос 2f7f598d. Исправление ae47163c возвращает видимость пунктов при Tab
в 800×400. Исходный тест падал до исправления и прошёл после него.

12 декабря, Windows x64, дерево до коммита с версией 0.3.1.
Из app2 с target/library-sync и build-dir target, capture,embedded-dxbc,
cargo test --locked --lib дал 1497 успешных, 191 пропущенный, xtask 4/4.
fmt, Clippy --all-targets -D warnings и quality --legacy --architecture
--security --gui --docs --comments прошли с предупреждениями cargo audit.
SHA-256 target/debug/build/mediadeka/f42464bd7b6bc955/out/mediadeka-f42464bd7b6bc955.exe
473D517CF84F03254B36558E674DE31E5EA1AA835D0B36BF0F619469B3F5C715.
На копии тестовой БД v70 с синтетическими аккаунтом, настройками и очередью
SQL миграции v71 сохранил 86 таблиц, integrity_check и foreign_key_check прошли.
Логи C:/git/release031. Live Spotify отложен по [USER-ACTIONS](USER-ACTIONS.md).
Отдельного ревьюера в этом выпуске нет по распоряжению владельца.
В PR проверить все три платформы, включая повторную проверку блокировки
журнала загрузок на Linux. После merge сверить дерево и собрать пакеты
из main через paired на Windows и package_only на Linux и macOS.

## TIM-154, TIM-155, TIM-119, TIM-141 · Подготовка к живой приёмке

Код db3416aeb5de4f0bdf7f61fa6e002c2767d57db6, рабочее дерево перед
сборкой чистое. Windows x64 dev, 12 декабря 2026 UTC+4. Целевые проверки
на коммите дали 235 успешных, 18 пропущенных, 0 ошибок. fmt, Clippy
--all-targets с -D warnings, docs, comments, architecture и gui прошли.
Проверены workspace14/transfer/preview.png и распаковка ZIP. SHA-256

- 20:42:20 debug/mediadeka.exe
  FB8572E27CC14E4A8A22C1000AF079A7598CD66125BEFA96E558C4E9229FED90
- 20:42:34 debug/examples/capture-window.exe
  9D8270D2BE11EB855EB528AC1E1A91DD38E3414A68BD8A89292389A1D8A88FB6
- 20:42:38 C:/Users/starsinc/Downloads/Mediadeka-Windows-x64-library-sync-db3416ae.zip
  C5967E453A8FFBEE7043DAD3005E9FBDACF62DD5A22CB882A89F0AAA214AD69A
- 20:43:13 app2/target/debug/build/mediadeka/818bd2947b1686d3/out/mediadeka-818bd2947b1686d3.exe
  05EAFFC1107FB404B9B0127680B27EC5452BEA6E4D8B044FBE77A8C8F0C3F6C9

Loopback на рабочем дереве проверил потерю ответа о создании,
отложенное подтверждение, защиту после отказа второго пакета и суточный
Retry-After в новом процессе без выхода в сеть. Целевой набор дал
235 успешных, 18 пропущенных. После него ограничено ожидание аудио.

Ветка feature/library-sync, объединение 300689b9. Проверки Windows из
app2, CARGO_TARGET_DIR target/library-sync, CARGO_BUILD_BUILD_DIR target,
--locked --features capture,embedded-dxbc. Запускать только в одном
процессе при явном разрешении владельца на подключённую пару аккаунтов.
До 13 декабря 2026 19:56 UTC+4 действует наблюдавшийся Retry-After.
Учитывать более поздние ограничения. Профиль для копирования задаётся
через MEDIADEKA_MIX_SOURCE_PROFILE, исходный путь %LOCALAPPDATA%/Mediadeka/app2.

- transfer::tests::acceptance::live_dry_run читает лайки и показывает
  число точных, неоднозначных, отсутствующих, имеющихся и совпадающих
  по идентификаторам записей. Снимок liked в SQLite содержит только 123
  строки Spotify, в журнале сохранён 121 результат поиска. Для проверки
  именно 125 треков требуется актуальный снимок. Без разметки нет оценки
  доли верных ответов во всей группе автосопоставлений.
- transfer::tests::acceptance::live_private_transfer с
  MEDIADEKA_TRANSFER_TEMPORARY=1 также выполняет dry-run. Запуск одного
  этого теста через cargo test --lib с фильтром и -- --ignored --exact
  --nocapture достаточен для общего прогона. Проверить разрешённую пару
  и отсутствие других активных тестов. При изменении состава коллекции
  отразить фактический размер. Тест создаёт приватный набор Spotify с
  повтором, переносит его в Яндекс и обратно, сверяет повторное выполнение
  и удаляет только созданные им объекты. При ограничении на очистку
  зафиксировать остатки для отдельной сверки. Лайки тест не меняет.
- Нативные изменения Playlist v2 в Sonora требуют собственного клиента.
  Для текущей сессии Mediadeka право на запись через него не установлено.
  Используются Web API и действующие проверки. Нет независимого ревью,
  полный CI и интеграция в main не запускались.

## TIM-154, TIM-141 · Общая ветка · 12 декабря 2026

В feature/library-sync на cdde93ff включена feature/intelligent-playback
0d2e243a. Совмещены оба журнала работы. Единственный конфликт был в этом
файле. Приёмка объединённого кода продолжается, main 5a280f04 без изменений.

## TIM-154, TIM-155, TIM-119 · Источники Spotify · 12 декабря 2026

Кандидат 363454eb25278b04fb650aebbf9568f76b067538. До сборки git status
--porcelain пуст. Windows x64 dev, --locked, capture,embedded-dxbc.
CARGO_TARGET_DIR C:/git/mediadeka-open/app2/target/library-sync.
Время UTC+4 и SHA-256 по файлам

- debug/mediadeka.exe 20:15:28
  D76DA3C46F6B5776FB72E4D39EBE884C2F19940E3AEB7F600A92BAB051AE55C4
- debug/examples/capture-window.exe 20:15:34
  250803835F7D8B90572115989737B0D8CBC9F6E72D6BBC0B507BF0E54F559CE0
- C:/Users/starsinc/Downloads/Mediadeka-Windows-x64-library-sync-363454eb.zip
  20:15:38 6477D8ABA456748EE3BCE411F70B84439E1FE32F51666469170E8A24E3B25FAA

Хеши распакованного архива сверены. Повторный запуск тех же тестов на
чистом дереве дал 163 успешных и 7 пропущенных. Тестовый exe из
app2/target/debug/build/mediadeka/818bd2947b1686d3/out собран до коммита
в 20:13:41, 3610434365416E614C620B080AF58027B36A42B4C96AED550BEBC42B0726BD46.
fmt, docs, comments, architecture и gui прошли. Снимки workspace13/transfer,
проверен preview.png на 2 050 строках. Независимое ревью не проводилось.

База 788e728f, feature/library-sync. Сравнение Sonora 4d21c72b и разделение
маршрутов источника и назначения описаны в [транспорте](integrations/http-transport.md).
Проверки рабочего дерева с capture,embedded-dxbc прошли, 163 успешно,
7 пропущено, Clippy --all-targets с -D warnings. Сценарий loopback
проверяет приватность и описание при создании, запись 100 + 1 и возврат
в Яндекс Музыку. Нативные позиции и ревизии проверены на фикстурах.
Живые чтение через новый маршрут и запись требуют приёмки после истечения
Retry-After 13 декабря в 19:56 UTC+4. До этого запросы не повторять.

## TIM-154, TIM-155, TIM-119 · Интеграционный кандидат · 12 декабря 2026

Ветка feature/library-sync, исходная ревизия 20f8004d, main 5a280f04,
merge f5db345e. Сохранены Editorial Glass, маршрут переноса, схема 71 и
цепочка 00ca4780 → 47d52c30 → bddd63d4. Последний коммит этой цепочки
фиксирует живую проверку. Владелец исключил субагентов, полный CI и
слияние в main. Дополнительного независимого ревью этой интеграции нет.

Код fc4652c42dafabb3d0261f4773df7f8ae4885630. Перед сборкой git status
--porcelain пуст. Windows x64 dev, --locked, --features capture,embedded-dxbc,
CARGO_TARGET_DIR C:/git/mediadeka-open/app2/target/library-sync,
build-dir C:/git/mediadeka-open/app2/target. Время UTC+4 и SHA-256:

- debug/mediadeka.exe 20:00:05
  8D3770B125D7016A2F388E8929807CB1CC3A22C930A47568A5E0C67CC558B9ED
- debug/examples/capture-window.exe 20:00:16
  E78A71FF8AB79EBA0DA58904E483D3FCCDD7A62F034926ED8B00DE7927B57701
- build-dir/debug/build/mediadeka/818bd2947b1686d3/out/mediadeka-818bd2947b1686d3.exe 19:58:43
  CC1B578639EB815E64BCF64710BF9B4E189E387BF57048D3C2E903D87CDD29B7
- Downloads/Mediadeka-Windows-x64-library-sync-fc4652c4.zip 20:02:05
  59741D6479E476659D1000FB262E1804179BA6A0739EF02E6CBDC0635A4EE1A3

161 тест прошёл, 7 проигнорированы. Loopback проверяет 101 позицию туда
и обратно, 429 при создании и вставке, потерю ответа, ревизии, защиту от
повторной записи, восстановление паузы на сутки. SQLite обновлена с 68,
69 и 70 на 71 в изолированных профилях. Пройдены fmt, clippy --all-targets
-D warnings и xtask quality --docs --comments --architecture --gui. GPUI
workspace11/transfer и transfer-150 (800 × 400 DIP), workspace12/transfer
(1280 × 800 DIP) прошли с 2 050 строками.

Отдельные живые проверки на промежуточных ревизиях, включая рабочее дерево,
использовали копии профиля. Реальные лайки не менялись. В merged-read.log
Collection v2 вернул 125 лайков Spotify, Яндекс Музыка 439. Список плейлистов
Spotify получил 429 с паузой 22 с. В merged-temp.log создание получило 429
с паузой 35 с, приватный список Яндекса проверен и удалён. Два запуска с
поиском прервались до создания из-за тайм-аутов Spotify. В retry-create.log
изолированный POST создания после ожидания 40 с получил QUOTA_EXCEEDED
с паузой на сутки. До живой вставки в Spotify не дошли. Пауза тестового
процесса не записывалась в личный профиль. Не проверять Spotify Web API до
13 декабря 2026 19:56 UTC+4. Затем проверить создание, вставку и очистку
на приватной коллекции. [Срок и остаток проверки](USER-ACTIONS.md#перенос-и-синхронизация-tim-154).

## TIM-154, TIM-155, TIM-119 · Рабочая область переноса · 12 декабря 2026

Ветка `feature/library-sync`, база `bddd63d4`. Интегрированы отдельный маршрут,
четыре раздела, виртуальные списки, поиск, разбор спорных версий с клавиатуры,
журнал результатов и повторная сверка. После ревью добавлены проверка общих
исполнителей и блокировка записи до сохранения решений. Проверки Windows
в `app2/target/library-sync` с `capture,embedded-dxbc` используют синтетические
данные и loopback. Живая проверка квоты Spotify для плейлистов остаётся открытой.

Итоговый код 756b8c3cfee31c12237d52294bd842cd0ca3f79b, перед приёмкой
git status --porcelain пуст. Повторное ревью подтвердило исправление отчёта
при остановке. GitHub Issues дополнительно не создавались. 59 целевых тестов
прошли, 2 живых пропущены. fmt, clippy --all-targets -D warnings, xtask
quality --docs --comments --architecture --gui прошли. Полный CI не запускался.
[Нативная проверка](quality/visual-matrix.md#перенос-и-синхронизация).
Повторить на действующих аккаунтах замер доли ручного выбора и запись
тестовых плейлистов после восстановления доступа к Spotify Web API.

Windows x64 dev, --locked, CARGO_TARGET_DIR C:/git/mediadeka-open/app2/target/library-sync,
build-dir C:/git/mediadeka-open/app2/target. Время UTC+4 и SHA-256:

- debug/mediadeka.exe 19:37:28
  302B746775E1E4F5B3486BD9E279316D991B0067754CE7DBCFD582BDB670A8AE
- debug/examples/capture-window.exe 19:37:30
  DF45315AFDAC644C5D53E20ADA7E798B46BAED0E4954C55EF80E82914EDED4B1
- build-dir/debug/build/mediadeka/555ffc29b4075517/out/mediadeka-555ffc29b4075517.exe 19:36:48
  19DF1A99E76EC5E8F944E5F2D524D06241C84722E1DF320B0119B64C8EC803A8
- Downloads/Mediadeka-Windows-x64-workspace-756b8c3c.zip 19:37:48
  08AC08175E14E784EE0D39F77228206B86B57ECE6C76BDB6EB71DF5BF780445B

## TIM-154 · Spotify Collection v2 · 12 декабря 2026

Код 47d52c300a785514aaec3b680b9074d35af7d953, чистое дерево, Windows,
--locked --features capture,embedded-dxbc, C:/git/mediadeka-open/app2/target/library-sync.
После тайм-аута первого чтения на 00ca4780 ограничили ожидание client-token
и добавили одну повторную попытку только при тайм-ауте страницы.
На 47d52c30 live_roundtrip прошёл за 11,19 с. Оба изменения HTTP 200,
статус обновился после каждой записи, исходный список 123 ID восстановлен,
метаданные 123, поиск 10. Логи round.log, spotify-tests.log, cl.log, build.log.
SHA-256 относительно app2/target, время UTC+4:

- debug/build/mediadeka/555ffc29b4075517/out/mediadeka-555ffc29b4075517.exe 18:56:43
  68C7C529EAAA55C6F99B1FB23BB984673BD3E659B648FF608C06C806CBE25875
- library-sync/debug/mediadeka.exe 18:57:13
  EE4CAA7D9014F42C0A5EBF9685A0C9C92CB1FC3682C89B3726060216D664674A

База feature/library-sync 23996cdb. Ветка codex/TIM-154-spotify-quota.
Кнопка лайка, массовая отправка и сверка сохранённого профиля используют
[Collection v2](integrations/http-transport.md#массовый-перенос-spotify-и-яндекс-музыки).
Временная отметка через адаптер переноса и снятие через адаптер кнопки
прошли на промежуточной сборке. После очистки 123 ID совпали в том же порядке.
Целевая выборка после добавления кэша 49 passed, 6 ignored. Clippy all-targets
-D warnings и повторное независимое ревью пройдены. Плейлисты ещё зависят
от Web API.

Spotify Desktop 1.3.13.2972. REA CLI 3.2.1, статический анализ модуля
pip-mini-player-snapshot.js, ev_7b10d8077fc0e42dd6e0f623c940acee6de835286b4d093dbf41d0c97d0faf28.
В JS есть ссылка на LibraryAPI. Общий анализ бандла не дал читаемого
результата, нативный провайдер REA недоступен. Отдельный статический поиск
в Spotify.dll (SHA-256 00647D73D379D6945B9E76200ABAAD6C39D49635235C889D8B7CECE22116E8B5)
обнаружил collection/v2/write и spotify.collection.proto.v2.WriteRequest.
Поля сверены с collection2v2.proto из закреплённого 24495faf.
Сеть проверена из Mediadeka. Вызовы самого Spotify Desktop не перехватывались.

## Перенос и синхронизация · 12 декабря 2026

[TIM-154](https://linear.app/timofey-argus/issue/TIM-154), TIM-155, TIM-91, TIM-70, TIM-73, TIM-190 и TIM-119 в In Review.
Отдельный GitHub Issue не создавался. Linear отклонил новую карточку из-за
лимита рабочего пространства. Критерии регулярной сверки внесены в TIM-154.
В feature/library-sync от origin/main 1448a2a9 объединены ветки движка,
адаптеров и GPUI. Код 7076955367d39bc4080c21338361e1931a21a308, git status --porcelain
пуст. Независимое ревью пройдено после исправлений повторной записи при
смене ревизии и сохранения обновлённого сеанса при занятой SQLite и выходе.
[Контракт](integrations/provider-contract.md#перенос-и-синхронизация) ·
[Транспорт](integrations/http-transport.md) · [Журнал](persistence/database.md).

Windows, dev, --locked --features capture,embedded-dxbc, CARGO_TARGET_DIR
C:/git/mediadeka-open/app2/target/library-sync, build-dir app2/target.
Относительно app2/target, время UTC+4 и SHA-256:

- library-sync/debug/mediadeka.exe 18:41:17
  556C2F534B2B7D4473CCB049276CBAD963CE66E378B0D9786DB3906A849AC7EE
- library-sync/debug/examples/capture-window.exe 18:41:26
  23D81B1DCAEBCF665AC3212995AA4FFD8120E94D9A9523838A39C7DFAF5FC62C
- debug/build/mediadeka/555ffc29b4075517/out/mediadeka-555ffc29b4075517.exe 18:40:38
  DF4CE489AC83531819B166C119599FF7494FEB36CD92361A259CE55261CC6E1B

Целевая выборка 58 passed, 3 ignored (library-sync/final-tests.log).
Отдельно пройдена миграция копии 70 → 71, сохранены 2 аккаунта и 413 снимков.
Clippy --all-targets -D warnings, fmt и xtask quality --docs --comments
--architecture --gui. Нативные сценарии на фикстурах при 100% и 150%
прошли, снимки и деревья доступности в library-sync/qa5/transfer и transfer-150.

Сетевые проверки на промежуточных незакоммиченных сборках
205E440AF308624A40B9DA7FB566D12BB08B63F2120C098015345BB55557F281 и
C62639A9880F2F514BF2542DC81BEA4E8522B2D43102A0260AEBEDBAA7A2DB7C.
Яндекс вернул 15 плейлистов и 439 лайков. Проверены временные приватные
списки, имя, описание, вставка A B A и очистка. Оба общих сетевых теста
остались красными из-за Spotify 429. Запись лайков на реальных аккаунтах
не выполнялась. Далее [живая приёмка](USER-ACTIONS.md#перенос-и-синхронизация-tim-154).
PR в main и итоговый CI волны не запускались.
## Intelligent Playback & Source Resolver · 2026-12-12

Ветка `feature/intelligent-playback` от `5a280f04`. Основной исполнитель
отвечает за резолвер и интеграцию, Playback Engineer за очередь, GPUI Engineer
за настройки и индикацию. Linear TIM-70, TIM-92, TIM-73, TIM-189, TIM-170,
TIM-186, TIM-141. Отдельного GitHub Issue для этого среза нет.
Изменения [резолвера](media/desktop-sound.md), [очереди](media/audio-pipeline.md#подготовка-следующих-записей)
и [лимитов](cache/architecture.md) проверены на `ebd9e975` с чистым деревом.
После исправлений независимое ревью планировщика и резолвера на `8b2e0246`
и дополнительного изменения состояний и проверки кандидата на `ebd9e975`
получило APPROVED.

Из `app2` прошли `cargo fmt --all -- --check`,
`cargo clippy --locked --features capture,embedded-dxbc --all-targets -- -D warnings`
и `cargo xtask quality --architecture --gui --docs --comments`.
Целевая выборка библиотеки по playback, music::sound, storage::sound_preferences,
providers::transport и UI звука, текстов и предзагрузки — 222 passed, 42 ignored.
Отдельно прошли `queue_transition_measurement`,
`spotify_queue_uses_confirmed_yandex_audio_once` и
`windows_uncensored_playback_keeps_queue_and_falls_back` с изолированными
профилями, libmpv/null и локальным HTTP. Две ссылки получены до первого Next,
музыкальный поток открывается при переходе. В тесте Spotify → Яндекс
сохранены исходная запись, плейлист и идентичность лайка. Событие старта
указывает Яндекс. Проверены отказ, подтверждённая замена и ручной выбор.
Нативные проверки `capture-window --fluid-glass <каталог> --player-layout`
и `--uncensored-settings <каталог>` сохраняют PNG и A11y в
`target/layout-ebd9` и `target/settings-ebd9`. Проверены размеры 1920 × 1080,
1100 × 700, 800 × 400 при 100% и 800 × 400 при 150% для плеера.

Windows 11 Pro 26200, Ryzen 7 9700X, 32 ГиБ, Rust 1.100.1, debug,
`capture,embedded-dxbc`. Каталоги под `C:/Users/starsinc/.codex/worktrees/` —
`intelligent-baseline/mediadeka-open` и `intelligent-playback/mediadeka-open`,
в каждом собственный `CARGO_TARGET_DIR=target` от корня worktree.
Бинарь теста `target/debug/build/mediadeka/83887292ff7a7404/out/mediadeka-83887292ff7a7404.exe`.
SHA-256 итоговой сборки `083E8DB9B230B6F66C08E2DE46C31E3C765EAF9AE0C86DE3117A9276DB6EA361`,
`target/debug/examples/capture-window.exe` — `265CDD67AE9D45761B4A53D6BC13D93BBEC0B9D799261D21CC70574432D7AC6A`.
SHA-256 libmpv-2.dll `88C13C8A806195706918FC1C5ECFBCD466E3590A527F567BF479CCD081903DD0`.

### Замер очереди TIM-141

База `5a280f04` с незакоммиченной тестовой инструментализацией
(`target/measurement.patch`, после замера снята), SHA-256 теста
`D98A558B34A4FFFA674AB7BD9B7E7704109AEEA88A53ABB1F7566EA1F8EA8D3D`.
После изменений — чистое дерево `8b2e0246`, SHA-256
`89BE34299881B7D6C1FD997485B43736A504450C6CC641F149D59D3ACF970891`.
В каждом worktree `target/measure.ps1` и журналы `target/measure/1.log`–`5.log`.
Пять новых процессов на вариант, WAV 5 с, затем два FLAC через Yandex
loopback. Команда Next после 0,8 с позиции. Опрос каждые 20 мс.
Медиана десяти переходов — среднее пятого и шестого значений после сортировки.

| Показатель | База | После |
| --- | ---: | ---: |
| Next до Playing с ненулевой позицией, мс | 131,5 | 131,5 |
| Внутренний time_to_sound_ms, медиана | 95 | 91,5 |
| Медиана пика рабочего набора процесса, МиБ | 46,92 | 46,81 |
| HTTP-запросы за запуск | 6 | 6 |
| Байты тел HTTP-ответов за запуск | 135 894 | 135 894 |

Различия не доказывают ускорения. Сетевой счётчик исключает заголовки и
служебный трафик. Выход null не измеряет паузу на физическом устройстве.
Не проверены живые аккаунты, параллельная синхронизация реальной коллекции,
серверная статистика и большой каталог. Следующий шаг — проверить эти сценарии
на изолированных профилях перед интеграцией волны. PR в main и полный CI
не запускались. Карточки Linear обновлены без закрытия.

## «Для вас» · 2026-12-12

Дополнение к Editorial Glass по снимку владельца, контекст TIM-124, без
отдельного Issue, PR или CI. Ветка `feature/design-refinement`, начало
`7e4133cf`, реализация `02d2af31`.
На `ca5f8660cd566352d9262a61c5e81ec31dfcddd8` исправлена потеря фокуса
переключателя при переносе между шапкой и страницей. Повторное ревью
этого изменения получило APPROVED.
Настройка персонализации перенесена к заголовку при достаточной ширине.
Появились блок микса, краткая очередь и адаптивные обложки сервисов.
Контракт в [режимах главной](gui/musicscope-ux.md#режимы-главной).

Сборка Windows из рабочего дерева перед коммитом. Ранее запущенный
`target/debug/mediadeka.exe` оставлен без изменений. Для той же рабочей
копии `CARGO_BUILD_BUILD_DIR=C:/git/mediadeka-open/app2/target`,
`CARGO_TARGET_DIR=C:/git/mediadeka-open/app2/target/editorial/for-you`.
Команда `cargo build --locked --features capture,embedded-dxbc --bin mediadeka --example capture-window`.
Время +04 и SHA-256 файлов в новом каталоге:

- `debug/mediadeka.exe`, 17:44:51,
  `4C4DE0531051FCA29BCDC839201DE70251FDC28485600D9E40766D9A02879C34`.
- `debug/examples/capture-window.exe`, 17:46:02,
  `7DD825B525246319C0DA2DC8059DD07AC6CA16A897C9BC97F412777398535A69`.

В `app2/target/editorial` журналы `you-tests4.log` и `you-clippy5.log`.
Из 96 тестов главной, плеера, панели, локализации и рекомендаций 92 прошли,
четыре с данными реальных профилей не запускались. Clippy со всеми целями,
`capture,embedded-dxbc` и `-D warnings`, fmt и проверки архитектуры, GUI,
комментариев и документации прошли. `cargo check --locked --features embedded-dxbc --bin mediadeka`
завершился с шестью предупреждениями об unused и dead code в неизменённых
файлах (`you-check5.log`). Изолированные прогоны `you5/{wide,combined}` и
`you4/listening` завершены с кодом 0. Преждевременная повторная активация
в стенде устранена ожиданием доступного действия Click после записи. [Кадры и границы проверки](quality/visual-matrix.md).
Полная приёмка с личными профилями и CI волны остаются открытыми.

## Editorial Glass · 2026-12-12

Локальная ветка `feature/design-refinement`, начало `b109a9a8`. Связанный
контекст TIM-124, отдельные GitHub Issue и PR для этого запроса не создавались.
Публикации и волнового CI не было. Изменения приложения заканчиваются на
`107bae759b6b3a242c35a473ade0e33f884827a6`. Повторная независимая проверка
исправлений подтвердила доступность локальных файлов, новую опорную строку
Shift после поиска и разбор PCM/Float WAV.

Главная ставит Wave, продолжение и историю перед блоками сервисов.
У исполнителя есть вкладки и условная колонка, у альбома сокращённый
треклист. Коллекции получили портреты и группировку. Навигация меняет
ширину в рамках окна, панель плеера объединяет инструменты.
Обновлены свет, типографика, фильтры, выделение и сохранение ширин.
Миграции 69 и 70 добавляют представление артистов и геометрию плейлистов.
Источники объединяются только по подтверждённым связям. При неизвестном
кодеке, включая сетевые записи без сведений о формате, качество не выводится
из расширения или названия.

Windows, AMD Radeon RX 6600M / Radeon Graphics 32.0.21036.18. В корне
`C:/git/mediadeka-open/app2/target` выполнены локальные сборки
`cargo build --locked --features capture,embedded-dxbc --bin mediadeka --example capture-window`.
При сборке дерево было незакоммиченным, профили изолированы,
`MEDIADEKA_LOCALIZATION_CAPTURE=1`. Журналы находятся в `editorial/`.

- `debug/mediadeka.exe`, 17:13:41 +04, SHA-256
  `C8E1DC59225FA27FE0E97BA8353C69F33050089F13ECD5002A22FD3AE1EC0F30`.
- `debug/examples/capture-window.exe`, 17:13:46 +04, SHA-256
  `4CEA05D2DFC926A4190E20DBD0089EC3F4259546FC72B36F676269B36C379498`.
  Прогоны `final12/{combined,details,player,catalog}` завершены с кодом 0.
  Сводка и ограничения в [матрице](quality/visual-matrix.md).
- `tests17.log` содержит 293 успешные целевые проверки, 34 игнорируемые
  проверки отделены от обычного запуска. `clippy19.log` подтверждает
  `cargo clippy --locked --features capture,embedded-dxbc --all-targets -- -D warnings`.
- `local17.log` подтверждает `local_playlist_actions_work_at_both_window_sizes`
  в отдельном процессе с `MEDIADEKA_NATIVE_E2E=1`. При синхронном исполнении
  тест сам блокировал транзакцию. Фикстура сохраняет кэш тегов до окончания
  проверки и ждёт фоновую запись после выбора файлов.
  `editorial/local17/mediadeka-818bd2947b1686d3.exe`, 17:21:43 +04,
  SHA-256 `114C1966EED0511550045950FA2A77B5E0F68C91E13FE6BB65258D6259ADFB6C`.
- `debug/examples/capture-window.exe` после правок сценария медиатеки,
  17:25:32 +04, SHA-256
  `A7E1B01E2AF4FD9932A65FE307C9C66A18C26703566CC89D23F230A41B3B5F38`.
  В `final19/tracks/1500x850` проверены меню очереди, источники, снятие лайка
  с сохранением файлов плейлиста и поиск. Для обновления локального
  плейлиста стенд перечитывает изменения лайков перед заменой файлов
  и ждёт смены представителя записи перед чтением числа строк.
  `--library-stage4` завершился с кодом 0. На 1500 × 850 и 800 × 400
  подтверждены членство 0 → 1 → 0 и смена плейлиста. На широком экране
  проверено добавление двух записей без повторных копий.
- `cargo fmt --all -- --check` и `cargo xtask quality --architecture --gui --docs --comments`
  прошли. Перед интеграцией остаётся полная визуальная матрица и CI волны.

## Короткое окно и проверка мини-плеера · 2026-12-12

Продолжение TIM-124, ветка `feature/design-refinement`, база `3dd80de2`.
На `e9453435` исправлены шаг навигации и пустые вкладки медиатеки.
В `f908a8a248f98b66da1a187d22ee1884178e0b39` добавлено отключение рамки
X11 без композитора. На `9d0b8440769a9363a3ba8ce4aa20d136b0b256ea` изолирована
сеть двух сценариев поиска. Независимое ревью этого диапазона прошло
после исправления замечания о доступности внешних каталогов.

Дерево перед проверками Git чистое. Windows и параметры сборки как ниже,
путь от `C:\git\mediadeka-open\app2\target\refine\continued`.
Временные профили, синтетические данные, `MEDIADEKA_LOCALIZATION_CAPTURE=1`.
Время местное, хеши SHA-256.

- `../../debug/mediadeka.exe`, 03:04:26,
  `3E53C5DC6A2108600E43B6F0D904D3CAD9D2568BC678706F0AC646EC675854AC`.
- `f908a8a2/capture-window.exe`, 03:04:26,
  `0B81648864FDEF29ECA3A27BA808E142B45704D86C4365F92CC8970144DDC8E3`.
  Прошли `--mini-player` (три режима, закрепление, перезапуск, 100% и 150%),
  `--home` (empty, skeleton, fresh, combined), `--login-ux`, история,
  `--catalog-ux --compact` и полный `--settings` (1920 × 1080 при 100%,
  800 × 400 при 100% и 150%). Отмена и подтверждение очистки прошли,
  очередь, фокус и профиль сохранены. Сравнение пустых треков в
  `audit/catalog/800x400/library-tracks.png` (промежуточный кадр до исправления)
  и `f908a8a2/catalog/800x400/library-tracks.png`.
- `9d0b8440/capture-window.exe`, 03:06:38,
  `4FB4051E5D7EDD96BE73D4618FE60A2F5A545AC5210B6AAA7558479E5F207B9F`.
  Пустой и ошибочный поиск прошли на обоих размерах. Пройдены fmt,
  Clippy для всех целей с `-D warnings`, архитектура, GUI, docs и comments.
- Тестовый файл `9d0b8440/mediadeka-818bd2947b1686d3.exe` собран на
  `f908a8a2` в 03:05:41, хеш `A87DCD4E00D884F0570E95219F839C8EFC0BE527F3C1261CC3BD02EC277FE613`.
  В `unit.log` 186 успешных тестов и 10 игнорируемых. Отдельно прошли
  проверка очистки каталога в Settings и четыре сцены артиста с перезапуском
  (`9d0b8440/artist.log`, `audio_output=null` после размещения libmpv рядом
  с тестовым файлом). Обновление альбомов с `MEDIADEKA_NATIVE_E2E=1`
  сохраняет первую строку и позицию после прокрутки на всех трёх размерах.

Проверка поиска для `7205d361c6eb9633a15ff47a208952510cd0e992`, ревью APPROVED.
При возврате из подключения раньше оставался адрес без действий.
Добавлена явная команда проверки ссылки, сохранён запрет автоотправки.
Два нативных теста сами включают рабочие пулы в дочернем процессе.
Синхронный тестовый режим приводил к тайм-ауту ожидания альбомов.

- `../../debug/mediadeka.exe`, 03:19:08,
  `D1300001040887B6219662EAB6C6273BCB57D7E49E680E527810BBD1DAC9077A`.
- `7205d361/capture-window.exe`, 03:19:14,
  `DC3D095A8D7116E16A6FE14272FF66373CD9A66032B561E8DD3D4DFBE01F931E`.
  Повторены пустой поиск, ошибка, компактная медиатека и переключение
  мини-плеера при 100% и 150%. В `7205d361/layout` 18 пар PNG и A11y
  на шести конфигурациях размеров окна и DPI.
- `7205d361/mediadeka-818bd2947b1686d3.exe`, 03:18:05,
  `07F161363CAF7A69A3E62205AAA802BF8ECDB62F469B2807F9178F6F0D4A43BC`.
  Cargo переиспользовал сборку перед фиксацией тех же исходников.
  В чистом дереве прошли 186 целевых тестов (10 с ignore пропущены),
  fmt, Clippy и четыре проверки xtask. Отдельно проверены альбомы и переход
  из поиска в настройки SoundCloud, Escape, возврат к исходному URL, ответы
  локального сервера 503/200 для альбома и 401/200 для плейлиста.
  Артефакты в `7205d361/{unit.log,refresh,sound,clippy.log}`.

Итоговая ревизия `3016197cdd20014aaa74e8517d6e41812071ab93`, APPROVED.
На 150% в широком и компактном мини-плеере два шрифтовых значка
смещались вниз на 8 физических пикселей относительно крестика.
Векторные значки используют ту же сетку. По границам видимых пикселей
разброс центров по Y равен нулю во всех шести сценах. Замер по красному
каналу выше 120 в области глифов, см. `{7205d361,3016197c}/mini/axis.json`.
На итоговом коде прошли 186 тестов (10 с ignore пропущены), fmt, Clippy
и проверки архитектуры, GUI, документации и комментариев.

- `../../debug/mediadeka.exe`, 03:23:15,
  `FD8BB0F9852AF8C1F380EBC16A514A2760942808E4C5382A89E094445586AE7D`.
- `3016197c/capture-window.exe`, 03:23:16,
  `A78717ACD926F694E91AFC4204B6BC7374F61B334A2794D271340EC8BBA121C5`.
  Повторены `--mini-player`, DWM, перетаскивание, изменение размера и перезапуск.
- `../../debug/build/mediadeka/818bd2947b1686d3/out/mediadeka-818bd2947b1686d3.exe`,
  03:23:57, `D63649E433E22B86D4E41CC14488779EFC050562AACD7C43DCA84421F478C8CB`.

Linux, Ubuntu 24.04 в WSL, Xvfb и программный рендеринг Mesa.
Дерево app2 сверено с архивом `3016197c` с учётом окончаний строк.
`--locked --features capture --bin mediadeka`, 03:23:29,
`/var/tmp/md-fluid.7UnInwD2/target/debug/mediadeka`,
`96DB9FD80378A1403102806C59F703BCCD3D9A2B62096180F145B0B320CC082B`.
ALSA направлена в null, PulseAudio и PipeWire изолированы, воспроизведение
не запускалось. Сборка выдала три прежних предупреждения об unused и dead code.

- X11 с Openbox без композитора. До исправления рамка 1/1/20/5,
  после — 0/0/0/0 во всех трёх режимах при 100% и 150%. Окно растянуто
  за угол на 57 × 43 пикселя. Логи `linux/3016197c/{1,1.5}/geometry.log`.
  Реакция других менеджеров окон на обновление подсказки после показа
  зависит от их поддержки `_MOTIF_WM_HINTS`.
- Wayland, Weston, 100%. Все три режима открылись без системной шапки.
  Кадры и протокол в `linux/wayland/3016197c/1`. Нативная приёмка
  macOS, физические мониторы с разным DPI и CI волны остаются открыты.
  Публикации и изменения статуса TIM-124 не было.

## Окно мини-плеера · 2026-12-12

Ветка `feature/design-refinement`, ревизия
`d91a1eb0363d8f255fb144d6e2479ea1d084c16f` после `6d3d5714`.
Проверка из чистого дерева на Windows 11 с теми же параметрами сборки
и изолированным бесшумным профилем, что в разделе ниже. Пути указаны
относительно `C:\git\mediadeka-open\app2\target`.

- `debug/mediadeka.exe`, 02:45:20, SHA-256
  `99720126C7FB91F6F546EEA7DBA96D78002EC6D994BB9D8A5853CCBDEF66A5D8`.
- `debug/examples/capture-window.exe`, 02:45:26, SHA-256
  `8ECBFF947EA0A07193940C0F8DD6F061C3CBAD445C27EAD57A9C18D1B3ACDC01`.
  Копия с тем же SHA-256 в `refine/d91a1eb0`.
- `refine/d91a1eb0/player.log` и `player/mini-*` подтверждают
  [контракт мини-плеера](gui/desktop-controls.md). В широком, компактном
  и минимальном режимах при 100% и 150% DWM принял отключение рамки,
  верхний отступ равен 0, ответ на перетаскивание равен `HTCAPTION`,
  на изменение высоты равен `HTTOP`. Размеры и начало координат сохранены.
  После перезапуска восстановлены минимальный режим и закрепление.
- Независимое ревью завершено. Код macOS проверен по API закреплённой версии
  GPUI и AppKit. Проверка Linux выполнена позже, см. раздел выше.
- Прошли 113 целевых тестов (8 с `ignore` пропущены), fmt, Clippy
  с `-D warnings`, проверки архитектуры, GUI, графа документации и комментариев.
  Логи в `refine/mini-final-unit.log`, `refine/mini-final-clippy.log`,
  `refine/fmt.log`, `refine/quality.log`.

## Визуальная доработка Fluid Glass · 2026-12-12

Локальная ветка `feature/design-refinement` от `1448a2a9`. Объём связан
с TIM-124 (In Review), отдельный Issue и PR для этого изменения не открыты.
В `b6200cd6` унифицированы вкладки, рейка, команды и настройки, упрощены
материалы и добавлены разделы исполнителя. В `6d3d5714` скорректированы
контраст выбранного пункта, очередь при 800 × 400, фокус после возврата,
рифление на стыке и запуск визуальных проверок. Повторное независимое
ревью не выявило блокирующих замечаний. Контракты описаны в
[навигации](gui/navigation.md), [взаимодействии](gui/interaction.md)
и [визуальной матрице](quality/visual-matrix.md).

При локальных проверках владельца звук на физические устройства не выводить.
На Windows для воспроизведения использовать изолированный профиль, сборку
`capture,embedded-dxbc` и `MEDIADEKA_LOCALIZATION_CAPTURE=1` до запуска
процесса и его потомков. Убедиться, что libmpv возвращает `current-ao=null`.
Не запускать сценарии аппаратного выхода и WASAPI. Системную громкость
и настройки пользовательского профиля не менять.

Проверена ревизия `6d3d5714671113f9c397c530917fb3bf0e871ccd`,
`git status --porcelain` пуст. Windows 11 Pro 10.0.26200, GPUI/D3D11,
Radeon Graphics и RX 6600M, драйвер 32.0.21036.18. Сборка dev с
`--locked --features capture,embedded-dxbc` в
`C:\git\mediadeka-open\app2\target`. Артефакты и SHA-256 приведены
относительно этого каталога.

| Файл | Время сборки 12 декабря | SHA-256 |
| --- | --- | --- |
| `debug/mediadeka.exe` | 02:33:53 | `123E372C42499D3812744E2F52DB1DF1D00F5CA65958A105E8AF2932115FB014` |
| `debug/examples/capture-window.exe` | 02:33:55 | `CE9A62583F52B4561E4260079AE5625CE983AABD8B9600106D2431D07ACA4D37` |
| `debug/build/mediadeka/555ffc29b4075517/out/mediadeka-555ffc29b4075517.exe` | 02:34:54 | `C7C67A3B4EC999079C2BE30C4A1B3E19C3A78C681E9C3838C13710EE1EC8A1DF` |

- `cargo fmt --all -- --check`, Clippy для всех целей с `-D warnings`,
  `cargo xtask quality --architecture --gui --docs --comments` и 107
  целевых тестов прошли. Пропущено 8 тестов с `ignore`. Логи в
  `refine/{fmt,clippy,quality,unit-final}.log`. Совпадение встроенного
  DXBC с HLSL проверено. FXC 10.0.26100.0 выдал предупреждение X4000
  в `shade` при генерации пиксельного шейдера.
- В `refine/6d3d5714` сохранены результаты `--settings-layout` (18 пар
  PNG и дерева доступности), `--controls` и `--listening-tabs --high-contrast`
  при 800 × 400. Проверены ось значков, видимость заголовка и зазор до
  полосы прокрутки. Раскладки настроек проверены при 800 × 400 в 100%,
  125% и 150%, при 1280 × 720, 1440 × 900 и 1920 × 1080 в 100%.
  Масштаб задан через WM_DPICHANGED. Физические мониторы с разным DPI
  в эту проверку не входят.
- `refine/6d3d5714/artist.log` и `artist/*/result.json` подтверждают
  `native_unified_artist_profile` в четырёх сценах и после перезапуска.
  В логе воспроизведения `audio_output` равен `null`. При возврате
  из отфильтрованных релизов восстановлены прокрутка и фокус. Возврат
  с одновременным изменением ширины окна проверен по коду.

Промежуточные прогоны из рабочего дерева до фиксации кода хранятся отдельно.

- `refine/panel` содержит `--queue-motion` при 1920 × 1080 и 800 × 400
  (100% и 150% на минимальном окне), `--details` при 800 × 400.
  SHA-256 `capture-window.exe` равен
  `56114EB21B35FBB01BB55A43FA7CFB835845F8DB96BFDA772AA073B11EAD1D97`.
  Ранее в одной из попыток на альбоме верхняя полоса попала в разрыв
  между строками. Повторный запуск прошёл с исходным порогом затухания.
- `refine/large2.log` подтверждает прокрутку 10 000 треков и 240 релизов.
  SHA-256 тестового файла
  `2D4198AE36849222003367348CC97E07AE256E43B6C67E6543D3730C3A85B79C`.
- `refine/check/listening-tabs` содержит три прогона полноэкранных вкладок
  с проверкой анимации, наведения, фокуса и доступности. SHA-256
  `797D6B31DDC5732698C83A18E8DB774F03D7575EA7F57ACC6F1A33BEC148CBF6`.
- В `refine/glass/visual` прошли 81 сочетание палитры и паттерна при
  1920 × 1080, повтор одинакового кадра без отличий, 11 пар эффектов,
  настройки и дополнительные размеры окна. SHA-256
  `87CA1CAD1FC471913395CE3AB435D13D5671FCD3C2BCE47D8385AEF5FF69BF26`.
  Базовый `refine/before/visual` получен на `1448a2a9` с SHA-256
  `4CE37F480D8C4F8F40C6203450612957A36E6000DC70612FAA18A2FBC6AC65E5`.
  У ранних прогонов до явного включения бесшумного режима нет
  подтверждения отключённого звукового выхода.

В `refine/6d3d5714/visual/1920x1080` повторно проверены эффекты и сохранение
пресета после перезапуска. Медиана девяти средних значений draw + readback
на High составила 90,84 мс в базовом прогоне и 88,05 мс при повторном
замере. В промежуточном прогоне с параллельной нагрузкой получено 139,20 мс.
Нагрузка различалась, эти замеры не доказывают изменение скорости GPU.
В `refine/6d3d5714/player-repeat.log` прошёл сценарий плеера с проверкой
фокуса и очереди. При первой попытке переключение анимации Windows заняло
417 мс при лимите 400 мс, при повторе 387 мс. Лимит не менялся.

В ранних сборках `--settings` останавливался на поиске диалога очистки
обложек. Проверка исправлена в `e9453435`, результаты приведены выше.

## Настольный Preview 0.3.0

Кандидат продолжает консолидацию `a51a6a83` и включает
`feature/torrent-acquisition` `f51fa967` по истории Git. Прототип
постоянной привязки TIM-153 сохранён как
`archive/autonomous-final-2026-12-11/origin/task/TIM-153-smart-filters`
(`433abcaa`). Формат smart-плейлистов остаётся v1 по
[ADR-023](decisions/ADR-023-smart-playlist-account-binding.md).

Настольные манифесты используют версию 0.3.0. PR в `main` проходит
обязательные `check`, `linux-x64` и `macos-arm64`. Пакеты для публикации
собирает GitHub Actions из merge-коммита `main` с проверкой
происхождения и SHA-256. Критерии внешней приёмки ведутся в
[USER-ACTIONS](USER-ACTIONS.md). [Изменения выпуска](../CHANGELOG.md).

В [PR №123](https://github.com/starsinc1708/mediadeka/pull/123) первый
[Windows-прогон](https://github.com/starsinc1708/mediadeka/actions/runs/48780890969/job/149968709119)
выявил устаревшие фикстуры. Первый
[Linux-прогон](https://github.com/starsinc1708/mediadeka/actions/runs/48780891025/job/149968709037)
выявил чтение SQLite `COUNT(*)` как `usize` в тесте TIM-168.
Исправлены фикстуры и тип тестового столбца. [Windows](https://github.com/starsinc1708/mediadeka/actions/runs/48789453529)
и [Linux/macOS](https://github.com/starsinc1708/mediadeka/actions/runs/48789453566)
прошли на `f423e980`. Первый [Windows paired-прогон](https://github.com/starsinc1708/mediadeka/actions/runs/48792989962/job/150010677231)
на `8d192e66` собрал ZIP, но выявил `E0277` в диагностике теста,
которая компилируется с `windows-torrent-worker`. Исправлено преобразование
`RetryError` в диагностическую строку. Публикация ждёт нативную приёмку
из обновлённого `main`.

[Повторный Windows paired-прогон](https://github.com/starsinc1708/mediadeka/actions/runs/48803175124/job/150046376645)
на `2475abd5` подтвердил загрузку, импорт, отмену и возобновление.
Воспроизведение остановилось на проверке оригинала: фоновый плеер
открыл тестовый профиль по умолчанию, а импорт записан в отдельный
временный профиль. Приёмочный тест запускает плеер в отдельном процессе
с профилем импорта. Проверка происхождения и содержимого файла сохранена.

## Финальная автономная консолидация · 11 декабря 2026

Ветка [`implementation/linear-github-issues`](https://github.com/starsinc1708/mediadeka/tree/implementation/linear-github-issues) продолжена от
`5449334de21b540d654759cfdfd27db89d8d40b7`. Проверенная ревизия кода
`456d6801a9fb12b64520c34b6d88266aac7d4961`. Вершина ветки включает эту запись
о приёмке. Защищённые удалённые refs на момент сверки — `main` `71d881f2`,
`feature/torrent-acquisition` `f51fa967`.

| Работа | Интеграция и остаток |
| --- | --- |
| Компиляция | `b0ecb39b` исправляет `JobView::failure` в тесте загрузки и передаёт `&session.profile` в нативном тесте Navidrome. На базе с `capture,embedded-dxbc` воспроизведены `E0609` и `E0061`. `456d6801` восстанавливает компиляцию обычных тестов через `gpui_platform/test-support` и импорт `CollectionView` под `cfg(test)`. |
| TIM-95 | `796df765` включает все три коммита до `f3bcd46a`. Стабильные ключи строк истории и продолжения просмотра, прокрутка при фокусе с клавиатуры, [спецификация](media/video-library.md). Ревью `APPROVED`. Компактный headless GPUI-тест прошёл. Нативная приёмка с локальной медиатекой, Jellyfin и разными DPI остаётся открытой. Linear `In Review`. |
| TIM-153 | `82fee039`, `20dff784` восстанавливают из `433abcaa` рабочую индикацию недоступной площадки, выбранный профиль в редакторе и регрессию перезапуска, отзыва и повторного входа. Ревью `APPROVED` для среза [v1](media/smart-playlists.md). Сохраняется динамический выбор активного аккаунта. Постоянная привязка требует решения по [ADR-023](decisions/ADR-023-smart-playlist-account-binding.md) и проверок старого клиента, копий и отката. Linear `In Progress`. |
| TIM-168 | `0b7f3a56` включает исправленный `8bf7e0ea`. Побайтное различение путей на Linux и сохранение прежнего ключа при доказанном алиасе каждой компоненты. Проверены жёсткие ссылки, точный приоритет уже зарегистрированного корня, явные удаления и неполное сканирование. [Спецификация](media/local-library.md). Ревью `APPROVED` на исходном `a01240f5`; затронутые исходники совпадают с интеграцией. Открыта сквозная приёмка на пользовательском оборудовании. Алиасы ограничены ASCII, неоднозначное удаление в пустом корне ждёт подтверждения. Linear `In Review`. |

### Проверки

- Windows x64, Rust 1.100.0. Чистое дерево `456d6801`, отдельный target
  `C:/Users/starsinc/.codex/worktrees/autonomous-final/mediadeka-open/app2/target`.
  `cargo check --locked --bin mediadeka --tests` прошёл, предупреждения
  без `capture` сохраняются. Строгий Clippy прошёл с `capture,embedded-dxbc`.
- Девять целевых тестов с `capture,embedded-dxbc` прошли за 1,26 с:
  `video_list_focus`, `smart_playlist_reports_unavailable_service_and_follows_active_account_after_reopen`
  и `storage::playlists::folders::tests`. SHA-256 тестового EXE
  `90FF0FAED7FEAA5BFD59EFB3ECC6D421479DDE8574127A53E6222CB1F0292E1E`.
  Путь внутри target — `debug/build/mediadeka/91273610d1c9a759/out/mediadeka-91273610d1c9a759.exe`.
- Linux, Rust 1.100.0, WSL2 `6.18.33.2-microsoft-standard-WSL2`. Изолированный
  probe с модулями сканирования из `a01240f5` и отдельной SQLite прошёл на
  ext4, VFAT, VFAT с недоступным подкаталогом и CIFS. Для CIFS использован
  SMB3 loopback к Samba 4.19.5, монтирование с `serverino,nocase`.
  `tim168-agent/probe/target/debug/tim168-probe`, SHA-256
  `f4aae121166205a02218d6524093f8b4dc11dc972e6cf6fd2899e8c35c2e5bc3`.
- `cargo fmt --all -- --check`, `cargo xtask quality --architecture --gui --docs --comments`
  и `git diff --check` прошли. Проверки в этой волне локальные и целевые.

### Сверка Linear и GitHub

Сверены 35 карточек Mediadeka, связанных с аудитом веток. Результаты
срезов сохранены в [LEAD Control Center](https://linear.app/timofey-argus/document/mediadeka-lead-control-center-i-podklyuchenie-agentov-963e6950dec8).
Закрытый [GitHub #11](https://github.com/starsinc1708/mediadeka/issues/11)
покрывает первоначальные smart-правила и M3U8. Постоянная привязка
к аккаунту остаётся в TIM-153. Закрытый [GitHub #4](https://github.com/starsinc1708/mediadeka/issues/4)
относится к исходному подключению и обновлению папок. Актуальная приёмка
томов ведётся в TIM-168. [GitHub #27](https://github.com/starsinc1708/mediadeka/issues/27),
[#28](https://github.com/starsinc1708/mediadeka/issues/28) и [#16](https://github.com/starsinc1708/mediadeka/issues/16)
открыты, дополнительные сеансы нативной приёмки остаются в Linear.
GitHub #74 закрыт, TIM-27 имеет статус `Done`. TIM-186 остаётся
`In Progress`. Наблюдательная сводка Windows уже представлена `ab125f02`.
Ветка `c82ff869` перенесла полный набор правок восстановления фокуса
TIM-192, что подтверждено сравнением деревьев Git.

### Реестр `task/*`

Проверены 28 локальных и 64 удалённые вершины. Для каждой сохранён тег
`archive/autonomous-final-2026-12-11/{local,origin}/task/<имя>`,
для базы — `archive/autonomous-final-2026-12-11/base`. На GitHub опубликованы
и сверены 65 тегов. Локальные теги сохраняют исходные точки локальных веток.
Удалены 28 локальных и 63 удалённые обработанные ветки. Три чистых
локальных worktree переведены в detached HEAD на своих SHA.
На origin оставлена `task/TIM-153-smart-filters` с неперенесённым кодом
постоянной привязки. Статусы веток отражают сохранность кода и историю Git.

| Ref | Ветка | Исходный SHA | Результат аудита |
| --- | --- | --- | --- |
| local | `task/TIM-143-acceptance-fix` | `557c6e38` | Эквивалентные патчи в `5449334d`. |
| local | `task/TIM-158-acceptance-fix` | `3c55d054` | Эквивалентные патчи в `5449334d`. |
| local | `task/TIM-27-acceptance-fix` | `2abbc402` | Эквивалентные патчи в `5449334d`. |
| local | `task/TIM-67-acceptance-fix` | `02061b1e` | Эквивалентные патчи в `5449334d`. |
| local | `task/TIM-78-consolidation-search` | `d7a0e531` | Эквивалентные патчи в `5449334d`. |
| local | `task/TIM-84-consolidation-recommendations` | `2226583e` | Эквивалентные патчи в `5449334d`. |
| local | `task/full-consolidation-docker` | `654e9228` | Эквивалентные патчи в `5449334d`. |
| local | `task/full-consolidation-jellyfin-cancel` | `1869746e` | Эквивалентные патчи в `5449334d`. |
| local | `task/full-consolidation-poster-contrast` | `409d241a` | Эквивалентные патчи в `5449334d`. |
| local | `task/full-consolidation-spotify-lifecycle` | `d5812e79` | Эквивалентные патчи в `5449334d`. |
| local | `task/full-consolidation-storage` | `9d84bd1c` | Эквивалентные патчи в `5449334d`. |
| local | `task/full-consolidation-transport` | `a7429e90` | Сборка, relay и тесты перенесены. `78b04443` содержит эквивалентное исправление lint. |
| local | `task/full-consolidation-transport-lints` | `6dd59968` | Эквивалентные патчи в `5449334d`. |
| local | `task/full-consolidation-visual-harness` | `61c53bad` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-2-compact` | `d2d979e7` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-2-home-publication` | `9bcc571d` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-2-library-fixture` | `ebaabc71` | Целевой Stage4 сценарий покрыт `e03bf3f7` и `03c163d5`. |
| local | `task/polish-2-research` | `474f2f4c` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-2-settings-focus-visibility` | `cb3f3c97` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-2-settings-native-tab` | `e5d317de` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-2-stage4-search-probe` | `9a8bd650` | Stage4 закрыт `03c163d5`. Дерево слияния совпадает с базой. |
| local | `task/polish-2-ux` | `bdf9b9e8` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-3-gpui` | `9c1620d9` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-3-performance` | `eb671c30` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-3-qa` | `799d1234` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-api` | `d5046163` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-capture` | `01422028` | Эквивалентные патчи в `5449334d`. |
| local | `task/polish-settings` | `e6e3d99d` | Эквивалентные патчи в `5449334d`. |
| origin | `task/TIM-100-changed-original-retry` | `56619022` | В истории `5449334d`. |
| origin | `task/TIM-114-local-fallback` | `0733b055` | В истории `5449334d`. |
| origin | `task/TIM-138-compact-stats-focus-types` | `1374b5f3` | В истории `5449334d`. |
| origin | `task/TIM-138-compact-stats-scroll` | `ee2f2e4a` | В истории `5449334d`. |
| origin | `task/TIM-152-failed-video-audio-handoff` | `4606aa64` | В истории `5449334d`. |
| origin | `task/TIM-153-smart-filters` | `433abcaa` | Оставлена. Прототип записи `source_profile` в v1 ждёт решения по [ADR-023](decisions/ADR-023-smart-playlist-account-binding.md). |
| origin | `task/TIM-153-smart-playlist-version-fence-adr` | `165e7112` | В истории `5449334d`. |
| origin | `task/TIM-156-honest-original-picker` | `1dc980b4` | В истории `5449334d`. |
| origin | `task/TIM-156-local-file-availability` | `6fc8b991` | В истории `5449334d`. |
| origin | `task/TIM-157-bulk-queue-receipts` | `00f67bc2` | Эквивалент `0b611912`. Дерево слияния совпадает с базой. |
| origin | `task/TIM-157-bulk-rebased` | `0b611912` | В истории `5449334d`. |
| origin | `task/TIM-168-folder-read-error` | `9053da2f` | В истории `5449334d`. |
| origin | `task/TIM-168-linux-connected-path-case` | `8bf7e0ea` | Перенесена и исправлена в `0b7f3a56`, проверена на ext4, VFAT и CIFS. |
| origin | `task/TIM-168-preserve-disconnected-folder-queue` | `e7456de6` | В истории `5449334d`. |
| origin | `task/TIM-168-queue-flac-fixture-path` | `c8d52366` | В истории `5449334d`. |
| origin | `task/TIM-168-queue-root-enumeration` | `64221834` | В истории `5449334d`. |
| origin | `task/TIM-170-confirmed-audio-profile` | `7f81dbba` | В истории `5449334d`. |
| origin | `task/TIM-170-stateful-source-tooltip` | `82b9b596` | В истории `5449334d`. |
| origin | `task/TIM-171-deferred-empty-guard` | `220e951f` | В истории `5449334d`. |
| origin | `task/TIM-183-artwork-source` | `ae7caba2` | Тот же патч в `21a2bbd4`. |
| origin | `task/TIM-183-artwork-source-rebased` | `21a2bbd4` | В истории `5449334d`. |
| origin | `task/TIM-184-artist-metadata-binding` | `524b3bc3` | В истории `5449334d`. |
| origin | `task/TIM-186-debian-installed-provenance` | `3ebd25e5` | В истории `5449334d`. |
| origin | `task/TIM-186-macos-app-worker-same-revision` | `386474c5` | В истории `5449334d`. |
| origin | `task/TIM-186-macos-pair-preflight` | `ae4e2b89` | В истории `5449334d`. |
| origin | `task/TIM-186-paired-debian-dispatch` | `2522544d` | В истории `5449334d`. |
| origin | `task/TIM-186-paired-debian-dispatch-literal-ref` | `57a91aeb` | В истории `5449334d`. |
| origin | `task/TIM-186-windows-evidence-rebased` | `ab125f02` | В истории `5449334d`. |
| origin | `task/TIM-186-windows-paired-evidence` | `db91c580` | Заменена `ab125f02`. Сводка Windows наблюдательная. |
| origin | `task/TIM-186-windows-paired-evidence-nonblocking` | `b038e560` | Заменена `ab125f02`. Дерево слияния совпадает с базой. |
| origin | `task/TIM-188-spotify-playlist-wire` | `b0cd0a61` | В истории `5449334d`. |
| origin | `task/TIM-189-uncensored-fallback` | `13046df6` | В истории `5449334d`. |
| origin | `task/TIM-190-canonical-offline-review` | `ac3c2319` | В истории `5449334d`. |
| origin | `task/TIM-190-dash-deluxe` | `1171776b` | В истории `5449334d`. |
| origin | `task/TIM-192-apple-guest-address` | `058e9ecb` | Тот же патч в `08c8bf60`. |
| origin | `task/TIM-192-apple-guest-rebased` | `08c8bf60` | В истории `5449334d`. |
| origin | `task/TIM-192-apple-track-slot-conflicts` | `d2cfd327` | В истории `5449334d`. |
| origin | `task/TIM-192-capture-route-audit` | `510092ce` | В истории `5449334d`. |
| origin | `task/TIM-192-continue-catalog-pagination` | `b4506556` | Эквивалент `20a38659`. Дерево слияния совпадает с базой. |
| origin | `task/TIM-192-deezer-access-gate` | `33dbca59` | В истории `5449334d`. |
| origin | `task/TIM-192-discogs-detail-credential` | `48707f3c` | В истории `5449334d`. |
| origin | `task/TIM-192-discogs-tracklist-attribution` | `c4e18447` | В истории `5449334d`. |
| origin | `task/TIM-192-guest-back-discogs-rebased` | `c82ff869` | В истории `5449334d`. |
| origin | `task/TIM-192-guest-oldest-back-focus` | `0a4a99b8` | В `c82ff869` полностью. Дерево слияния совпадает с базой. |
| origin | `task/TIM-192-guest-related-card-back-focus` | `722c836c` | В `c82ff869` через цепочку до `0a4a99b8`. |
| origin | `task/TIM-192-guest-relation-history-edge` | `fc0e62e1` | В `c82ff869` через цепочку до `0a4a99b8`. |
| origin | `task/TIM-192-musicbrainz-credit-navigation` | `c224134a` | В истории `5449334d`. |
| origin | `task/TIM-192-pagination-rebased` | `20a38659` | В истории `5449334d`. |
| origin | `task/TIM-192-retain-public-search-on-space-switch` | `cd295d4f` | В истории `5449334d`. |
| origin | `task/TIM-193-restore-safety` | `63148a38` | В истории `5449334d`. |
| origin | `task/TIM-54-history-prune-watermark` | `b54266c2` | В истории `5449334d`. |
| origin | `task/TIM-70-keep-pause-automatic-retry` | `24cc7062` | В истории `5449334d`. |
| origin | `task/TIM-70-provider-cancel-export` | `e2a104c5` | В истории `5449334d`. |
| origin | `task/TIM-70-wavpack-source-ranking` | `c81991fd` | В истории `5449334d`. |
| origin | `task/TIM-79-palette-recents-scope` | `df45d9a6` | В истории `5449334d`. |
| origin | `task/TIM-85-daily-local-hide` | `67e48e5f` | В истории `5449334d`. |
| origin | `task/TIM-85-snapshot-save` | `339cf4ce` | В истории `5449334d`. |
| origin | `task/TIM-85-weekly-evidence` | `cd85c4bf` | В истории `5449334d`. |
| origin | `task/TIM-86-preserve-queue-on-radio-start` | `af948056` | В истории `5449334d`. |
| origin | `task/TIM-88-statistics-acceptance` | `191a4396` | В истории `5449334d`. |
| origin | `task/TIM-93-audio-observation-rebased` | `ce6fed5e` | В истории `5449334d`. |
| origin | `task/TIM-93-current-audio-observation` | `4b90b845` | Эквивалент `ce6fed5e`. Дерево слияния совпадает с базой. |
| origin | `task/TIM-95-189-headless-test-compilation` | `8961792f` | В истории `5449334d`. |
| origin | `task/TIM-95-video-list-keyboard-focus` | `f3bcd46a` | Перенесена вместе с историей в `796df765`. |

## Автономная интеграция · 10 декабря

Рабочая ветка `implementation/linear-github-issues` от `f51fa967`
(содержит `main` `71d881f2`). Код исходных веток не менялся.
Актуальный [LEAD Control Center](https://linear.app/timofey-argus/document/mediadeka-lead-control-center-i-podklyuchenie-agentov-963e6950dec8).

Срезы и результаты: TIM-78 `0ce8071a` (8 проверок), TIM-64 `a902b528`
(PowerShell), TIM-190 `4cc46990` (3 проверки), TIM-84 `ebfd19ac` (25),
TIM-70 `fd2feb10` (3), TIM-193 `16eb4f27` (27, защита неполных
резервных копий), TIM-80 `e98bacf6` (6 файловых случаев), TIM-156
`2c637b79` (2 сценария GPUI/SQLite), TIM-93 `d3f08122` (2 и libmpv).
Следующие проверенные срезы: TIM-28 `39eb97a9` сохраняет выделение при
выгрузке прокрученных страниц; TIM-160 `48b8caed` привязывает «Просмотрено»
к файлу и профилю; TIM-91 `bed25cf6` сохраняет точные локальные пути в
M3U8; TIM-71 `c8b3285d` блокирует экспорт при отозванном согласии;
TIM-170 `76dfd5e9` не подменяет недоступное назначение лайка;
TIM-168 `6688ceaa` сохраняет индекс при неполном сканировании.
Задачи остаются открытыми до выполнения полных критериев приёмки.

Это целевые проверки, не приёмка релиза; нативные, аппаратные и
внешние сценарии ещё открыты. [Блокеры владельца](USER-ACTIONS.md).

TIM-186: A/B на Windows с прежним ZIP показал падение до TCP с пустым
окружением и подтверждённый FLAC при добавлении только `SystemRoot`.
Введено ограниченное окружение процесса из Win32 API. Job Object,
проверка SHA и тайм-ауты не изменены. [Новый Windows x64 ZIP](https://github.com/starsinc1708/mediadeka/actions/runs/48667118562/artifacts/16466399818)
собран с `73c097e8`; [paired acceptance](https://github.com/starsinc1708/mediadeka/actions/runs/48667118562/job/149583101385)
в CI завершился успешно. SHA-256 внешнего GitHub-архива:
`03cf992350634a74bf5d8fe2247d25bc422160b637db51706ca8e6f3f5eefef8`.
Внутренний ZIP: `b7ee552f80b87191696239fc2cef4d07bf67f3302fa562cc551d6b27a5be7f4e`.
В логах зелёные HTTPS → комплектный libtorrent → проверка FLAC → импорт →
libmpv после остановки сида; отмена без импорта, сохранение проверенных блоков
после перезапуска и выход worker при закрытии владельца также прошли.
[Снимки интерфейса](https://github.com/starsinc1708/mediadeka/actions/runs/48667118562/artifacts/16468931807):
панель загрузок после импорта получена, но compact guest/search завершился с
кодом 1, а широкие сценарии карточек не прошли. Итоговый релиз не принят.

## Windows Preview · TIM-192 / TIM-186 / TIM-157

- Целевая ветка `feature/torrent-acquisition`, база
  [`2024920ad`](https://github.com/starsinc1708/mediadeka/commit/2024920adffa1561e6d84cc3f54ab10b9183dc23),
  действующий [PR №122](https://github.com/starsinc1708/mediadeka/pull/122).
  Компиляция с `-D warnings` на базе выявила три ошибки Clippy в кэше
  каталога, сравнении ISRC и тесте локальных оригиналов. Исправления сохраняют
  формат данных, критерии сопоставления и исходную проверку оригинала.
  [Исходный лог Windows](https://github.com/starsinc1708/mediadeka/actions/runs/48629208111).
- Исходная [комплектная сборка](https://github.com/starsinc1708/mediadeka/actions/runs/48629192225)
  собрала и слинковала worker, затем остановилась на отсутствующем в списке
  разрешённых системных импортов `MSWSOCK.dll`. Библиотека Winsock добавлена
  в список после проверки таблицы импортов и документации Microsoft.
- [Следующий прогон](https://github.com/starsinc1708/mediadeka/actions/runs/48633088802)
  собрал ZIP и выявил зависимости от Visual C++ Runtime и Vulkan Loader,
  установленных на раннере. Эти DLL включены в комплектную упаковку с хешами.
  Loopback-проба упала до подключения к пиру. Теперь она отправляет
  канонический UTF-8 путь staging, как приложение, и выполняется до сборки Rust.
- [Прогон с полным набором DLL](https://github.com/starsinc1708/mediadeka/actions/runs/48638501326)
  подтвердил байты разрешённого FLAC, отказ при неверном хеше, импортные
  таблицы всех PE, запуск EXE на чистом профиле, строгий Clippy и первые
  16 целевых тестов. Приёмку прервал неверный фильтр тестов качества
  (`quality_view` вложен в `ui::settings::acquisition::view`). Фильтр теперь
  использует суффикс имени модуля, упаковка и приёмка
  показаны отдельными шагами, для тестовой цели выключена оптимизация самого
  crate Mediadeka. Оптимизированный release EXE собирается как прежде.
  После проверки архива и запуска EXE ZIP сохраняется до сценариев приёмки,
  чтобы их можно было повторять на тех же файлах.
- [Опубликованный Windows ZIP](https://github.com/starsinc1708/mediadeka/actions/runs/48650419626/artifacts/16458113875)
  собран из `73c36fe21ca281e09b3b8f067606ac76cb316abf`, SHA-256 внутреннего ZIP
  `882406eea32dd97bdf1d42d473e1a5294df54035e69bb6d30378e49863840c2a`.
  Прошли 21 целевой тест, включая выбор качества и локальный fallback,
  и отдельный живой iTunes поиск с переходом артист → альбом → треклист.
  В Windows сценарий запуска воркера через приложение не дождался пира.
  Оконная проверка `--catalog-ux` запросила 1920×1080 при доступных 1028×780.
  [Повтор на 800×400](https://github.com/starsinc1708/mediadeka/actions/runs/48656646607/artifacts/16461388333)
  сохранил кадры гостевой витрины и поиска с предупреждением о недоступности
  части каталогов. Сценарий остановился на устаревшем ожидании текста для
  поиска только в медиатеке. Ручной проход через живые карточки и панель
  загрузок пока не подтверждён.
- [Диагностический прогон](https://github.com/starsinc1708/mediadeka/actions/runs/48658619765)
  на `feadd3d0` сверил прежний ZIP и прошёл 21 целевой тест и живой
  гостевой iTunes. Три проверки штатного пути через libtorrent упали:
  завершение владельца, отмена и возобновление. В первой задание уже `Failed`;
  общий текст журнала не содержит исходной ошибки, а наблюдатель отмечает
  первый запрос блока, не первый TCP-пакет. Поэтому не установлено, что
  подключение не было открыто. Диагностический повтор использует тот же ZIP
  (`reuse_run=48650419626`) и выводит причину синхронного повтора той же
  операции только для собственного стенда. Тайм-ауты не изменены.
  Добавлена проверка импортированного FLAC и хода воспроизведения через
  штатный libmpv с виртуальным выводом на Windows, не через физические колонки.
- [Кадры прерванного сценария](https://github.com/starsinc1708/mediadeka/actions/runs/48658619765/artifacts/16461769300)
  показывают гостевую витрину и пустую выдачу. Карточек артиста, альбома
  и панели загрузок там нет; визуальная приёмка этих экранов открыта.
- [Повтор на том же ZIP](https://github.com/starsinc1708/mediadeka/actions/runs/48661895301)
  запускает штатный путь и сохраняет исходную ошибку при сбое. Дополнительный
  A/B-тест разделяет TCP и запрос блока и сравнивает рабочий каталог,
  канонический путь, файловые блокировки и окружение (`SystemRoot`).
  Снимки заполненных карточек берутся из нативных тестов; кадр «Загрузки»
  строится только из профиля с действительно импортированным тестовым FLAC.
  До результатов этих прогонов нативная загрузка и GUI не приняты.
- Сборка и приёмка выполняются в GitHub Actions Windows 2025 из чистого
  checkout, target `app2/target`, Win64 MSVC, Rust 1.100.0. В ZIP включены
  `embedded-dxbc` и `windows-torrent-worker`. Отдельный тестовый бинарь
  включает также `capture` и использует извлечённые из ZIP worker и libmpv.
  См. [адресный прогон](quality/ci-wave.md#триггеры).
- Открытые внешние условия Discogs, Deezer, MusicBrainz и CAA остаются
  в [USER-ACTIONS](USER-ACTIONS.md#внешняя-приёмка-независимого-каталога).

## Единая ветка торрент-подсистемы · 10 декабря

Продолжать разработку в [`feature/torrent-acquisition`](https://github.com/starsinc1708/mediadeka/tree/feature/torrent-acquisition).
Точка сборки кода консолидации: [`ce1cf0e9`](https://github.com/starsinc1708/mediadeka/commit/ce1cf0e929ad97b48ce7419d7ffd7d50954a3ff5).
Актуальный SHA ветки, включая эту запись, виден в её
[истории](https://github.com/starsinc1708/mediadeka/commits/feature/torrent-acquisition/).
`main` не менялся: [`71d881f2`](https://github.com/starsinc1708/mediadeka/tree/71d881f21d77fd7062d615f442a64731d2f5bf6d);
[резерв main](https://github.com/starsinc1708/mediadeka/tree/archive/torrent-acquisition-2026-12-10/main).

| Исходный PR | SHA | Точка восстановления |
| --- | --- | --- |
| [#115](https://github.com/starsinc1708/mediadeka/pull/115) | `f21e3180d3303d90c40651f2d29c3608e9477b44` | [archive/pr-115](https://github.com/starsinc1708/mediadeka/tree/archive/torrent-acquisition-2026-12-10/pr-115) |
| [#116](https://github.com/starsinc1708/mediadeka/pull/116) | `5d8704c50103146a519ded23abdce99a8e72d750` | [archive/pr-116](https://github.com/starsinc1708/mediadeka/tree/archive/torrent-acquisition-2026-12-10/pr-116) |
| [#117](https://github.com/starsinc1708/mediadeka/pull/117) | `bbace9c4becc744fb4140d114f62d54e3d65c63f` | [archive/pr-117](https://github.com/starsinc1708/mediadeka/tree/archive/torrent-acquisition-2026-12-10/pr-117) |
| [#118](https://github.com/starsinc1708/mediadeka/pull/118) | `34105a52662e15eb888fe3ade422fcae2afd62db` | [archive/pr-118](https://github.com/starsinc1708/mediadeka/tree/archive/torrent-acquisition-2026-12-10/pr-118) |
| [#119](https://github.com/starsinc1708/mediadeka/pull/119) | `31c565aee56cae9007c03eff027d57ddcca8d09c` | [archive/pr-119](https://github.com/starsinc1708/mediadeka/tree/archive/torrent-acquisition-2026-12-10/pr-119) |
| [#120](https://github.com/starsinc1708/mediadeka/pull/120) | `b07ef435d1877c30dc62586a4d167fbe7e093586` | [archive/pr-120](https://github.com/starsinc1708/mediadeka/tree/archive/torrent-acquisition-2026-12-10/pr-120) |
| [#121](https://github.com/starsinc1708/mediadeka/pull/121) | `3c7787873d073703807ac5d056a4d0b78e0dbe4e` | [archive/pr-121](https://github.com/starsinc1708/mediadeka/tree/archive/torrent-acquisition-2026-12-10/pr-121) |

PR №121 уже содержит актуальный `main` и все семь исходных вершин.
Повторное слияние не требовалось; конфликтов нет. Из облачного рабочего
дерева перенесён один неопубликованный регрессионный тест
`4f93aa0100e1fabfd3c3f73788df3916c799b6b4`: ручной выбор локальной версии
работает отдельно от автоматической замены. Продуктовый код не менялся.
Четыре расходящиеся ветки со старыми версиями пилота librqbit, поискового
моста и проверок V2/V3 сохранены; актуальные варианты уже в дереве.

CI, сборки, тесты и нативная приёмка намеренно отложены. Следом:
- [TIM-186](https://linear.app/timofey-argus/issue/TIM-186):
  исправить выбор единственного `ninja.exe` для Windows, проверить комплектный
  worker, архив и Job Object; подтвердить поставку worker на macOS и внешний magnet.
- [TIM-156](https://linear.app/timofey-argus/issue/TIM-156) /
  [TIM-157](https://linear.app/timofey-argus/issue/TIM-157):
  исправить Clippy в планировщике, показать границу 256/257 треков,
  завершить сценарий выбора нескольких релизов артиста и нативный GUI.
- [TIM-100](https://linear.app/timofey-argus/issue/TIM-100):
  сетевые ограничения, выбор папки и расширенное управление хранилищем.
- [TIM-73](https://linear.app/timofey-argus/issue/TIM-73) /
  [TIM-190](https://linear.app/timofey-argus/issue/TIM-190) /
  [TIM-189](https://linear.app/timofey-argus/issue/TIM-189):
  подтверждённая привязка записей и их версий, автоматический Local-first
  без подмены Clean/Explicit, сохранение Manual и Strict Provider.
- После исправлений выполнить единый CI и нативную приёмку.
  Progressive Playback по-прежнему отложен.

## Офлайн-коллекции и консолидация · 10 декабря

Продолжение [PR №121](https://github.com/starsinc1708/mediadeka/pull/121)
от `0548e537`, с исправлением Windows из [PR №119](https://github.com/starsinc1708/mediadeka/pull/119)
`31c565ae` вторым родителем локального объединения.
Срез: предварительная сводка для плейлиста, альбома и выделенных записей,
безопасное повторное использование точных локальных файлов, настройка
квоты в прежней очереди. Неподтверждённая замена версии исключена.
Нативный GUI, локальная эквивалентность между неподтверждёнными
провайдерами, пользовательские сетевые лимиты и выбор папки остаются.
Ветки PR №115–121 сохранены; слияния в `main` нет.

## Музыка и загрузки · 10 декабря

Зависимая UX-волна от [PR №120 @ b07ef435](https://github.com/starsinc1708/mediadeka/commit/b07ef435d1877c30dc62586a4d167fbe7e093586).
Владелец потока [TIM-157](https://linear.app/timofey-argus/issue/TIM-157);
связанные проверки [TIM-186](https://linear.app/timofey-argus/issue/TIM-186)
и [TIM-100](https://linear.app/timofey-argus/issue/TIM-100).
[Контракт выбора качества](media/torrent-acquisition.md#музыка-и-загрузки-выбор-качества):
предварительная проверка и рекомендации не разрешают скачивание;
режим, выбор дорожек и явное подтверждение работают поверх текущей очереди.
Сборка пакетов и слияние в `main` в этот срез не входят.

## Публичные индексы Peerlude · 10 декабря

Продолжение [PR #120](https://github.com/starsinc1708/mediadeka/pull/120)
от `99c99209`, [TIM-186](https://linear.app/timofey-argus/issue/TIM-186).
Knaben и TorrentsCSV дают отдельный просмотр названий и заявленного числа
сидов; не влияют на очередь и прежний допуск к загрузке. Rutor и NNM Club
не подтверждены как доступные из облака, Cardigann не новый источник сам
по себе. Сопоставление поиска с живой выдачей и GUI не приняты. См.
[спецификацию получения оригиналов](media/torrent-acquisition.md#публичные-индексы-отдельный-просмотр-метаданных).

## Поиск раздач из карточки артиста · 10 декабря

Зависимая ветка `implementation/tim-186-artist-torrent-search` основана на
[PR #119 @ 42e963d3](https://github.com/starsinc1708/mediadeka/commit/42e963d3daa4df7467ff3437e0171f63d2d0f302).
[TIM-186](https://linear.app/timofey-argus/issue/TIM-186) и
[спецификация получения оригиналов](media/torrent-acquisition.md).
Путь: карточка артиста → панель поиска → сохранённые и подключённые
источники. Torznab проверяется только на заранее подтверждённых в профиле
BTIH; Internet Archive даёт внешнее обнаружение записи, не запуск загрузки.
На облачном стенде 1 Torznab TLS-проверка и 2 проверки Archive с
контрольными JSON прошли. Тест Torznab подтвердил передачу кириллического
имени, два разрешённых альбома, отсутствие выдачи постороннего BTIH и
отказ после отзыва. Кроссплатформенные пакеты, нативная визуальная
приёмка и загрузка из Internet Archive не относятся к этому срезу. PR #119 и `main`
не меняются.

## Torrent Production Finalization · 10 декабря

Доработка идёт в той же ветке [PR #119](https://github.com/starsinc1708/mediadeka/pull/119)
от `42069e7082f5a59aad1f0b864449dcadc15bad4b`. В исходном дереве
проверены точные удалённые ссылки:

| PR | HEAD, присутствующий в предках PR #119 |
| --- | --- |
| #115 | `f21e3180d3303d90c40651f2d29c3608e9477b44` |
| #116 | `5d8704c50103146a519ded23abdce99a8e72d750` |
| #117 | `bbace9c4becc744fb4140d114f62d54e3d65c63f` |
| #118 | `34105a52662e15eb888fe3ade422fcae2afd62db` |

`main` на момент проверки: `71d881f21d77fd7062d615f442a64731d2f5bf6d`,
также предок кандидата. Сравнение дельт не показывает удалённых файлов
предыдущих PR. Сохранение поведения дополнительно требует регрессионных
проверок: одно Git-предковое отношение его не доказывает.

Штатный Linux/macOS и Windows CI проверяет тот же PR и с текущей зависимой
базой, и после будущего перенаправления на `main`. Имена и сами условия
обязательных проверок `main` не упрощены. Зелёная сборка приложения с
выключенным воркером не подтверждает нативную поставку libtorrent.
PR #115–118 и их ветки сохраняются; слияние в `main` запрещено до
нативной приёмки.

## Torrent Production V5 · 10 декабря

[PR #118](https://github.com/starsinc1708/mediadeka/pull/118) на `34105a52` —
база зависимой ветки V5. В неё отдельно объединён актуальный `main`
`71d881f2`; общий граф документации сохраняет обе группы связей. Стек
PR #115–118 не переписывается и не сливается в `main`.

[ADR-020](decisions/ADR-020-bundled-torrent-worker.md) выбирает отдельный
комплектный libtorrent 2.0.11 worker вместо встраивания C++ в GPUI или
расширения собственного BEP 3. Одна очередь, старая проверка FLAC, импорт
и воспроизведение. Опциональная сборка Linux x64 закрепляет SHA-256
поставляемого helper и выбирает движок для новых согласованных заданий.
Без доверенного helper нет автоматического перехода на старый транспорт.
Runbook облачного стенда: [V5 verification](../app2/tests/torrent_acquisition_chain/V5-CLOUD-VERIFICATION.md).

Нативная активация Windows/macOS, внешний BitTorrent, production BEP 9 и
Progressive Playback в эту поставку не входят. Нативная приёмка и
кроссплатформенный CI относятся к последующей консолидации.

## Torrent Network V4 · 10 декабря

Зависимая ветка `implementation/tim-186-torrent-network-v4` создана ровно
от [PR #117](https://github.com/starsinc1708/mediadeka/pull/117) на `bbace9c4`.
Приоритет: поиск по обновляемому сетевому каталогу и передача проверенного
результата прежней очереди; не разрабатывать вторую очередь или импорт.
[Действующий контракт V4](media/torrent-acquisition.md#torrent-network-v4-каталог-по-https)
и [Linear TIM-186](https://linear.app/timofey-argus/issue/TIM-186).
Облачная приёмка Linux: 50 целевых тестов и отдельный проход
HTTPS → подтверждение издания и пира → выбор одного файла → отдельное
согласие → старая очередь → реальная проверка libmpv → импорт FLAC.
Настольный GUI, сетевой BitTorrent вне loopback и производственное
разрешение magnet не приняты. Транспортные пилоты не входят в сборку.
Не сливать в `main` до общей нативной приёмки.

## Torrent Engine V2 · 10 декабря

[PR #115](https://github.com/starsinc1708/mediadeka/pull/115) оставлен на
`f21e3180`: Windows, Linux и macOS CI зелёные; облачный headless подтвердил
импорт, восстановление и воспроизведение. Нативный GUI, merge и Windows
Snapshot отложены по решению владельца.

[Зависимый draft PR #116](https://github.com/starsinc1708/mediadeka/pull/116)
изолирует V2 от MVP. Срез включает профильный реестр каталогов, локальный
поиск подтверждённого `.torrent`/magnet, выбор версии и входы из карточек
трека/альбома. Кодек устанавливается только после декодирования; совпадение
имени не доказывает идентичность. Каталог не даёт разрешение на раздачу.

Изолированный librqbit-пилот: 7/7 тестов и Clippy. Сеанс не активирован:
upstream-фильтр IP не ограничивает порт, инициализируется UDP-сокет. Для
пилота требуется внешний проверяемый контракт точного исходящего адреса и
остановки либо улучшение upstream. До этого сохранён закрытый loopback MVP.
Отзыв сохранённого каталога проверяется у границ publish/import, но
транзакции реестра, журнала и медиатеки независимы. Уже импортированный
оригинал не удаляется. Замена квитанции на другую ревизию каталога для того
же infohash не выполняется автоматически.

Документация: [контракт V2](media/torrent-acquisition.md#torrent-engine-v2-зависимая-волна),
[Linear TIM-186](https://linear.app/timofey-argus/issue/TIM-186).
Осталось подтвердить точную сборку V2, сквозной сценарий сохранённого
каталога и исправления отзыва. Не сливать ни одну ветку в `main`.

## Torrent-first audio · 10 декабря

Рабочая волна `implementation/torrent-acquisition-mvp`, база `091f8577`.
Владелец перенёс получение разрешённых оригиналов и собственную аудиотеку
перед объединением MusicScope и интеллектуальными функциями.
[Решение и контрольные точки](https://linear.app/timofey-argus/document/mediadeka-research-lead-local-first-intelligent-music-library-067d285583df).

| Точка | Контроль |
| --- | --- |
| Torrent MVP, TIM-185/186 | Собственная раздача, утверждённые права, TCP loopback и оригинальный FLAC. Внешний рой и magnet без metainfo не поддерживаются. |
| Download Manager, TIM-100 | Единый job ID, SQLite, проверяемое возобновление, отмена и повтор. |
| Automatic Import, TIM-100/186 | Проверенный локальный файл, существующий индексатор и недублируемый импорт; не требовать нового CatalogId. |
| GUI, TIM-157/189 | Выбор трека или альбома, независимый pin и согласие, измеренное качество и метка версии, прогресс и действия. |
| Playback, TIM-36/186 | Точный импортированный оригинал воспроизводится существующим плеером после отключения тестового пира. |
| Progressive Playback | Отдельный этап позже; в этой волне не реализуется. |

Целевые тесты изолированных модулей не означают завершения сквозной или
нативной приёмки. Не сливать или закрывать Linear до проверки полного среза,
независимого ревью итогового SHA и обязательного CI.


## Полная консолидация, 10 декабря

Ветка `wave/full-consolidation-2026-12-10` создана от опубликованного
`9725aca6f8437c9d1892eb7aca25c44241bc3919`. В исходном диапазоне 307 коммитов
после `eb35a3493062149148382da72723b87e9d0c281a`. Удалённая `main`
входит в историю волны. Исходная проверенная сборка находится в
`dist/snapshot-eb35a349`. До консолидации проверен локальный Git bundle
в каталоге доказательств `D:/mediadeka-acceptance/full-consolidation-2026-12-10`.
Исходные ветки, десять stash и прежние снапшоты сохранены.

Деревья затронутых путей сопоставлены с объединяющим коммитом `1fd39bfc`
и его продолжением в `implementation/ui-integration`. Повторный перенос
этих веток не требуется.

| Исходная ветка | SHA | Способ включения |
| --- | --- | --- |
| `implementation/audio/gapless` | `0d7cc858` | Сведения и переходы очереди перенесены в объединённое дерево. |
| `implementation/audio/spectrum` | `62782332` | Источник PCM и спектр перенесены; локализация сведена с остальными реализациями. |
| `implementation/music/listenbrainz` | `4a06e648` | Контракт и отложенный outbox включены; миграция 72 остаётся незарегистрированной. |
| `implementation/music/musicbrainz` | `5e4a2993` | Реализация включена, сетевой маршрут остаётся неактивным до готовности условий приёмки. |
| `implementation/music/recommendations` | `b3fa8dfe` | Алгоритмы включены, общие точки вызова согласованы с Home и рекомендациями. |
| `implementation/search/command-palette` | `dd191eef` | Палитра и действия входят в объединённую навигацию. |
| `implementation/search/fts` | `2e2f2c12` | Индекс и привязка маршрута включены; дополнительно исправлен бюджет неточного поиска. |
| `implementation/video/local-catalog` | `afe9b570` | Сканер и навигация вошли в общую видеотеку. |
| `implementation/video/providers` | `edabeaa1` | Ветвь сведена с локальным каталогом, типами хранения и воспроизведения. |
| `wave/product-polish-2`, `wave/product-polish-3` | `13b72cad`, `27334fa7` | Предки исходной `main`. |
| `wave/product-polish-4` | `eb35a349` | Опубликованный ref совпадает с исходной `main`. Реализация из общей ветки сохранена. |

Декабрьские волны `f04bb043`, `6c013d50` и detached `f6a04a32`
уже в истории. Пятнадцать локальных задач включены эквивалентными патчами.
Пробы Stage4 `ebaabc71` и `9a8bd650` заменены сценарием с проверкой
Escape, сохранения запроса, очистки и фокуса подменю. Резерв
`wip/backup-2026-12-04` (`1516661f`) сохранён, эксперимент с отдельным
трактом PCM остаётся отложенным по ADR-012. Stash `e0c2e564` содержит
незавершённое ужесточение TIM-107. Остальные stash описаны в
[аудите резервов](quality/backup-audit-2026-12-07.md).

Исходники правки входа Яндекс Музыки `dfb9c21b` и SQL-правки TIM-78
из облачного handoff не найдены в доступных Git refs, объектах, локальных
чатах и облачных заданиях. Для TIM-78 независимо воспроизведено выпадение
единственного похожего результата, когда оба этапа FTS расходуют лимит
на одни и те же пути. Правка `41b20301` и её регрессия вошли в волну.

Windows release-кандидат `08a2d660` собран в отдельном `app2/target` с
`capture,embedded-dxbc`. SHA-256 `mediadeka.exe` —
`F1047A3136F864A5691DDC739C7A3BFA0086B339C6E44A61EF745B509B03C3B3`.
Общий Windows-прогон дал 1202 успешных теста и 171 пропущенный.
Строгий Clippy и Quality Gates прошли. Базовый пакет и кандидат дважды
открыли отдельную копию реальной базы версии 68. `integrity_check`,
`foreign_key_check` и сравнение содержимого 12 таблиц прошли.

В живой нативной приёмке Spotify восстановил подключение, выполнил поиск
и открыл трек по ссылке. История подтвердила воспроизведение выбранного
трека через Яндекс Музыку. Последующая проверка Soloist описана ниже.
В реальном аккаунте Яндекс Музыки проверены результаты поиска,
FLAC-воспроизведение, пауза и обе формы текста песни.

[Локальный Docker-стенд](quality/docker-acceptance.md) прошёл API-проверки,
а бинарь `a4819e8c` прошёл восемь проверок с реальными серверными процессами.
Jellyfin подтвердил Quick Connect, музыкальный каталог и поток, TorrServer —
первый кадр, перемотку и восстановление позиции. У OpenSubsonic проверены
поиск, FLAC и синхронизация двух нативных окон комнаты. Измерение неточного
локального поиска в debug дало 9,81–10,64 мс при 10 тыс. и 11,33–11,61 мс
при 50 тыс. записей до первого пакета.

На `08a2d660` воспроизведено исходное видео Jellyfin через Docker (HTTP
206). Из плеера выбраны вторая аудиодорожка и встроенные субтитры, выполнена
перемотка на 12 с. После перезапуска плеер открылся на паузе на 14,833 с.
Выбор дорожек и позицию подтвердила тестовая SQLite. В UI Automation
кнопки дорожек, глав и Ambilight были лишены паттерна активации.

Нативные проверки `08a2d660` на отдельном рабочем столе прошли для гостевых
маршрутов, палитры поиска, видеотеки и настроек. Сохранены 123 PNG и 102
JSON, включая деревья доступности и отчёты. Видеотека и настройки включают
800 × 400 DIP при 150%. Результаты и контрольные суммы хранятся в каталоге
доказательств, в том числе `visual-08a2d660/scenario-results.json`.

На Windows 11 Pro 26200 с Ryzen 7 9700X и Radeon RX 6600M сравнены
release-ревизии `eb35a349` и `08a2d660`. Три парных прогона по 120 кадров
в 1920 × 1080 при 100% дали медианы P50/P95/P99 6,91/11,99/12,72 мс и
6,78/11,08/12,15 мс для рисования, GPU-рендера и обратного чтения вместе.
После прогона рабочий набор изменился с 124,67 до 125,51 МиБ, выделенная
GPU-память составила 78,76 МиБ в обоих случаях. Пять пар запусков дали
медианную парную разницу до первого локального GPUI-кадра +14,94 мс для
нового профиля и +4,74 мс для повторного открытия. Замеры содержат разброс;
время вывода на физический дисплей и длительный прогон остаются открытыми.
Полный CPU измерительного job составил 4,08% и 4,00% от всех потоков ПК
за время прогона, включая сохранение кадров.
Исходные отчёты и происхождение бинарей находятся в `perf-08a2d660`.

Опубликованная ветка `verification/full-consolidation-2026-12-10` на
`5127da56` разошлась с локальной волной после общего `9725aca6`. В ней
восемь отдельных коммитов. Обе вершины включены в проверенный
`pre-branch-cleanup.bundle`. GitHub-ветки `implementation/ui-integration`
и `wave/product-polish-{2,3,4}` удалены после сопоставления их SHA с
предками `5127da56`. Ветка `verification` и её история сохранены.
Handoff `5127da56` заявляет локальную проверку bundle с `dfb9c21b` и его
предком `dc72ff34`. В текущих репозитории и доступных bundle этих объектов
нет. В том же handoff зафиксированы Windows-сборка и запуск `02dfcfa9`,
семь изолированных тестов нормализации поисковых запросов и доступность
трёх HTTP-эндпоинтов. Эти результаты относятся к прежнему кандидату.

Независимое сравнение восьми коммитов подтвердило эквивалентность исправлений
синтаксиса, SQLite-типов, большей части GPUI и маршрутов карточек. Уникальные
контракты перенесены отдельно: отпечаток и отмена проверки Spotify `210db066`,
идентификаторы доступности Home `489af5e9`, владение локатором и общая проверка
видеоформатов `350f2cc5`. Кнопки видеоплеера исправлены в `7fd4cbf5`.
Слияние сохраняет обе линии истории с уже согласованным деревом рабочей
волны. Release Snapshot готовится после слияния в `main`.

После объединения в `73a9071c` устранено замечание ревью по TIM-122.
Фоновые проверки привязки Spotify до чтения, после подключения AP и
перед выдачей ответа делят лимит из четырёх операций. Отмена запроса
освобождает ожидание, а слот остаётся занят до окончания чтения SQLite.
Регрессионный тест проверяет отказ в выдаче слота после отмены и его
доступность после завершения чтения. Windows-прогон с
`capture,embedded-dxbc` дал 1204 успешных теста и 171 пропущенный.
Логи и происхождение сборки сохраняются в `spotify-validation-review`
каталога доказательств. Ветка приёмки — `verification/full-consolidation-2026-12-10`.

### Нативная приёмка `e1cef6a3`

Проверен `mediadeka.exe` из чистого worktree с `capture,embedded-dxbc`,
SHA-256 `B721F4F367DE0B59E02731211DB9BBDFB58531EC59738FEEC7A452EC0FD4E66A`.
Строгий Clippy, шесть Quality Gates, release-компиляция и регрессия отмены
Spotify прошли. Независимое ревью исправления TIM-122 одобрено для этого SHA.

| Сценарий | Результат | Локальные доказательства |
| --- | --- | --- |
| Spotify через Soloist | На отдельном рабочем столе Mediadeka открыла трек в существующем авторизованном профиле и запустила связанный Soloist. Демон подтвердил выбранный трек, движение позиции с 92 до 1407 мс и паузу с нулевой скоростью. В журнале появилась строка `spotify` / `soloist`. Прогон выполнен с нулевой громкостью. После прогона `quick_check` профиля версии 68 вернул `ok`. | `spotify-soloist-e1cef6a3` |
| Локальное аудио | В отдельном профиле импортированы три реальных MP3. Точный запрос и запрос с переставленными буквами вернули одну запись в локальной области. Позиция выросла, остановилась после паузы и все три записи остались в библиотеке после перезапуска. Воспроизведение было бесшумным. После перезапуска до воспроизведения ползунок показывал 100%. | `private-profile/local-ui-e1cef6a3` |
| Локальное видео | Для бесшумного прогона первые 12 секунд реального MP4 перенесены без перекодирования кадров и без аудиодорожки. Файл появился после добавления папки, перемотка прошла на 4,500 с, позиция паузы 7,367 с восстановилась после перезапуска. | `private-profile/local-video-e1cef6a3` |
| Jellyfin через Docker | Прямой видеопоток ответил HTTP 206. Аудиодорожка и субтитры переключены через UI Automation `Toggle`, глава через `Invoke` перемотала на 12 с. Ambilight объявляет `Toggle`. Позиция паузы 14,917 с восстановилась после перезапуска EXE. | `jellyfin-video-e1cef6a3` |
| TorrServer через Docker | Видеопоток открыт из панели приложения. Шлюз зафиксировал восемь ответов `GET /stream` с HTTP 206. Перемотка на 5,500 с прошла, после перезапуска видео открылось на паузе в той же позиции. Через каталог открыта та же раздача. Первый ответ TorrServer пришёл без списка файлов. После обновления полка показала MKV, отфильтровала TXT и открыла видеопоток из строки каталога. | `torrserver-video-e1cef6a3` |
| Нативный интерфейс | Повторены гостевые маршруты, палитра, видеотека и настройки на синтетических профилях. Сохранены 123 PNG и 102 JSON с деревьями доступности и отчётами. Сверены представительные пары, включая 800 × 400 DIP при 100% и 150%. | `visual-e1cef6a3/scenario-results.json` |
| Запуск и данные | На свежем профиле первый Present локального экрана зарегистрирован через 747 мс в одном пробном запуске. Реестр миграций совпадает с `eb35a349`. Нативный прогон Spotify открыл существующую БД версии 68. Сравнение производительности и проверка восстановления старой БД описаны выше с проверенными SHA. | `perf-e1cef6a3/startup` |

База `main` — `eb35a349`. Независимое ревью подтвердило готовность ветки
к открытию интеграционного PR по проверенным сценариям. Обязательные
проверки будущего PR — `check`,
`linux-x64` и `macos-arm64`. Перед слиянием нужны зелёные статусы и
независимое одобрение всей волны на точном HEAD PR. Spotify Connect,
полная визуальная матрица, именованные состояния рекомендаций Home,
физическое предъявление кадров и длительный замер остаются открытыми.

## История UI-first интеграции

На этом этапе использовалась ветка GitHub `implementation/ui-integration`.
Её базой был `eb35a3493062149148382da72723b87e9d0c281a`. Включены Product Polish 4,
локальный видеокаталог и провайдеры, поиск и палитра, рекомендации,
ListenBrainz и MusicBrainz, спектр и непрерывное воспроизведение.
Изменение в файле авторизации Яндекса остаётся только в облачной ветке
Product Polish 4 из-за проверки публикации.

Отдельными коммитами добавлены общие Fluid Glass контролы, единый
MusicScope, компактная главная, альбомы и артисты, медиатека и плейлисты,
плеер и очередь, настройки и счётчики диагностики. ListenBrainz outbox
неактивен до регистрации миграции 72; сохраняется исходное поведение.

### Сквозная UI-волна

Начата от опубликованного `3ee1e6e2ef1c6c881d911b4c1184332d2956c842`.
Коммиты остаются в `implementation/ui-integration` без слияния в `main`.

| Сценарий | Реализация | Что проверить позднее |
| --- | --- | --- |
| Поиск | Ctrl+K, переходы по идентичности, состояние каждой записи навигации | Одинаковый запрос из двух областей, назад/вперёд, фокус и прокрутка |
| Сейчас играет | Источник и фактический сигнал, синхронизация, явный перевод TTML | Смена трека и источника, тексты без перевода и устаревшие снимки |
| Первый запуск | Гостевой режим, отмена входа, профиль, повтор подключения | Ожидание, отказ, отмена и повтор для каждого способа входа |
| Рекомендации | Причины и реакции, сохранение локального микса, состояние радио | Завершение импорта, смена области, активное и остановленное радио |
| Desktop | Короткое окно, mini-player, fullscreen и возврат фокуса | 800 × 400 при 150%, системный выход и reduced motion |
| Звук и контролы | EQ, выход, профили, popover | Применение профиля, смена устройства, ошибка ввода и клавиатура |
| История | Журнал и статистика сохраняются при сбое обновления той же области | Ошибка/повтор, изменение периода и отключение аккаунта |

Статус: `IMPLEMENTED_UNVERIFIED`. Сборка, тесты, ревью, профилирование,
CI и визуальная приёмка текущих срезов не выполнялись. Карточки Linear
не закрыты.

### Структурная оптимизация

- GPUI: меню плейлистов подготавливает поисковые ключи при изменении
  данных, а умные плейлисты используют один результат для счётчика и строк.
- Fluid Glass: пропускает графическую работу для пустой области. Маска
  тонкого дока не интегрирована: непересечение с границей sidebar и
  идентичность кадра ещё не подтверждены.
- Обложки: новый размер не копирует сжатый оригинал. Готовая палитра
  используется напрямую, без отдельного маленького декодирования.
- Медиатека: построение очереди заимствует строки проекции, а обработка
  пакетов файлов переиспользует подготовленные запросы удаления.
- Фоновые задачи: отмена совместного чтения освобождает промежуточные
  страницы; ненужные HTTP-ответы освобождаются до ожидания повтора.
- Звук: повторная очистка PCM устранена, визуализация проверяет новую
  публикацию до чтения, FFT нужен только действующим потребителям спектра.

Для следующего цикла приоритетны отдельные улучшения с основанием в коде.
До измерений не делаются выводы об FPS, RAM/VRAM, задержках или экономии энергии.
Режимы вывода и графические эффекты не менять без отдельной приёмки.

## Цикл Linear: 10 декабря, 05:00 Самара

База `aa2cf2c8`, публикация только в `implementation/ui-integration`.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-79 | Tab и Shift+Tab выходят из палитры; клик снаружи не перехватывается | Нативный фокус и клавиатура |
| TIM-68 | Горячая клавиша не фокусирует скрытый селектор; Escape возвращает исходный фокус | 800 × 400 при 150%, смена области |
| TIM-158 | Неактивные точки EQ больше не объявляются регулируемыми | Нативное дерево доступности и режимы EQ |
| TIM-92 | Поздний ответ поиска не восстанавливает очищенный кэш | Очистка и отзыв при запросе в полёте |
| TIM-80 | Индекс учитывает жёсткие ссылки, сохраняя идентификатор видео и историю | Windows/Unix, добавление и удаление ссылки |
| TIM-31 | Код не изменён | Для нативной визуальной проверки нет готового облачного артефакта нужного SHA |

Изменения не проходили сборку, автотесты, ревью, визуальную проверку и CI.
Статусы Linear не менялись.

## Цикл Linear: 10 декабря, 05:15 Самара

База `2a17378`. Зафиксированы отдельные срезы; карточки не закрывались.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-95 | Обзор отличает пустой локальный каталог от доступных сетевых полок | Нативные экраны local/Jellyfin, компактное окно |
| TIM-160 | Детали не обещают воспроизведение без источника, различают пустые эпизоды и просмотренное | Нативные фильм/сериал, фокус и выбор источника |
| TIM-81 | TorrServer различает отсутствующую запись, лимит, сбой сети и некорректный ответ | Loopback и разрешённый реальный источник |
| TIM-84 | Сбой одного профиля больше не отбрасывает рекомендации другого профиля той же площадки | Отзыв профиля при чтении, изоляция кэша |
| TIM-159 | При отказе подготовки сведения сохраняется штатный переход по очереди | Нативный отказ при переходе и таймер сна |
| TIM-125 | Контракты поиска и кэша связаны с реализацией и сценариями | Автоматическая проверка графа |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.

## Цикл Linear: 10 декабря, 05:30 Самара

База `15aa72c`, статусы Linear без изменений.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-96 | Следующий эпизод получает отдельный срок ожидания первого кадра | Нативный автопереход и зависшая загрузка |
| TIM-110 | Список «Продолжить» учитывает последнее доступное состояние работы в профиле | Две копии, два профиля, legacy гостя |
| TIM-87 | При переходе между «Обзором» и «Для вас» фокус переводится на селектор режима | Нативная клавиатура и компактный режим |
| TIM-85 | Построение микса и проверка его актуальности ограничены выбранным MusicScope | Смена профиля/области; дневные снимки не входили в срез |
| TIM-71 | Пустая история ListenBrainz не смешивается со сбоем обновления | 200/204 и таймаут; миграция 72 не активирована |
| TIM-92 | Неизменившийся устаревший снимок плейлиста не декодируется дважды | Параллельная замена снимка и обычный offline fallback |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.

## Цикл Linear: 10 декабря, 05:45 Самара

База `87ce318`. Дополнительные исправления существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-109 | Спектр сразу очищается при отказе захвата и не берёт звук видео | Нативный отказ PCM, тишина и пауза |
| TIM-106 | Порядок Tab в настройках оформления совпадает с видимым | Нативная клавиатура и отключённые поля |
| TIM-165 | Поле TorrServer объявляет правильное имя на русском и английском | Нативное дерево доступности и смена языка |
| TIM-160 | Прокрутка показывает кнопку эпизода при переводе фокуса | Длинный список, Tab и Shift+Tab |
| TIM-156 | Указан измеренный размер кэша обложек, повтор при ошибке, блокировка кнопки на время очистки | Нативное измерение и обновление; подтверждение/фильтр вне среза |
| TIM-125 | Контракты видео и ListenBrainz отделяют реализацию от непроведённой приёмки | Граф и внешние сценарии не запускались |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не закрыты.

## Цикл Linear: 10 декабря, 06:00 Самара

База `add5915`. Правки существующих сценариев без изменения статусов Linear.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-84 | Кредиты дуэта учитываются на границе партий рекомендаций | Детерминированный сценарий с дуэтом и сольной записью |
| TIM-81 | Корневой запрос Jellyfin сохраняет отдельные фильмы при группировке коллекций | Стендовый каталог, другая учётная запись, пагинация |
| TIM-106 | Видимое пояснение причины недоступности дисперсии | RU/EN, compact, переключение преломления |
| TIM-92 | Ожидающие треки не получают приоритет текущего при пустом плеере | Предзагрузка при пустой и активной очереди |
| TIM-159 | Дедлайн таймера сна учитывается при ещё не подтверждённом переходе | Нативная граница gapless/crossfade и неистёкший таймер |
| TIM-80 | Наблюдатель локального видео переподключается при смене канонической цели папки | Переназначение Windows junction и создание файла по новому пути |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.

## Цикл Linear: 10 декабря, 06:15 Самара

База `5b55170`; отдельные изменения существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-92 | Наличие звука офлайн определяется по реальному файлу, а не только по записи в SQLite | Отсутствующий, обрезанный и доступный файл |
| TIM-79 | Выбранная строка Ctrl+K остаётся видимой при поступлении результатов | Нативная клавиатура и прокрутка при частичной выдаче |
| TIM-95 | История и «Продолжить» озвучивают эпизод и прогресс; пустая подпись фильма не занимает строку | Нативный скринридер и 800 × 400 при 150% |
| TIM-80 | Полный канал больше не теряет уведомление о смене доступности видеопапки | Отключение и возврат источника при занятом канале |
| TIM-158 | Экранный диктор получает причину недоступности графика EQ при некорректном вводе | Нативное дерево доступности и восстановление после исправления |
| TIM-71 | Снимки истории привязаны к ревизии профиля, промежуточный кэш не стирает видимое | Смена привязки при чтении, пустой ответ и сбой |
| TIM-156 | Без правки: для существующей кнопки нет подходящего общего диалога Fluid Glass | Подтверждение с фокусом на «Отмена» и безопасным Escape |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 06:30 Самара

База `d28e8ec`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-106 | Отключение поля оформления убирает старый черновик и сообщение об ошибке | 101 → Enter, выключение и повторное включение поля |
| TIM-96 | Сбой сохранения позиции виден поверх старого сообщения о дорожке | Сбой при закрытии, повтор и закрытие без сохранения |
| TIM-159 | Накопленные события входящего плеера обрабатываются до передачи кроссфейда | Одновременный EOF и отказ входящего, обычное сведение |
| TIM-92 | Смена режима повтора пересчитывает предзагрузку метаданных очереди | Repeat One/All с текущим треком и видимой целью |
| TIM-79 | Повторный Ctrl+K не сбрасывает поиск и выбранное действие | Повтор для пустого, командного и обычного запроса |
| TIM-160 | Вариант и эпизод хранят клавиатурный фокус по идентичности строки | Вставка соседней строки во время фонового обновления и Tab |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 06:45 Самара

База `5646736`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-80 | При определении названия сериала пропускаются служебные папки `S01`/`s02` | Два сериала с одинаковым номером сезона и собственное имя `S01 Labs` |
| TIM-95 | Списки фильмов и сериалов не показывают пустой каталог во время загрузки или сбоя; после загрузки уточняют категорию | Холодный вход, частичные данные, недоступная папка |
| TIM-125 | INDEX, GRAPH и SPEC отражают реализованную видеотеку и открытые проверки | Автоматическая проверка графа |
| TIM-109 | Причина остановки визуализации различает Eco/Static и уменьшение движения | Воспроизведение, переключение режимов и пауза |
| TIM-87 | Повторный выбор активного фильтра не сбрасывает страницу полки | Enter и клик на активном и новом фильтрах |
| TIM-84 | Явный пропуск дуэта передаёт отдельные кредиты участников в сигнал вкуса | Пропуск дуэта и отличие от сетевого сбоя |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 07:00 Самара

База `8f3c7b1`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-110 | История читает произведение и эпизод из одной привязки | Переиндексация играющего эпизода и недоступный файл |
| TIM-96 | Сфокусированные кнопки дорожек, субтитров и глав прокручиваются в видимую область | Длинный список, Tab и Shift+Tab в коротком окне |
| TIM-79 | Новый контекст открывает Ctrl+K с начала списка | Новый запрос, повтор Ctrl+K и подгрузка того же запроса |
| TIM-92 | Офлайн-классификатор не считает доступным снимок старого или отозванного профиля | Два профиля, отзыв и публичный снимок |
| TIM-159 | Кроссфейд учитывает буферизацию входящего до и во время сведения | Буферизация на EOF, штатное сведение и восстановление громкости |
| TIM-87 | Общий «Обзор» показывает загрузку второй площадки, сохраняя видимые полки | Один готовый источник, второй без первого снимка, холодный общий экран |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 07:15 Самара

База `5351119`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-106 | Доступное имя кнопки галереи совпадает с видимым действием | RU/EN, раскрытие и закрытие с клавиатуры |
| TIM-109 | Настройки объясняют, почему визуализация скрыта при малом размере окна | 800 × 400 при 150% и изменение размеров |
| TIM-71 | Ошибка чтения показана рядом с загрузкой; устаревший пустой снимок не выдаётся за свежий | Первый сбой, повтор и предыдущие снимки |
| TIM-160 | Одинаковые имена локальных копий фильма различаются по папкам | Длинные пути, скринридер и выбор нужного варианта |
| TIM-125 | SPEC и INDEX различают лимиты предзагрузки и незавершённый офлайн UI | Автоматическая проверка графа |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 07:30 Самара

База `fc792f2`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-80 | Полное название фильма сохраняется после общего первого слова | Два фильма в Movies, служебный стем и повторная индексация |
| TIM-95 | Клавиатурный фокус кнопки обновления привязан к ID папки | Перестановка папок, Enter и два одинаковых названия |
| TIM-79 | Диктору передаются группа и источник выбранного результата | Одноимённые результаты в группах и профилях |
| TIM-84 | Кэшированный лайк площадки участвует в профиле вкуса без удвоения | Локальный дубль, смена профиля и причина рекомендации |
| TIM-68 | Статус соединения не перехватывает буквенный поиск пространства | RU/EN, доступное имя и поиск по профилю |
| TIM-159 | После изменения параметров звука повторно сверяется совместимость кроссфейда | Переконфигурация до и во время сведения |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 07:45 Самара

База `7e9ec98`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-96 | Сетевой плеер объясняет недоступность внешних субтитров до открытия диалога | Локальный SRT и встроенные дорожки сетевого видео |
| TIM-106 | Фоновые команды оформления не регистрируют действия при открытой модали | Нативные Tab и дерево действий до и после закрытия |
| TIM-71 | Статус чтения истории находится рядом с загрузкой, прошлый снимок остаётся видимым | Первое чтение, обновление, 800 × 400 |
| TIM-92 | Дубликаты и непрямые кредиты не расходуют лимит предзагрузки связанных страниц | Несколько кредитов, одинаковый ID в разных профилях |
| TIM-110 | «Продолжить» использует ту же политику прогресса, что и плеер | Ранний старт, хвост, короткое видео и гостевой fallback |
| TIM-79 | Ввод URL не запускает каталожный поиск, явный Enter сохранён | Вставка ссылки и переход обратно к текстовому запросу |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 08:00 Самара

База `4448558`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-160 | Детали показывают сохранённую позицию даже при неизвестной длительности | Ненулевая позиция фильма и эпизода без длительности |
| TIM-80 | Исчезновение замеченной вложенной записи не публикует неполный индекс | Исчезновение при обходе и намеренное удаление |
| TIM-159 | Возобновление снимает внутреннюю паузу входящего перед передачей | Resume на EOF и сохранение явной паузы |
| TIM-125 | SPEC и INDEX отделяют три режима Home от ежедневных снимков и приёмки | Автоматическая проверка графа |
| TIM-87 | Фокус карточки станции и микса привязан к объекту и профилю | Догрузка и сдвиг соседних карточек |
| TIM-92 | Истёкший промах обложки допускает обычную повторную загрузку без таймера | Сбой, частые обращения и восстановление после TTL |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 08:15 Самара

База `f5a6a0b`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-96 | Главы остаются видимыми, но не заявляют переход при недоступной перемотке | Источник с главами без seek и обычное локальное видео |
| TIM-68 | Боковой MusicScope не забирает фокус у диалога Soloist | Горячая клавиша до открытия и после закрытия диалога |
| TIM-80 | Ошибка ручной переиндексации отмечает отключение в наблюдателе и повторяет обход после возврата | Отключение между тиками и появление без изменений файлов |
| TIM-106 | Палитра, плотность и колонки треков не предлагают действий под модальным диалогом | Tab и действия экранного диктора до и после закрытия |
| TIM-84 | Причина про историю прослушиваний требует реального подтверждения парой прослушиваний | Два лайка, лайк с прослушиванием и пара прослушиваний |
| TIM-79 | Дополнительный дефект не подтверждён, код без изменений | Клавиатура, смена профиля, экранный диктор, адрес и 800 × 400 при 150% |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 08:30 Самара

База `906f43c`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-110 | Для нескольких доступных копий эпизода выбирается последняя позиция текущего профиля и та же копия | Две копии, смена профиля и совпадающее время |
| TIM-160 | Доступное имя именованного эпизода объявляет сезон и номер | Одноимённые эпизоды двух сезонов |
| TIM-92 | Дубликаты не занимают места в окне предзагрузки текстов | Четыре повтора, следующая запись и два профиля |
| TIM-125 | SPEC не обещает смену оболочки и описывает действующие режимы спектра | Нативная приёмка TIM-109 |
| TIM-87 | Полки двух профилей площадки не делят идентификаторы фокуса и доступности | Две полки одной площадки, Tab и пагинация |
| TIM-159 | Новый дефект не подтверждён, код без изменений | Нативная проверка отложенной приёмки кроссфейда |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 08:45 Самара

База `40f53ab`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-96 | Неактивные команды транспорта сообщают о недоступности и не обещают клик курсором | Нативная клавиатура и дерево доступности |
| TIM-80 | Дата изменения до 1970 года больше не блокирует обход папки | Старый файл и удаление соседнего видео |
| TIM-68 | Одноимённые и безымянные профили различаются в меню и текущей подписи | Два профиля одной площадки, включая пустое имя |
| TIM-158 | Несохранённое новое имя пресета не назначает старый профиль устройству | Переименование, отмена и повторное назначение |
| TIM-92 | Поздний подписчик не восстанавливает старую ошибку плейлиста после свежего успеха | Запоздалый подписчик и успешное принудительное обновление |
| TIM-84 | Подтверждённая версия отмеченной записи не получает противоречивое объяснение «Новое» | Лайк или явный пропуск алиаса, вывод причины при неизменных баллах |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 09:00 Самара

База `e0ba29b`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-95 | Короткое боковое меню видео прокручивается к сфокусированной ссылке | 800 × 400 при 150%, Tab и Shift+Tab |
| TIM-87 | Лента подписок SoundCloud и соседние полки имеют отдельные ID | Две заполненные секции и старый плоский снимок |
| TIM-71 | Один статус рядом с кнопкой сообщает экранному диктору о ходе чтения и результате | Пустой и непустой результат, ошибка и предыдущий снимок |
| TIM-110 | Задача постера Jellyfin привязана к запрошенному произведению | Перепривязка эпизода и смена профиля в полёте |
| TIM-106 | Подтверждение копирования JSON не сдвигает кнопку галереи | Узкое окно, RU/EN, Tab и статус |
| TIM-159 | Новый дефект пользовательских команд не подтверждён | Нативная приёмка libmpv |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 09:15 Самара

База `88ed4a6`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-160 | Длинная папка одноимённого видео больше не вытесняет источник и прогресс | Узкое окно, подсказка и экранный диктор |
| TIM-158 | Импорт EQ сохраняет имя черновика и выбор пресета | Импорт файла и буфера, явное сохранение |
| TIM-68 | После подтверждения пространства фокус остаётся на переключателе | Горячая клавиша из исчезающей строки, Tab и Escape |
| TIM-84 | Круговое окно локальных рекомендаций читается из одного снимка SQLite без повторов | Фоновый импорт и границы окна |
| TIM-78 / TIM-92 | Сохранённая и каталожная версии трека Яндекс Музыки не дублируются в одном профиле | Разные альбомы и профили, исходная ссылка |
| TIM-80 | Резервный индекс Unix замечает замену файла с теми же размером и mtime | Атомарная подмена на ФС без birthtime |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 09:30 Самара

База `a52b555`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-96 | Tab следует экранному порядку дорожек, добавления субтитров, глав и Ambilight | Длинные списки, Shift+Tab, недоступные главы |
| TIM-92 | Старая обложка не учитывается повторно при декодировании замены | Обновление в рамках бюджета и давление на LRU |
| TIM-87 | При повторе после ошибки первой загрузки шапка показывает работу, сохраняя полки | Медленный повтор в отдельной ленте и «Обзоре» |
| TIM-106 | Подтверждение относится к скопированному пресету и переводится при смене языка | Копирование, палитра и RU/EN |
| TIM-71 | Длинные трек и артист не вытесняют время в превью истории | Компактное окно, подсказка и диктор |
| TIM-95 | Видеотека не показывает ложную пустоту во время загрузки, индексации и ошибки | Холодный вход, смена профиля и недоступный источник |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 09:45 Самара

База `0c82507`; уточнены существующие сценарии и документация.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-109 | Спектр показывает недоступность PCM на внешнем тракте, а не паузу из-за профиля качества | Внешний и локальный тракты, Eco и reduced motion |
| TIM-125 | Контракт Ctrl+K отделён от концепции сетевых результатов в оверлее | Нативная приёмка по существующим сценариям |
| TIM-160 | Кнопки тесной шапки стали иконками с доступными именами; название в подсказке | Длинное название, 800 × 400 при 150%, Tab |
| TIM-92 | Отменённая до старта предзагрузка не открывает SQLite и не ищет профиль | Быстрая перестановка очереди под нагрузкой |
| TIM-110 | Поздняя отметка о завершении дописывает запись той же сессии без дубля | Обратный порядок событий и изоляция профилей |
| TIM-68 | Меню прокручивает активную строку в область видимости при открытии и клавиатурной навигации | Короткое окно, нижний профиль, End, typeahead и resize |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 10:00 Самара

База `23ed2c8`; опубликованы независимые срезы.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-158 | Запоздавший импорт файла EQ не заменяет изменённый черновик | Правка и переключение пресета во время чтения |
| TIM-87 | Карточки «Для вас» переносятся при сужении окна без потери действий | Узкое окно с активной карточкой |
| TIM-95 | Кнопки повторного сканирования недоступны во время индексации | Tab и диктор во время сканирования |
| TIM-106 | Ошибка исчезает при исправлении значения; применение только по Enter | Некорректный ввод, исправление и подтверждение |
| TIM-80 | Сканер пробует следующий локальный постер, если первый исчез или повреждён | Пропавший и повреждённый приоритетный постер |

TIM-78 не опубликован: проверка публикации отклонила SQL-правку локального поиска. Миграции не меняли.

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 10:15 Самара

База `d396c3d`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-68 | Активная строка MusicScope показывает повторную загрузку | Медленный повтор с двумя профилями |
| TIM-71 | Полностью повреждённая страница не заменяет историю ложной пустотой | Пустой и частично повреждённый ответы |
| TIM-160 | Заголовок сезона и название эпизода занимают не более двух строк | Длинные названия в компактном окне и диктор |
| TIM-92 | Последний замер размера кэша остаётся видимым при повторе и ошибке | Повторный замер, сбой и очистка |
| TIM-96 | Удержание Escape не закрывает окно после выхода из полноэкранного режима | Два раздельных нажатия и удержание |
| TIM-84 | Объяснение нативной рекомендации называет известную подборку или площадку | Приоритет персонального сигнала и запасная подпись |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 10:30 Самара

База `5f0f088`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-87 | Карточки закреплений сохраняют ID при перестановке | Tab и переупорядочивание записей разных профилей |
| TIM-92 | Буфер старых вариантов обложек вытесняет их в порядке поступления | Завершение замены и переполнение буфера |
| TIM-158 | Фокус на узле EQ прокручивает настройки к графику | Tab и ручная прокрутка при 800 × 400 и 150% |
| TIM-95 | Сфокусированная карточка видео видна в прокрутке | Tab и Shift+Tab в нескольких рядах |
| TIM-80 | Скрытые пути не запускают переиндексацию по событиям наблюдателя | Смешанный пакет и переименование видимого файла в скрытый |
| TIM-106 | Статус аудиореакции отличает выключение от недоступности из-за фона или контраста | Трек, оба режима и RU/EN |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 10:45 Самара

База `bbe7c8a`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-96 | Шкала перемотки объявляется недоступной, сохраняя значение и диапазон | Проверить UIA, Tab и чтение позиции |
| TIM-68 | «Вся история» не перезаписывает фильтр журнала | All/Local в обоих сочетаниях |
| TIM-92 | Предзагрузка Jellyfin/OpenSubsonic требует исходный профиль | Связанная карточка без профиля и сервер по умолчанию |
| TIM-84 | Обе поверхности не применяют устаревшие реакции | Смена трека между отрисовкой и нажатием |
| TIM-71 | Отключение отправки не прерывает отдельно разрешённое чтение | Задержанное чтение и отзыв согласия |
| TIM-160 | Пропавший локальный файл сообщает об ошибке без остановки музыки | Удаление файла, поздний результат и восстановление |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 11:00 Самара

База `ccde05a`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-95 | В настройках метка последнего раздела не объявляется активной навигацией | Видео, настройки и возврат |
| TIM-106 | Превью отличает системное уменьшение движения от выбранного Static | RU/EN, диктор и системное переключение |
| TIM-87 | Карточки недавних треков привязаны к записи, а не позиции | Новый трек и одинаковые ID из разных профилей |
| TIM-158 | Доступное имя действия EQ называет выход и назначаемый или отключаемый пресет | Два устройства с разными назначениями |
| TIM-80 | Непредставимые в UTF-8 пути не ломают индексацию соседних видео | Полный и фоновый обход Unix |
| TIM-92 | Сессионный кэш текстов включает в оценку память встроенных переводов | Давление на лимит при длинных переводах |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Карточки Linear не меняли.

## Цикл Linear: 10 декабря, 11:15 Самара

База `a9c6e1e`; правки существующих сценариев.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-160 | «Назад» восстанавливает прокрутку каталога, новая деталь начинается сверху | Каталог и вложенная прокрутка |
| TIM-96 | Нажатие Play после конца ролика не ставит повтор на паузу | Подтверждение состояния pause и ожидающий seek |
| TIM-84 | Если отметка уже убрана, Undo не сбрасывает видимый список | Два окна и отказ хранилища |
| TIM-71 | Ожидающий отзыва запрет не позволяет читать историю | Отказ сохранения, запоздалый результат и повтор |
| TIM-87 | Диктор называет площадку вместе с действием при сбое загрузки | Два источника и Tab в смешанной ленте |
| TIM-106 | Отложенное применение оформления не объявляется сохранением; повтор продолжает журнал | Временный сбой записи, повтор и перезапуск |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Все строки таблицы описывают срезы; задачи целиком не закрыты.

## Умные рекомендации: 10 декабря, 11:20 Самара

База `e01bbc1`; приоритет реализации из существующей очереди Linear.

| Карточка | Реализация | Остаток |
| --- | --- | --- |
| TIM-84 | При составлении следующей партии учитываются исполнители в хвосте из 20 прошлых записей, а старые связи между исполнителями сохраняют затухание после нормализации | Контролируемые истории, неизменность результата для одинакового seed; полный объём источников отдельно |
| TIM-86 | Живая волна один раз запрашивает следующую партию, если непустая партия не дала новых треков | Смешанные и исчерпанные партии, отмена; политики TIM-70 отдельно |
| TIM-87 | В компактном окне очередь не перекрывает страницу станции из «Для вас» | 800 × 400 при 150%, медленный запуск и ошибка |
| TIM-137 | Радио трека или артиста переводит фокус в очередь, только когда она заменяет основной экран | Нативная клавиатура и возврат; mood и параметры отдельно |
| TIM-85 | «Сохранить» и результат привязаны к исходному MusicScope и текущей ревизии очереди | Переключение All/Local во время сохранения; дневные снимки отдельно |

Сборку, тесты, ревью, профилирование, визуальную проверку и CI не запускали.
Все строки таблицы описывают срезы; задачи целиком не закрыты.

## Functional Completion: 10 декабря, с 11:30 Самара

База `590bf8f`. Вместо локальных правок ведём функциональные цепочки.
Распределение на следующие волны: 40% рекомендации, 25% новые музыкальные
поверхности, 20% архитектура и производительность, 15% интеграции.
Опубликовали только в `implementation/ui-integration`.

| Карточки | Законченный срез | Что осталось |
| --- | --- | --- |
| TIM-84 | Измеренный факт прослушивания локального файла → однозначная строка истории → более сильный сигнал Taste Profile → существующее ранжирование | Сигнал текущего процесса, не постоянное связывание измерений; другие кандидаты и TIM-70 отдельно |
| TIM-85 / TIM-87 / TIM-171 | Реальная локальная история и медиатека → дневной снимок на диск → «Для вас» → проверка файлов → очередь → сохранение обычного плейлиста | Только All/Local и текущие Familiar/Discoveries; другие жанровые/недельные полки, источники и управление секциями отдельно |
| TIM-86 / TIM-137 | Существующее меню альбома/плейлиста/подборки → точные записи выбранного профиля → радио Mediadeka → обычная очередь, реакции и Stop | Полная матрица источников/настроений и политика TIM-70; пустой результат не заменяет очередь |
| TIM-153 / TIM-156 | Сохранённое офлайн-правило → проверенные оригиналы/аудиокэш → одна проекция для строк и счётчика → повторная проверка перед очередью | Другие музыкальные признаки, классы доступности и подтверждение очистки; приоритет сети онлайн не менялся |
| TIM-88 / TIM-138 | Измеренная история → фильтр MusicScope и периода → измеренные итоги, количество, фактический источник и рейтинги | Альбомы/жанры без надёжной привязки и отдельное отображение разрешённых данных ListenBrainz |
| TIM-71 | [Пакет регистрации и барьера отправки](integrations/listenbrainz.md#пакет-активации-durable-outbox-tim-71) | Реестр на 68, 69–71 зарезервированы; ни DDL 72, ни отправка не активированы |
| TIM-70 / TIM-170 / TIM-73 | Не включены в этот набор коммитов | Политики выбора и явного назначения; подтверждённое canonical identity и сохранение |

Дневная подборка ограничена четырьмя слотами на профиль приложения: два
пространства и два режима, до 20 треков и 512 КиБ на слот. День по UTC;
повторное открытие читает снимок, явное обновление может пересобрать его.
Все цели карточек целиком не закрыты. Сборку, тесты, ревью, профилирование,
визуальную приёмку и CI не запускали; статусы Linear не повышены.

## Functional Completion: 10 декабря, с 11:45 Самара

База `a1698de`; сквозные правки опубликованы в рабочей интеграционной ветке.

| Карточки | Реализация | Что осталось |
| --- | --- | --- |
| TIM-85 / TIM-87 / TIM-171 | «Недавно добавленное»: старейшее известное текущее вхождение локального пути → 30 дней → два сохранённых слота All/Local → отдельная полка, обновление, запуск и обычный плейлист | Нет даты первого добавления за пределами имеющихся записей; недельные подборки, «На повторе» и другие источники отдельно; нативная проверка |
| TIM-84 | Персональные части микса и волны читают свежие снимки точного аккаунта перед штатной сетью; проверяются профиль, исходный ID и поколение кэша, запросы ограничены | Проверки двух профилей, отзыва, устаревания и relink; локальный Daily не стал сетевым |
| TIM-70 / TIM-170 | Явный источник сохраняет точную привязку, а после отказа предлагает повторить тот же путь или отдельно перейти к обычному выбору; инспектор различает выбор и фактический вывод | Остальные автоматические политики и назначения лайков/плейлистов; сценарий перепривязки и позднего результата |
| TIM-73 | Карточки показывают существующие MBID/ISRC с источником; офлайн-решение различает конфликт, неполное доказательство и отсутствие совпадений | Ручное сохранение требует canonical claims и recording-идентичности из 69–71; новых API-запросов не было |
| TIM-153 / TIM-156 | Та же офлайн-проекция показывает проверенный оригинал, загрузку или временный кэш выбранной версии | Очистка без безопасного общего подтверждения не менялась; проверка удалённого файла и смены профиля |

Реализация без сборок, тестов, ревью, профилирования, визуальной приёмки и CI.
Карточки отмечаются как частично реализованные без закрытия. В `main`
ничего не сливалось, миграции не менялись.

## Functional Completion: 10 декабря, с 12:00 Самара

Опубликованные ветки сценариев от `c7c9b88`:

| Карточки | Реализация | Что осталось |
| --- | --- | --- |
| TIM-85 / TIM-87 / TIM-171 | «На повторе»: фактически измеренные отдельные прослушивания → локальный снимок на 30 календарных дней → отдельная полка, обновление, запуск и плейлист. Не менее двух воспроизведений ≥ половины известной длительности; до 20 доступных файлов | Варианты сервисов, другие категории и нативная проверка |
| TIM-88 / TIM-138 | Сравнение измеренного времени и distinct-прослушиваний с предыдущим равным отрезком в том же MusicScope; отсутствие замеров и частичное покрытие обозначены | ListenBrainz 72, точные альбомы и жанры, нативная проверка |
| TIM-84 | Волна и радио передают уже сформированную ограниченную партию дальше, а неизменённый пул после Антислопа использует вычисленный ранг. При смене очереди или состава нужен повторный расчёт | Сравнение детерминированности и замеры в следующей фазе |

Раздельные срезы завершили явное действие лайка для точного подключения
с повтором только исходной команды (TIM-70/170) и переиспользование
компилированного состава умного плейлиста при сортировке (TIM-92/153).
Политики по умолчанию и межпроцессная версия привязки лайков ещё открыты.
Сборку, тесты, ревью, профилирование, визуальную приёмку и CI
не запускали. Изменения не вливались в `main`.

## Functional Completion: 10 декабря, с 12:15 Самара

База `d089204`; реализация в `implementation/ui-integration`.

| Карточки | Реализация | Что осталось |
| --- | --- | --- |
| TIM-85 / TIM-87 / TIM-171 | «Забытые любимые»: точный лайк локального файла, измеренное прослушивание 90–365 дней назад, отсутствие наблюдаемой недавней активности → сохраняемый снимок All/Local → отдельная полка, запуск и обычный плейлист | Нет догадок о внешней истории; нативная проверка, другие типы и профили |
| TIM-86 / TIM-137 | Локальная волна без аккаунта использует реальные доступные файлы и текущую очередь; «Знакомое»/«Открытия» применяется к следующей партии без смены текущего трека | Непрерывный контрол, поддержанные настроения, полная матрица источников и приёмка |
| TIM-88 / TIM-138 | Рейтинг → детализация измерений по стабильной идентичности и дням того же периода/MusicScope → возврат и повтор | Link к отдельному журналу запусков требует точного идентификатора; LB, жанры и альбомы отдельно |
| TIM-153 | «Сохранить копию» умной подборки → явное имя и счётчик → точные проверенные локальные оригиналы → обычный плейлист в одном сохранении | Внешние и защищённые треки не копируются; нативно проверить изменение файла во время подтверждения |
| TIM-70 / TIM-170 | Существующее «В плейлист» сохраняет точную цель и привязку, читает состав перед записью и даёт повторить ту же операцию; неизвестный состав не допускает слепой повтор | Нативные сценарии отказа/перепривязки и массового UI, глобальные политики и идемпотентность между клиентами |

Сборку, тесты, ревью, профилирование, визуальную приёмку и CI не запускали.
Нет реальных API-запросов в этой работе, миграций и изменений `main`.

## Functional Completion: 10 декабря, с 12:26 Самара

База `4de258d`; новый этап музыкальных цепочек в `implementation/ui-integration`.

| Карточки | Реализация | Что осталось |
| --- | --- | --- |
| TIM-85 / TIM-87 / TIM-171 | Локальный лайк → точный непустой тег исполнителя → другие проверенные треки → «Любимые артисты», сохранённый снимок, запуск и плейлист. Дополнительные полки сгруппированы отдельно от Daily | Тегов недостаточно для fuzzy identity или внешних профилей; управление полками и нативная проверка |
| TIM-86 / TIM-137 | Слайдер локальной волны изменяет реальный ранг и приоритет знакомого/нового при первой и следующих партиях, не меняет текущий трек или уже добавленные записи | Настроение, восстановление настройки и приёмка; оригинальное радио не менялось |
| TIM-70 / TIM-170 | Приоритет площадки включает точный профиль, отображает ожидание сохранения; playback применяет его на текущей привязке со следующей загрузки и объясняет обычный fallback при недоступности | Strict/Manual и оставшаяся матрица правил, повторная привязка и нативная проверка near-EOF |
| TIM-153 | Правило «Год релиза» сохраняется и использует точный локальный кэш активного аккаунта и региона; неизвестный год не совпадает | Локальный/теговый год отсутствует в текущем контракте; проверка при смене аккаунта и открытии новых данных |
| TIM-73 | Карточки объясняют основания уже подтверждённых межкаталожных ссылок отдельно от исходного MBID/ISRC | Ручной выбор без офлайн-поставщика кандидатур и canonical claims 69–71 не включён |

Без сборок, тестов, ревью, профилирования, визуальной приёмки, CI и слияния в `main`.

## Functional Completion: 10 декабря, с 12:45 Самара

База `cb8e0e3`; продолжены существующие музыкальные сценарии без изменения `main`.

| Карточки | Реализация | Что осталось |
| --- | --- | --- |
| TIM-84 | Сигналы неактивных аккаунтов не влияют на смешанный профиль; подтверждённая запись с наблюдаемым стартом, лайком или недавним пропуском не получает бонуса новизны даже под другим ID | Долгосрочный измеренный сигнал и приёмка с двумя профилями и альтернативными ID |
| TIM-85 / TIM-87 / TIM-171 | «Открытия недели»: профильный снимок на UTC-неделю в All и Local, реальные доступные файлы и достаточное покрытие локальной истории, обновление, запуск и сохранение. У «Для вас» сохраняется выключатель персонализации; «Недавно добавленное», очередь, ручное радио вне Home и обычная медиатека остаются доступны | Управление полками, другие подборки с подтверждёнными метаданными, нативная проверка повтора настройки и отмены активных задач |
| TIM-86 / TIM-137 | Слайдер открытий локальной волны восстанавливается после перезапуска, применяется к будущим партиям, показывает повтор при отказе записи | Настроение по существующим данным, полная матрица источников и приёмка |
| TIM-70 / TIM-170 | «Только этот профиль» действует со следующей загрузки; при недоступности плеер не меняет источник без явного выбора пользователя. Повтор по настройке и разовый автоматический маршрут разделены | Полная матрица MusicScope и назначений, повторная авторизация, кэш и граница плавного перехода требуют проверки |
| TIM-156 | Фоновая сводка фактических объёмов и действующих лимитов кэшей со статусами неизвестных/частичных данных; оригиналы не обходятся | Подтверждение и безопасное удаление временного аудиокэша, нативная приёмка |
| TIM-88 / TIM-138 | Фильтр фактического источника аудио независимо от MusicScope ограничивает измеренную статистику, сравнение периодов, рейтинги и детализацию | Альбомы/жанры не показываются без точной связи с измерениями, внешние снимки и приёмка отдельно |

Сборки, тесты, ревью, профилирование, визуальную приёмку и CI не запускали.
Нет миграций, активации отправки ListenBrainz или реальных запросов к MusicBrainz.

## Product Polish 4

База `eb35a3493062149148382da72723b87e9d0c281a`, ветка
`wave/product-polish-4`. Волна H не входит в объём. Сетевой отчёт в
постановке охватывает 4 мин 58 с и 1187 событий без вытеснения; исходного
JSON в Git нет. Источник серии из 17 HTTP 401 по этим агрегатам неизвестен.

| Направление | Приёмка |
| --- | --- |
| TIM-122, сессии Spotify | Раздельно измерить подключения и чтение, проверить изоляцию и смену авторизации, отмену и shutdown без регрессии воспроизведения. |
| TIM-122, HTTP и Яндекс Музыка | Связать новые ответы с источником и причиной, обезличить объекты в пределах одного экспорта. |
| TIM-92 / TIM-141, кэш и изображения | Отдельно измерить холодный и тёплый проход, сохранить правила retry, TTL и профильную изоляцию. |

[Маршрут повторной диагностики](quality/external-acceptance.md#повторная-диагностика-сетевого-маршрута)
выполняется на разрешённом тестовом профиле. До него экономия трафика и
ускорение живого Spotify не подтверждены. Облачный Linux не имеет
development-пакета GLib, поэтому локальный `cargo check --locked --lib`
базы остановился на `glib-sys`. Кроссплатформенные проверки и Windows
Snapshot относятся к дальнейшей приёмке интегрированной ревизии.

## Product Polish 3

База `84864ac4eeb47006b50a9355991ce697e0011067`, [PR #111](https://github.com/starsinc1708/mediadeka/pull/111).
Ветка `wave/product-polish-3` находится в `C:\git\mediadeka-polish` и использует
собственный `app2\target`. Последний интегрированный Windows x64 снапшот
находится в `C:\git\mediadeka-open\dist\snapshot-84864ac4`.

| Задача | Приёмка волны |
| --- | --- |
| TIM-172 | Один сценарий на синтетическом профиле с loopback, сбоем фонового обновления, завершением приложения и проверкой SQLite после запуска. |
| TIM-68 | Селектор MusicScope в обычном и минимальном окне при 96 и 144 DPI. Проверить состояния фокуса, доступности и взаимодействие с плеером. |
| TIM-67 | Изоляция фильтров и данных профилей, отмена фоновой работы, состояние очереди при навигации и перезапуске. |
| TIM-31 | Нативные материалы, состояния контролов, ввод с клавиатуры и мыши. |
| TIM-122 | Анализ отчёта Spotify и Яндекс Музыки после получения от владельца. |

Нативные кадры, деревья доступности и метаданные сборок лежат в
`app2/target/acceptance/polish-3`. Исходный `--library-stage4 ... wide`
остановился после удаления «Тихого вечера» и поиска «вечер» в оставшемся
списке. Ещё одна ошибка стенда оставляла курсор в меню на «Играть следующим»
перед открытием подменю плейлистов стрелкой вправо. После исправления данных
и выбора активного пункта весь прогон на `97519b0e` прошёл при 1920 × 1080
и 800 × 400. Проверены отбор и выбор строк, сортировка, колесо, ширина колонок,
переход к текущей записи и операции с плейлистами, включая частичный отказ.
Дополнительный прогон выявил гонку в стенде: проверка открывала назначения
плейлиста до установки проекции после массового лайка. Установка новой
проекции отменяет старый выбор и меню. Сценарий ждёт готовую проекцию и
проверяет повторный выбор обеих строк перед открытием назначений.

При 800 × 400 и 144 DPI в заполненном обзоре исходная кнопка «Открыть
медиатеку» оставляла видимой только верхнюю часть карточек. На `97519b0e`
«Моя волна» и две соседние карточки целиком помещаются над плеером.
Сравнимые файлы `home-minimum-150-all.png` находятся в `baseline/exact-home`
и `97519b0e/home`. Для показателя тёплого альбома базовый замер
8,55 мс и результат 8,59 мс не показывают ускорения. На обоих вариантах
измерено ноль запросов.

| Поверхность | Что изменили и проверяем |
| --- | --- |
| Главная | Команды в строке режима, «Подключения» прокручивает к разделу и передаёт фокус, локальный обзор открывает локальные треки. Селектор, Escape, «Для вас», фоновые обновления и возврат страницы полки покрыты `--home combined-1920` и `shelf-motion`. |
| Треки | Escape сворачивает поиск с сохранением запроса, кнопка очистки сбрасывает запрос и сохраняет фильтры площадок. Сортировка и подменю проверяются Stage4. |
| Артист и альбом | Компактная шапка артиста освобождает место для первой строки. Страницы артиста, альбома и переходы проверяются `--fluid-glass --details`. |
| Плейлист | У сохранённого списка ошибка обновления и действие остаются в короткой строке над доступными треками. Проверка с loopback `native_playlist_uses_prefetched_snapshot`. |
| Плеер и панель | Читаемая подпись пустого плеера, название вкладки в заголовке компактной панели, фокус по возвращении. Проверки `--player`, `--fluid-glass --controls` и `--high-contrast`. |
| Настройки | «Обновления» доступны из общей навигации по разделам. Сценарий `--settings` проверяет переходы, сохранение, зависимости эффектов и Tab-обход при 96 и 144 DPI. |

Сравнимый тест подготовки медиатеки описан в
[замерах проекции](quality/performance-baseline.md). Убрана нормализация
текста глобального поиска из пути подготовки строк. p50 All/Recent при
10 000 локальных треков снизился с 324,43 до 258,50 мс, при 50 000
с 1 620,18 до 1 353,72 мс. Это измерение работы фонового исполнителя.

## Product Polish 2

База от 2026-12-09 — `ac9b47e3d240054ef2bd6539976465503ab023e4`,
[PR #110](https://github.com/starsinc1708/mediadeka/pull/110). Windows/Linux/macOS
CI и Main merge verification прошли. Снапшот базы — `dist/snapshot-ac9b47e3`.
Работа идёт в `wave/product-polish-2`, `C:\git\mediadeka-polish`,
изолированный `CARGO_TARGET_DIR=C:\git\mediadeka-polish\app2\target`.
Локальные и удалённые ветки `task/product-polish` и `wave/product-polish-1` удалены после
проверки чистоты и отсутствия уникальных коммитов.

| Linear | Статус | Оставшийся критерий |
| --- | --- | --- |
| TIM-68 | In Progress | Нативная приёмка селектора на 100% и 150%, компактное и обычное окно, фокус, профиль и сохранение плеера. |
| TIM-122 | In Progress | Матрица контрактов и live-статусов, управляемые ответы, связь с Issues и независимая приёмка. Live-блокеры описаны в [USER-ACTIONS](USER-ACTIONS.md). |
| TIM-172 | Todo | Один компактный сценарий с синтетическим профилем и loopback, включая состояние SQLite после сбоев и перезапуска. |

Linear связал все три карточки по идентификаторам в заголовке PR #110.
История состояний показывает `Done` в течение четырёх секунд после merge.
Связь по заголовку применяет правило PR merge даже при описании частичной
работы. Для частичных PR использовать `Relates to` в описании и заголовок
без ID незакрытых карточек, после merge проверить историю состояний.
[Документация интеграции Linear](https://linear.app/docs/github#magic-words).

Исследование гостевых Spotify и Яндекс Музыки находится в
[сценариях внешней приёмки](quality/external-acceptance.md#сравнение-гостевых-каталогов-spotify-и-яндекс-музыки).
Авторизованные сценарии ждут разрешённого профиля. Локальная диагностика
описана в [контракте HTTP](integrations/http-transport.md#локальная-диагностика-сети).
Проверка рабочего дерева до последних двух правок Home дала
1193 passed, 0 failed, 171 ignored, strict Clippy PASS. Loopback подтверждает
один ответ 429, блокировку следующей операции и отмену до отправки.
Тест фонового продолжения дискографии отдельно проверяет, что после сбоя
немедленное повторное открытие использует сохранённые данные без повторного
вызова расширения. Сетевые бюджеты и серверные паузы сохранены.

Гостевой baseline QA воспроизвёл перекрытие фокуса плейлистов и подключений
на 800×400 при 96 DPI и симулированных 144 DPI. На промежуточной debug-сборке
(`capture,embedded-dxbc`, EXE SHA-256
`22a4d7988e4b60233db04fc94d52f1e65411e3981f3b3447525e7bdf89b782b1`)
после Tab обе цели целиком видны над закреплёнными настройками. Та же сборка
прошла Start → Home → Stop → Export через системный диалог → Clear
на изолированном гостевом профиле. У пустого отчёта проверена схема.
Чувствительные строки проверены отдельно в loopback-отчёте с событиями.
Кадры и A11y лежат в `%LOCALAPPDATA%/Temp/opencode/polish2-candidate-regression-rail*`
и `polish2-candidate-seeded-netdiag-20261209121535`.

На RX 6600M медиана от запуска baseline до наблюдаемой UIA-навигации
гостевого профиля составила 323 мс (5 из 8 успешных проб, 3 таймаута UIA).
Новый профиль до UIA приветствия — 370 мс (7 из 8, 1 таймаут). Это не
измерение Present или сравнение производительности. Сырые данные —
`%LOCALAPPDATA%/Temp/opencode/polish2-startup-baseline-20261209120615`.
Остаток — повторная независимая проверка итоговой ревизии, нативная матрица,
волновой CI, post-merge проверка и Windows x64 snapshot.
Волна H и публикация Beta не входят в работу.

## Product Polish 1 — история интеграции

Владелец остановил новые крупные функции; волну H не начинать.
Актуальные `origin/main` и PR #109 подтверждены:
`7f2fa93dd1ea7a7be00180c179ad25d6f19770e7`, merge verification PASS.
Linear проверен через Windows Credential Manager `Mediadeka.Linear` и GraphQL:
workspace `timofey-argus`, team `my-projs`/TIM, 11 проектов с меткой Mediadeka;
исходно 151 карточка, 37 Done / 4 In Review / 2 In Progress / 4 Todo / 104 Backlog.
TIM-68, TIM-122 и TIM-172 назначены ограниченными частями в In Progress;
крупные карточки не закрываются. Остатки TIM-92/30/141 сохраняются.

MAIN LEAD: `task/product-polish`, `C:\git\mediadeka-polish`,
`CARGO_TARGET_DIR=C:\git\mediadeka-polish\app2\target`, Rust 1.100.0.
Все временные доказательства — `%LOCALAPPDATA%\Temp\opencode\polish-*`.
Используется private Win32 desktop без `SwitchDesktop`, изолированные профили,
без пользовательских credentials. Первые три explore-агента не работали
из-за лимита OpenCode Go; повторные исполнители явно используют
`openai/gpt-6.1-sol`. Ruflo MCP в доступном каталоге инструментов отсутствует.

| Направление | Владелец / ветка | Выполнено и остаток |
| --- | --- | --- |
| Reliability | API Sol, `task/polish-api`, отдельный `mediadeka-polish-api/app2/target` | `e6ecbbd5` → `37ff02e0`: повтор discovery после semaphore и немедленный retry Web API `QUOTA_EXCEEDED`. `0ca97a89`/`257b8048` → `e93a94d9`/`9490b4f5`: общий Flight полного списка лайков Яндекса по профилю/отпечатку гранта. Baseline/патч: discovery 2→1, quota 3→1 попытки; Яндекс 2→1 HTTP на пересекающуюся пару разных треков. Provider-тесты автора 220/0/57, 4 новых loopback-сценария; оба source-review APPROVED. Live-сценарии открыты. |
| UX / GUI settings | Settings Sol, `task/polish-settings` | `e6e3d99d` принят как `0b60c50d`: General, Genius в Connections, typography в Appearance, Library & storage, последовательные полноширинные секции, ключи данных сохранены. На интеграции найден и исправлен отсутствующий `id` перед `role` у нового heading; окончательное ревью/нативные кадры открыты. |
| Навигация / фильтры | MAIN LEAD | `01e03fca`/`1a5d5ba5`: глобальные tabs и существующие selectors в рейке, видео-навигация вместо музыкальной, возврат музыкального `PageState`, устранение двойного чтения видеотеки. Три регрессии фильтров/Space: baseline 23 pass / 3 fail, patched 26 pass; routes 20 pass. Ревью нашло поздний video-detail и конфликт Tab: regression сначала FAIL, затем исправлен; GUI source-review APPROVED `1a5d5ba5`. Убраны дубли sign-in CTA главной, не подключения. |
| Performance | Performance Sol | Только source-supported кандидаты: preload recovery до первого окна, повтор projection при возврате, offscreen scroll-fade pass. Не оптимизированы без замеров. Частоты кадров, RAM/VRAM и live-трафик NOT VERIFIED. |
| Exploratory QA / review | Независимый QA Sol | Нашёл три подтверждённые регрессии фильтров. Source-review настроек APPROVED исходного SHA, не нативная приёмка. После финального diff требуется повтор. |

Интеграционные локальные проверки на чистом `eefeac40`: Rust 1.100.0,
`capture,embedded-dxbc`, lib **1184 pass / 0 fail / 171 ignored**,
fmt и strict all-target Clippy PASS. Architecture/GUI/docs/comments PASS
(95 документов; финальный docs-diff проверяется повторно перед PR).
Первый полный прогон выявил старое ожидание TorrServer в музыкальном toolbar:
тест адаптирован к согласованной видимости только в Video, без снятия проверок.

Промежуточный повтор на `f29e6923`: Clippy PASS, lib **1183/1/171**. Новый loopback-тест
Яндекса упал на чтении заголовков с WinSock `WouldBlock` (10035):
accepted socket у nonblocking listener не возвращён в blocking mode.
Это дефект фикстуры, не основание ослаблять retry/таймауты или объявлять
последний прогон зелёным. Исправление `d5046163` → `e5f84c09` возвращает
accepted socket в blocking mode; delayed-header reproducer подтвердил
ошибку до исправления, после — 5 целевых тестов и 20 контролируемых
прогонов без падений. На итоговом коде `bc8c3e6d`: **1185 pass / 0 fail /
171 ignored**, strict all-target Clippy и architecture/GUI/docs/comments PASS.
Первый anchored settings capture подтвердил
видимость форм на wide, но оборвался в compact Appearance; диагностический
повтор со stderr выявил float-погрешность на 150% (55,999878 против 56 DIP).
`bc8c3e6d` ставит измеренный anchor на `space::XS` внутрь viewport;
строгие проверки containment не ослаблены.

Нативные доказательства:

- Baseline production: `polish-baseline-native-settled`, обычный гостевой
  вход, Home/History/Tracks/Albums/Artists/Playlists/Settings/Video.
  Ранние чёрные кадры остаются INCONCLUSIVE; helper исправлен: точный HWND
  Mediadeka и ожидание готовности, а не первый `MainWindowHandle`.
- `polish-before-video`: baseline 1440×900 и 800×400.
- `polish-final-video`: `eefeac40`, capture EXE
  `b1b74a0e34a642a5165fed0591b48877564b4e5da0a6a7c3bf64f67a94fa07c8`;
  независимая ограниченная приёмка трёх размеров, Tab/Enter и возврата
  открытого сериала. Первоначальный 150% прогон не принят из-за px/DIP в harness.
- `polish-final-video-dpi`: `30aa16b4`, только исправление единиц harness,
  EXE `d5cc6c9afb2d34f6c7da9920629de57bd7f4cffe5904d0a5a06fb50407d91fa1`;
  четыре размера, включая 800×400 DIP / 144 DPI, PASS. Независимый QA
  подтвердил ограниченную 150% пробу; постер 138 px = 92 DIP, ratio 2:3.
- `polish-final-settings`: `eefeac40`, 1920×1080 и 800×400 при 96/144 DPI;
  Tab/Enter, Escape/focus restore, сохранение typography, очистка обложек
  без потери очереди/профиля. Независимо приняты ограниченные кадры entry,
  Appearance, typography, jumps, validation. Last.fm/ListenBrainz form
  PNG были offscreen: tree-presence не является доказательством; исправление
  capture `01422028` → `5558ed28` переносит позиционирование на измеренные
  anchors и проверяет геометрию полей. Финальный
  `polish-final-settings-visible` на чистом `bc8c3e6d` прошёл три размера:
  PNG/tree содержат видимые формы и `capture_geometry`. Capture EXE SHA-256
  `d963643d895b0780902064510b42d77675823b4879602e422ca846d6ee80ca7b`;
  независимый QA APPROVED всех шести form-пар (два сервиса × три размера),
  включая PasswordInput, маскирование, фокус и strict containment.
- Production `polish-production-eefeac40`: реальный EXE, все перечисленные
  гостевые страницы, global return и resize 800×400; не только фикстуры.
  Отдельный `polish-release-smoke-eefeac40`: UIA Window, Windows close, exit 0.

Предварительный **локальный snapshot ветки**, не Beta и не merge `main`:
`C:\git\mediadeka-polish\dist\snapshot-eefeac40`.
EXE `Mediadeka-0.2.1-preview-windows-x64\mediadeka.exe`, SHA-256
`82ad03cafa556802f97dbe772287204f0e2f12f6acb62041f813178376d992b6`;
ZIP SHA-256 `6cc5653468e715ad75db76456da105fc44302de0eef07f6df8f5b48f030929ce`.
Rust 1.100.0, release, только `embedded-dxbc`, `working_tree_dirty=false`.
Манифесты, полные логи и environment inventory лежат рядом с `polish-*`.
Фактический стенд имеет RX 6600M, а не целевую RTX 3060; GPU/display
performance на RTX не подтверждена.

Локальная приёмка ограниченного пакета и source-review завершены; это не
завершение всех трёх Polish-итераций. Следующее конечное действие —
один интеграционный PR `wave/product-polish-1` с Windows/Linux/macOS CI;
не считать его влитым или волну законченной до проверки GitHub. После merge
пересобрать snapshot на merge SHA и повторить smoke.

Остаток полировки: нормализованная безопасная HTTP-телеметрия отсутствует
(текущие счётчики агрегатные; librespot/Soloist/WebView не покрыты общим ureq),
live-замеры и полная причинность ошибок владельца NOT VERIFIED. Требуется
явно разрешённый изолированный профиль Spotify/Яндекса; не копировать
пользовательский vault. Далее — cache-first/SWR и повторные открытия,
организация полок Home/меню, полная согласованность фильтров и измеренное
профилирование. Из source-QA остался существующий конфликт Tab индексов
connection/primary в Settings при нескольких аккаунтах, не проверенный гостем.
TIM-68/92/122/172 целиком не закрывать, TIM-31/67 не считать принятыми по этим
ограниченным кадрам. Новые крупные функции и волну H не начинать.

Волна G завершена: [PR #108](https://github.com/starsinc1708/mediadeka/pull/108)
влит в `main` как `f6a04a3208cce8cb4554d2f6db9d2095401370b5`.
Windows/Linux/macOS CI и
[Main merge verification](https://github.com/starsinc1708/mediadeka/actions/runs/47981620016)
прошли. Активны миграции 1–68. Снапшот волны G — `dist/snapshot-f6a04a32`.

Это база интеграции Acceptance & Consolidation. Итоговый merge SHA и
состояние `main` определяются по GitHub и фиксируются в Linear по итогам
PR. Перед возобновлением сверь удалённый `main`, `git status --porcelain`,
worktrees и карточки Linear. Волну H не начинать.

## Acceptance & Consolidation

Проверены все 18 исходных карточек `In Review`. Дельта приёмки —
`dddf492760e8dc2edbd30f7e9a79861e7eb5d854`,
`task/acceptance-review-backlog`, worktree `C:\git\mediadeka-acceptance`,
изолированный `app2/target`. В этом же PR ведутся код и handoff.

| Состояние по результатам аудита | Карточки |
| --- | --- |
| Собственные критерии приняты, `Done` после merge и проверки | TIM-27, TIM-142, TIM-143 |
| Остаются `In Review` | TIM-31 — визуальные проверки; TIM-67 — сквозной нативный MusicScope; TIM-93 — аппаратный тракт; TIM-158 — собственные критерии и TIM-108 |
| `Todo` | TIM-79, TIM-80 |
| `Backlog` | TIM-61, TIM-68, TIM-71, TIM-73, TIM-78, TIM-92, TIM-95, TIM-96, TIM-110 |

До интеграции: 151 карточка, 34 Done, 7 In Review, 2 In Progress,
4 Todo, 104 Backlog. После подтверждённого закрытия трёх карточек ожидаются
37 Done и 4 In Review; остальные числа проверяются по Linear.

Исправлены сохранение и общий Retry языка/интеграций, изоляция фильтров
MusicScope и очистка устаревших видов при disconnect/reconnect, подписи
профилей History, стабильная геометрия массового меню smart-плейлиста и
загрузка локальных назначений, возврат viewport после Win32 fullscreen,
блокировка редактирования EQ на неподдерживаемом тракте и при bypass,
а также завышенная формулировка подтверждения bit-perfect. TIM-142 получил
воспроизводимый офлайн-базис и критерии оценки.

Объединённое ревью TIM-27 выявило ещё один пограничный случай: повторная
отправка сохранённого ID теперь замещает неудачную запись, чтобы общий Retry
не вернул устаревшее значение. Случай добавлен к `--settings-save`.

Нативные доказательства сохранены вне worktree:
`%LOCALAPPDATA%\Temp\opencode\mediadeka-acceptance-f6a04a32`.
TIM-27 — `8222de7e-settings-save`; TIM-142 — `tim_142_offline_ranking_baseline`;
TIM-143 — `dddf4927-native-fullscreen-801x401`,
`dddf4927-fullscreen-private-desktop` и `dddf4927-smart-selection-*`.
Для TIM-143 использовались скрытые тестовые окна и `ao=null`; широкий
fullscreen принят на отдельном Win32 desktop. Полный lib-прогон 1167/0/171
на `8222de7e` является историческим; итоговые результаты относятся к SHA
интеграционного PR.

Внешние действия см. в [USER-ACTIONS](USER-ACTIONS.md): TIM-73 — публичный
контакт MusicBrainz и ограниченная проба API; TIM-93 — изолированный WASAPI
Exclusive и цифровой захват. ADR-019 остаётся `proposed`, TIM-102
заблокирован. После merge — локальный Windows x64 Release Snapshot и smoke;
Beta не публикуется. Следующие задачи автоматически не назначаются.

## Политика CI и handoff

После волны f отдельный postmerge docs-PR не создаётся: `WORK-STATUS`, handoff
и мелкие обновления документов входят в следующую функциональную волну.
Merge SHA, ссылки на PR, CI и снапшоты фиксируются в Linear сразу после merge.
Полный CI запускается одним PR волны в `main`; task-ветки в ветку волны проходят
локальные целевые проверки и независимое ревью. `skip-ci`, обход branch
protection и ослабление обязательных проверок не используются.

## Распределение направлений

MAIN LEAD — единственный владелец интеграционной ветки, общего реестра
`MIGRATIONS`, Cargo workspace-зависимостей, `INDEX.md`, `GRAPH.md`, `SPEC.md`,
`WORK-STATUS.md` и итогового CI. Владельцы направлений присылают проверенные
коммиты; LEAD принимает их после ревью, проверки зависимостей и совместимости.

| Направление | Карточки | Границы |
| --- | --- | --- |
| MAIN LEAD | MusicScope, главная, ListenBrainz, MusicBrainz, рекомендации, аудиоанализ, Fluid Glass, нативная приёмка, Beta, архитектура, миграции, интеграция, CI | этот worktree и `wave/integration-*` |
| Search & Cache | TIM-57, TIM-92 и зависимости | поиск, FTS, кэш, инвалидация |
| Video Ecosystem | TIM-59 и зависимости | видео, TorrServer, видео-поверхности |
| Audio Engine | TIM-58, TIM-93, TIM-94 и зависимости | DSP, вывод, аудиотракт |
| Backup & Device Sync | TIM-107, TIM-61, TIM-140 и зависимости | backup/restore, экспорт, sync |

## Принятые результаты

| Источник | Ревизия | Что принято | Граница |
| --- | --- | --- | --- |
| Предыдущая волна | `425141a2` | MusicScope 64/65, ListenBrainz, canonical identity, taste profile, стабилизация, research/UX, Beta-аудит | нативная/визуальная приёмка оставалась открытой |
| Волна 2026-12-07b | `d45f7e1c`, PR #100 | `SpaceSwitcher`, `HomeSpace`/`HomeMode`, `space.*`, capture-сценарии | полная матрица A01–A20 и `--musicscope-ux` не закрыты |
| Postmerge handoff | `6d1bd518`, PR #101 | состояние main, CI, snapshot `dist/snapshot-d45f7e1c` | документы и handoff |
| Backup & Sync | `66e7023e` (merge), ветка `048d1b6b` | `storage/backup.rs`, CLI export/preview/import, partial export, remapped pins/history, preview=import, `format_version = 2`, `profile-backup.md`, ADR-019 | GUI-страница и TIM-102/103/123/163 открыты |
| Audio Engine | `0a18a70d` + `9c21d391` | `playback/output.rs`, режимы вывода, `EqPreset`, AutoEQ, `loudnorm`, ADR-017, `audio-pipeline.md` | аппаратный exclusive/bit-perfect — NOT VERIFIED |
| Video Ecosystem | `3843b316` | `app2/src/video`, модель, идентичность, прогресс, маршруты, ADR-018, `video-library.md` | экраны, провайдеры, плеерные функции и миграция 67 — следующие задачи |
| Search & Cache | `0c5841ef` | `SearchQuery`/normalization, FTS5-заготовка, fuzzy fallback, `storage/cache`, `local-search.md` | живой поиск, release/100k, Ctrl+K и benchmark TIM-141 открыты |

Все четыре task-ветки слиты; TIM-107 дополнительно принят в
`wave/integration-2026-12-07d` (`048d1b6b`). ADR перенумерованы:
**017 — audio output modes**, **018 — video library**, **019 — device sync**.

TIM-107 после первого merge выровнял preview с import и поднял
`format_version` до 2; pre-release копии версии 1 отклоняются явно. Это
заменяет временный legacy digest fallback из `dabe0be9`/`2adf87ad`.

CI wave c выявил дефект аудиотракта: `audio-reload` вызывался при каждом
`Command::Load` и на внутренней аудиодорожке возвращал `MPV_ERROR_COMMAND`.
Исправление `9c21d391` удалило команду и сделало повторный режим вывода
no-op; libmpv переоткрывает выход по `UPDATE_AUDIO` у `audio-exclusive`,
а `af`, `volume` и ReplayGain применяются своими свойствами. ADR-017 и
`audio-pipeline.md` приведены в соответствие.

## Волна 2026-12-07e (влита в main)

- База `f04bb043`; ветка `wave/integration-2026-12-07e`, worktree
  `C:\git\mediadeka-integration-c`. Первый коммит `f63671c0`: активация миграций
  66 (FTS5) и 67 (видеокаталог) и перераспределение резервов 68–79.
- Объём волны — видимые пользовательские функции, а не новые контракты.
- Параллельные направления волны:
  | Направление | Ветка | Worktree | Карточки | Результат для пользователя |
  | --- | --- | --- | --- | --- |
  | Video | `task/TIM-80-95-video-library` | `C:\git\mediadeka-video` | TIM-80, TIM-95 | подключение папки, каталог, экраны фильмов и сериалов |
  | Search | `task/TIM-78-79-search-ui` | `C:\git\mediadeka-search` | TIM-78, TIM-79 | Ctrl+K и локальный поиск на FTS5 |
- Обе ветки влиты в волну (`610cf53a`, `2f105894`); объединённое дерево:
  fmt pass, clippy `--all-targets -D warnings` pass, lib-тесты **1091 passed,
  0 failed, 165 ignored**, xtask `--docs --comments` pass.
- Визуальная приёмка влита (`4c3bcd35`, ветка
  `task/TIM-80-95-visual-acceptance`): сценарии `capture-window`
  `--video-library <кадры> seeded|empty` и `--search-palette <кадры>`, кадры
  1440×900 и 800×400 с JSON-доказательствами. Постеры 148×222 при ratio 0,667;
  палитра — 8 строк в 4 группах, строка 36 DIP, подсветка ровно одной строки,
  Esc закрывает и возвращает фокус.
- Кадры вскрыли и исправили 5 дефектов UI: дубликат узла доступности на
  «Обзоре», дубль «Смотреть» вместо имени файла, невидимый курсор меню
  (`ControlVariant::MenuItem` без фона active), обрезка подписей и выход за
  нижнюю границу окна у палитры на 800×400.
- Открытые ограничения: `aria-activedescendant` палитры не выставляется
  (фокус остаётся в поле — нужен отдельный контракт доступности); на 800×400
  постер 225 DIP не помещается в область прокрутки ~160 DIP; вкладка
  «Продолжить» наполняется только из плеера (TIM-96).
- Следующие в очереди после приёмки этих двух: GUI резервного копирования
  (TIM-107 остаток) и графический EQ (TIM-158).
- Snapshot базы волны: `dist/snapshot-f04bb043`
  (`Mediadeka-0.2.1-preview-windows-x64.zip`, smoke: окно 571 мс, exit 0).
- Проверки на объединённом дереве волны (`CARGO_TARGET_DIR=D:\target\wave-c`,
  Rust 1.100.0, feature `capture`, Windows x64): `cargo fmt --all -- --check`
  pass; `cargo clippy --all-targets -D warnings` pass; `cargo test --lib` —
  **1091 passed, 0 failed, 165 ignored**; `xtask quality --docs --comments`
  pass. Те же проверки прошли в CI PR #104 на Windows, Linux и macOS.
- Приёмка кадров: `capture-window --video-library … seeded|empty` и
  `--search-palette …` на 1440×900 и 800×400; постеры 148×222 (ratio 0,667),
  палитра 8 строк в 4 группах, строка 36 DIP, Esc возвращает фокус. Кадры —
  `app2/target/acceptance/wave-e-check/` и `wave-e-visual/`.
- Snapshot волны: `dist/snapshot-69e6c3b2`
  (`Mediadeka-0.2.1-preview-windows-x64.zip`, SHA-256
  `813ffe8e…e641`, smoke: окно 825 мс, exit 0).
- Индекс поиска адресуется rowid через `local_track_search_doc`:
  `large_local_playlist_survives_restart...` (10 000 строк, 9 998 дублей одного
  пути) укладывается в доли секунды вместо прежних >60 с.

## Волна 2026-12-07f (влита в main)

- База `2d734562`; ветка `wave/integration-2026-12-07f`, worktree
  `C:\git\mediadeka-wave-f`. Влиты обе ветки: `task/TIM-107-backup-ui`
  (страница настроек «Резервная копия») и `task/TIM-158-eq-editor`
  (графический параметрический EQ).
- Объединённое дерево: fmt pass, clippy `--all-targets -D warnings` pass,
  lib-тесты **1098 passed, 0 failed, 165 ignored**, `xtask --docs --comments`
  pass.
- Back-up GUI: `app2/src/ui/settings/backup.rs` — экспорт через
  `prompt_for_new_path`, предпросмотр архива с разделами/дубликатами/
  конфликтами/пропущенными разделами и предупреждениями, Merge/Replace с
  подтверждением, сообщение о перезапуске, ошибки и индикатор, всё вне UI-потока.
- EQ: `app2/src/playback/eq_response.rs` + `ui/settings/sound/equalizer*` —
  вычисляемая АЧХ (RBJ peaking biquad), узлы 1–12 полос на лог-оси 20 Гц–20 кГц
  и ±12 дБ, drag и клавиатура, preamp с предупреждением о клиппинге, пресеты и
  импорт AutoEQ/REW, read-only при bit-perfect.
- Визуальная приёмка влита (`518bf9c1`): сценарии `--backup-settings` и
  `--eq-editor`, кадры 1440×900 и 800×400 с JSON-доказательствами (границы
  панели копии 1072×408 / 680×435, плот EQ 1070×188 / 678×188, три узла с
  проверкой позиций по gain, 9 точек кривой, peak/clipping, режим bit-perfect).
- Кадры вскрыли и исправили 4 дефекта: поле имени пресета схлопывалось
  (`max_w` без ширины), колонка предусиления разъезжалась, пояснения обрезались
  на 800×400 без `w_full`, дубль accessibility-id `settings-backup`.
- По итогам кадров добавлена подпись осей EQ (логарифмическая 20 Гц–20 кГц,
  ±12 дБ) и предупреждение о клиппинге скрыто в bit-perfect — раньше оно
  противоречило пояснению «эквалайзер обойдён».
- Не проверено: занятость копии кадром не снята (переходное состояние),
  узлы полос на краях 20 Гц/20 кГц наполовину обрезаны `overflow_hidden`,
  мышиный drag в живом окне и системные диалоги файла — только код и тесты.

- Итог волны f: `main` = `9c7af040`. Проверки PR #106: fmt, clippy
  `--all-targets -D warnings`, lib **1098 passed / 0 failed / 165 ignored**,
  xtask `--docs --comments`; CI Windows 13m23s, Linux 13m21s, macOS 20m04s
  (первый прогон macOS был `cancelled` без падавших шагов — перезапуск прошёл).
- Снапшот волны f: `dist/snapshot-9c7af040`
  (`Mediadeka-0.2.1-preview-windows-x64.zip`, ZIP SHA-256 `4911cf93…99c7`,
  EXE `b40acb40…`, smoke: окно 789 мс, exit 0).
- Кадры приёмки волны f сохранены в `app2/target/acceptance/wave-f-visual/`
  (копия профиля и EQ, 1440×900 и 800×400), сценарии в harness:
  `--backup-settings`, `--eq-editor`.
- Слитые ветки и worktree волн e/f удалены; сохранены `wip/backup-2026-12-04`,
  stash-записи и пользовательские данные.

## Волна 2026-12-08g (влита в main, исторический handoff)

- База `18716f8e`; ветка `wave/integration-2026-12-08g`, worktree
  `C:\git\mediadeka-integration-c`. Task-worktrees волны: `g-search`, `g-video`,
  `g-audio`, `g-backup`, `g-music`.
- Направления:
  | Направление | Ветка | Worktree | Карточки |
  | --- | --- | --- | --- |
  | MAIN LEAD / Music | `task/TIM-60-68-69-music` | `C:\git\mediadeka-g-music` | TIM-60, TIM-68, TIM-69, TIM-67 |
  | Search & Cache | `task/TIM-181-search-fix` | `C:\git\mediadeka-g-search` | TIM-181, TIM-78/79, TIM-141 |
  | Video Ecosystem | `task/TIM-80-95-110-video` | `C:\git\mediadeka-g-video` | TIM-80, TIM-95, TIM-110; TIM-96 следующим |
  | Audio Engine | `task/TIM-158-audio` | `C:\git\mediadeka-g-audio` | TIM-158, TIM-159, TIM-109 |
  | Backup & Sync | `task/TIM-107-61-backup` | `C:\git\mediadeka-g-backup` | TIM-107, TIM-61, TIM-140, TIM-102 после ADR-019 |
- TIM-181: дефект метаданных дублирующегося пути исправлен миграцией 68.
  Модель — одна запись на путь, метаданные представителя по
  `(added, playlist_id, ordinal)`, совпадающего с `occurrence = 1` в результатах;
  триггеры пересчитывают документ и обе FTS-таблицы на insert/update/delete,
  включая смену `path`. Тесты `duplicate_path_*` и
  `metadata_migration_repairs_duplicate_paths_from_version_67` — 5 passed.
  Ветка `task/TIM-181-search-fix`, коммиты `e9c9ec50`, `76b7d2b7`.
  Карточка восстановлена в Linear (UTF-8, проект Smart Search & Collections).
- Независимая приёмка (Acceptance Lead, база `18716f8e`): TIM-50 и TIM-94
  закрыты по собственному DoD с доказательствами в комментариях; TIM-107 (Done)
  подтверждён, закрытие не преждевременное. Остальные `In Review` требуют
  доработки или нативных прогонов, вердикты зафиксированы в Linear.
- Повреждённые комментарии Linear (`????`) в TIM-78/79/80/95/158/107 — след
  старой записи; GraphQL с явным UTF-8 проходит round-trip (проверено). Тела
  нужно переотправить, исходный текст утрачен на стороне записи.
- TIM-181 после независимого ревью: добавлен композитный индекс
  `local_playlist_track_canonical(path, added, playlist_id, ordinal)`, иначе
  выбор представителя на дублях шёл через temp B-tree (10k — 17 с). После
  индекса 10k-тест — 0.9–1.1 с, lookup использует covering index без temp
  B-tree; query plan test требует именно `local_playlist_track_canonical` и
  отсутствие `TEMP B-TREE`. Добавлены тесты на смену представителя через
  `added`, удаление неканонического дубля, fixture версии 65 → 66 → 68 и
  прикладной `UPDATE … FROM temp.import_track` при пересканировании папки.
  Миграция 68 ни разу не применялась к сохранённому профилю: default-профиль
  `%LOCALAPPDATA%\Mediadeka\app2` имеет `user_version = 67`, тесты используют
  temp-каталоги, поэтому индекс добавлен в ещё не выпущенную 68 без нарушения
  append-only. Полный lib-набор — 1104 passed, 0 failed, 165 ignored.
- TIM-79: вместо неработающего в закреплённой версии GPUI
  `aria-activedescendant` (фокус остаётся в поле, список — сосед) добавлен
  live-регион `Role::Status` `workspace-search-palette-status`, объявляющий
  выбранную строку и позицию; capture-сценарий проверяет совпадение с выбранной
  строкой. Команды/действия палитры остаются открытыми.
- ADR-019: независимые Security Reviewer и Architect дали
  **CHANGES_REQUESTED**. Утверждён MVP-1: 2 desktop, один `space_id`,
  `FolderTarget` с иммутабельными объектами первым транспортом, pairing bundle
  + код + SAS, epoch 1 без ротации, синхронизация только `smart_playlist`,
  provider `pinned_object`, `interface_language`; history/локальные
  плейлисты/лайки/видео/очередь/Android вне MVP. Миграции 74–80. TIM-102
  заблокирован до повторного APPROVED; решение записано в TIM-61.
- Backup & Sync (TIM-107, TIM-61): ветка `task/TIM-107-61-backup` (tip
  `47351c43`, ревью APPROVED; предыдущий tip `186eeaa2`) — GUI-приёмка `check-backup.ps1` на temp-профилях 1440×900 и
  800×400: экспорт, занятость, preview/Merge, Replace с подтверждением и
  отменой, повреждённый архив, отсутствие credentials, rollback. Найден и
  исправлен stale preview после ошибки чтения. `storage::backup` — 26 passed,
  `sync_local_transport` — 5 passed, fmt/clippy/docs gates pass. ADR-019 пакет
  и дельта MAIN LEAD готовы, ADR остаётся proposed; TIM-102 ждёт повторного
  APPROVED.
- Удалены подтверждённо интегрированные ветки `docs/wave-e-postmerge`,
  `docs/wave-f-postmerge`, `wave/integration-2026-12-07e`,
  `wave/integration-2026-12-07f`.

### Состояние направлений волны G

| Направление | Ветка | Tip | Состояние |
| --- | --- | --- | --- |
| Search TIM-181/79 | `task/TIM-181-search-fix`, `task/TIM-79-search-a11y` | `e0a07864`, `cf6d1e9d` | влито в волну (`0b672a7f`, `55ddb67d`); TIM-181 APPROVED, TIM-79 live-статус подтверждён |
| Backup TIM-107/61 | `task/TIM-107-61-backup` | `47351c43` | APPROVED, влито (`2983ffab`): приёмка GUI, stale preview, диапазон 74–80, security-раздел, device_id |
| Audio TIM-158 | `task/TIM-158-audio` | `81a8170d` | APPROVED, влито (`4432a1f3`): отступ 14 DIP/запас 2 DIP, пустой preamp=0, тест через `read_profile`, OS-level drag 0→7.2 дБ |
| Music TIM-60/68/69 | `task/TIM-60-68-69-music` | `6dc01670` | APPROVED, влито (`8bff6cf6`): матрица capabilities, глобальный переключатель, History/typeahead/likes, All |
| Video TIM-80/95/110 | `task/TIM-80-95-110-video` | `8b4edbb3` | APPROVED, влито (`395ecc36`): single-copy прогресс, постер после скана, fallback, security, compact caption |
| Player TIM-96 | `task/TIM-96-video-player` | `f7f1bbe9` | APPROVED, влито (`ab66fd9b`): дорожки/субтитры/главы, next episode, hwdec, Ambilight, guest-only resume, Continue Watching |
| TIM-141 | — | — | debug-замеры: 10k 23.6/19.9 мс, 100k 244/197 мс; release/50k/RAM впереди |

- Все направления используют отдельные worktree/target; тяжёлые сборки
  ограничены (`CARGO_BUILD_JOBS=2–4`). Полный локальный прогон и один PR волны —
  после завершения приёмки; кроссплатформенный CI только на PR в `main`.
- TIM-96 меняет `app2/src/ui/video.rs` и `storage.rs` (mod/re-export), видео-срез
  TIM-80/95/110 — `ui/video/library.rs` и `storage/video_library.rs`; при
  слиянии разрешать конфликты в пользу обоих наборов, не откатывая player.

### Итог волны G

- База `18716f8e`; все пять направлений влиты, итоговый merge `ab66fd9b`.
  88 файлов, +9748/−644. Добавлена одна миграция — 68 (TIM-181). `Cargo.toml`,
  `Cargo.lock`, `.github/workflows/`, `AGENTS.md`, `LEAD-PROTOCOL.md`,
  `INDEX.md`, `GRAPH.md`, `SPEC.md` не менялись.
- Полный локальный прогон (`D:\target\g-wave`, Rust 1.100.1, feature `capture`):
  `cargo fmt --all -- --check` pass; `cargo clippy --all-targets --features
  capture -- -D warnings` pass; `cargo test --features capture --lib` —
  **1161 passed, 0 failed, 169 ignored**; `xtask quality --docs --comments` —
  95 документов, граф согласован, новых комментариев нет; `--architecture
  --legacy --gui --security` — pass (0 уязвимостей, разрешённые предупреждения).
- Один PR волны в `main` запускает Windows/Linux/macOS CI. После merge —
  snapshot в `dist/snapshot-<merge>`, smoke и Linear-фиксация; отдельный
  postmerge docs-PR не создаётся.

## Реестр миграций

- `MIGRATIONS` в `app2/src/storage.rs` содержит **68** записей; версия профиля —
  68.
- Реализованы 63–65: `space_view`, `space_selection`, индекс журнала; **66** —
  FTS5 `local_track_search` (+trigram, триггеры); **67** — таблицы видеокаталога;
  **68** — пересборка `local_track_search_doc`/FTS и триггеры модели метаданных
  дублирующегося пути (TIM-181).
- Резервы сдвинуты: 69–71 — canonical identity, 72 — personalization
  (`listening_outbox`), 73 — audio analysis (`media.madok-wave`), 74–80 —
  `media.device-sync` (ADR-019, proposed).
- Перераспределение 2026-12-07: ни один номер 66–72 не был применён ни к одному
  сохранённому профилю (максимум — 65), технических зависимостей между
  контрактами нет, поэтому Search и Video заняли 66/67 по готовности.
  Применённые 1–65 не изменялись; пустых заглушек нет.
- Порядок append-only сохраняется: новые записи добавляет только MAIN LEAD
  после согласования номера.

## Статусы направлений до Acceptance & Consolidation

| Направление | Linear | Состояние | Открытый остаток |
| --- | --- | --- | --- |
| MusicScope UI | TIM-62, TIM-68 | влито в main, PR #100 | полная матрица A01–A20, `--musicscope-ux`, Pending/static A11y |
| MusicScope core | TIM-67 | In Review; код 64/65 влит | нативная оконная приёмка |
| Backup & Sync | TIM-107, TIM-61, TIM-140 | In Review; PR #103 (`wave/integration-2026-12-07d`) | GUI-страница, target/LAN |
| Audio Engine | TIM-58, TIM-93, TIM-94 | In Review; PR #102 влит в main | аппаратный exclusive/bit-perfect, UX профилей, визуализация |
| Video | TIM-59 → TIM-80/81/110 | In Review; модель и ADR-018 слиты в PR #102 | миграция 67, экраны, провайдеры, плеерные функции |
| Search & Cache | TIM-57, TIM-92 | In Review; код слит в PR #102 | живой поиск, release/FTS5 100k, Ctrl+K, хранение/офлайн, TIM-141 |
| Beta | TIM-52, TIM-66, TIM-126 | TIM-52 Done; TIM-66 Backlog | TIM-176/TIM-180, release notes, кандидат, TIM-126 |
| Остальные | TIM-71/73/133/143/27/31/50/142 | In Review/In Progress | см. карточки; без новых Done |

## Незавершённое и сохранённое

- `TIM-107` WIP, найденный незакоммиченным в worktree, сохранён в
  `stash@{0}` как резервная копия. Ветка затем получила `fd14dcf7`
  (partial export и dedupe remapped pins/history), `f31c2cbb` и позднее
  `ff2d2c7c`/`11c021f2` (preview=import, `format_version = 2`); интегрирован
  merge `66e7023e`, который добавляет `file.omitted.clone()` — без этой
  однострочной правки ветка не собирается. Stash не применяется.
- Аппаратные проверки Audio Engine, нативные видео-сценарии, живой поиск
  площадок и release/FTS5 100k остаются `NOT VERIFIED`.
- Backend-контракты canonical identity, taste profile, durable outbox и
  аудиоанализ не выдаются за готовые пользовательские функции.

## Права и лицензии

Политика закреплена в `AGENTS.md`, `LEAD-PROTOCOL.md` и Skills. Агенты не
интерпретируют лицензии/Terms и не выдают юридические GO/NO-GO; нерешённые
вопросы получают `OWNER_REVIEW_REQUIRED` и выносятся владельцу через Linear и
`USER-ACTIONS.md`. Spotify остаётся основной поддерживаемой интеграцией.
`quality/license-audit.md` — технический аудит, а не юридическое заключение.

## Решения по Beta

Beta — настольный релиз Windows x64, Linux x64, macOS arm64. Spotify
поддерживается; Apple Music/TIDAL/Deezer — после Beta; DLNA/Cast могут быть
экспериментальными; новые платные сервисы не подключаются; первый Beta может
использовать ручную установку обновлений. TIM-176 и TIM-180 блокируют TIM-66.
Beta не публикуется автоматически.

## Выполненные проверки

Ревизия — `wave/integration-2026-12-07d` (main `655071d9` + merge `66e7023e`).
`CARGO_TARGET_DIR=D:\target\wave-c`, Rust 1.100.0, feature `capture`,
Windows x64.

| Проверка | Команда | Результат |
| --- | --- | --- |
| Форматирование | `cargo fmt --all --check` | pass |
| Clippy | `cargo clippy --all-targets --locked --features capture -- -D warnings` | pass |
| Библиотечные тесты | `cargo test --locked --features capture --lib` | **1086 passed, 165 ignored** |
| Backup | `cargo test --locked --features capture --lib storage::backup` | 24 passed |
| Search | `cargo test --locked --features capture --lib model::search`, `storage::local_search`, `storage::cache`, `music::search` | 7/2/2/4 passed, 1 ignored |
| Video | `cargo test --locked --features capture --lib video::` | 31 passed, 6 ignored |
| Audio | `cargo test --locked --features capture --lib playback::` | 117 passed, 31 ignored |
| Xtask | `cargo test --locked -p xtask` | 4 passed |
| Docs/comments | `cargo xtask quality --docs --comments` | 93 документа, комментариев нет |
| Architecture/legacy/gui/security | `cargo xtask quality --architecture --legacy --gui --security` | pass; 0 уязвимостей, 10 разрешённых предупреждений |
| Diff hygiene | `git diff --check` | pass |
| Миграции | `MIGRATIONS` | 65 записей на базе `f04bb043`; 66–67 добавляются в волне `e` |

Полный кроссплатформенный CI — на PR #102 (`wave/integration-2026-12-07c`)
и на PR #103 (`wave/integration-2026-12-07d`) в `main`. Локальные прогоны
выше относятся к итоговому дереву до push.

## Linear до завершения волны G

- `TIM-107`, `TIM-58`, `TIM-93`, `TIM-94`, `TIM-59`, `TIM-57`, `TIM-92`,
  `TIM-61`, `TIM-140` остаются `In Review`; `Done` — только после приёмки
  остатка, не по факту merge.
- `TIM-80` остаётся `Backlog` до решения о слоте 67.
- Ссылки на PR, merge SHA, проверки и сохранённый WIP добавить после merge.

## Зависимости по историческому handoff (не назначены)

1. Video: TIM-80 после решения по слоту 67, затем TIM-81/110, TIM-95/160/96/121.
2. Audio: TIM-108/109/158/159/120; аппаратная приёмка exclusive/bit-perfect.
3. Search: TIM-78/79/156/141; release/FTS5 и живой поиск площадок.
4. Backup: GUI-страница TIM-107, TIM-102/103/123/163 после ADR-019.
5. Beta: TIM-176/TIM-180 → TIM-66 → TIM-126; TIM-143/27/31/50/67/71/73/142.

## Backup & Sync (TIM-107, TIM-61)

- Ветка `task/TIM-107-profile-backup` (worktree `C:\git\mediadeka-tim107`),
  код `11c021f2`, tip `048d1b6b`. Backup-формат поднят до `format_version = 2`;
  pre-release `format_version = 1` явно отклоняется, preview совпадает с import
  по duplicates/conflicts, `omitted` использует kebab-case имена разделов.
  Интеграционный merge `66e7023e` добавляет `file.omitted.clone()`: tip ветки
  без этой правки не собирается.
- Ревью: **APPROVED** для `11c021f2`; merge-разрешение `66e7023e` проверяется
  отдельно.
- TIM-61/140: `decisions/ADR-019-device-sync.md` (proposed); нужны
  подтверждение MAIN LEAD, диапазон миграций 74–80 и решения по target/LAN.
- Остаток: GUI-страница настроек поверх готового API; TIM-102/103/123/163 не
  начаты до подтверждения ADR.

## Историческая очистка после волны d

После merge `wave/integration-2026-12-07d` в `main` удалить task-ветки и
worktrees четырёх направлений, `docs/wave-2026-12-07b-postmerge` и
`wip/search-docs-2026-12-07` (его коммит уже в истории main). Сохранить
worktree `C:\git\mediadeka-integration-c` для следующей волны,
`wip/backup-2026-12-04`, stash-записи, `refs/backup/stash-0…8`, `flac/` и
пользовательские данные. Beta не публиковать.
