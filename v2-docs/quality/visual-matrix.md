---
id: quality.visual-matrix
status: active
type: quality
sources:
  - app2/examples/capture_window.rs
  - app2/examples/capture_window/home.rs
  - app2/examples/capture_window/liked.rs
  - app2/examples/capture_window/login_ux.rs
  - app2/examples/capture_window/lyrics.rs
  - app2/examples/capture_window/music.rs
  - app2/examples/capture_window/player.rs
  - app2/examples/capture_window/playlist.rs
  - app2/examples/capture_window/settings.rs
  - app2/examples/capture_window/shell.rs
  - app2/examples/capture_window/studio.rs
  - app2/examples/capture_window/studio/control_feedback.rs
  - app2/examples/capture_window/studio/details.rs
  - app2/examples/capture_window/studio/quality.rs
  - app2/examples/capture_window/studio/queue.rs
  - app2/examples/capture_window/studio/visual.rs
  - app2/src/ui/appearance.rs
  - app2/src/ui/integrations.rs
  - app2/src/ui/music/collections/filters.rs
  - app2/src/ui/panel.rs
  - app2/src/ui/player/mini.rs
  - app2/src/ui/settings.rs
  - app2/src/ui/settings/integrations.rs
  - app2/src/ui/settings/language.rs
  - app2/src/ui/video/tests/visual.rs
  - app2/src/ui/workspace/pins.rs
  - app2/src/ui/workspace/routes.rs
  - docs/AUDIT-2026-12-01.md
depends_on:
  - quality.quality-gates
  - quality.testing-strategy
related:
  - gui.interaction
  - gui.localization
used_by: []
---

# Матрица нативных экранов и состояний Fluid Glass

## Ответственность

Документ фиксирует состояние приёмки матрицы Issue #28: 17 классов экранов ×
7 состояний = 119 клеток. Он не заменяет утверждённый гейт и не доказывает
визуальное качество сам по себе; PASS означает, что для клетки есть пара
«кадр + дерево доступности/отчёт», снятая после последнего изменения
соответствующего класса.

Матрица 9 палитр × 9 паттернов из
`app2/examples/capture_window/studio/visual.rs` остаётся отдельным
доказательством одного HD-сценария. Она не покрывает 119 клеток и не
превращает их в PASS.

## Принятые классы

| ID | Класс | Почему выделен |
|---|---|---|
| C01 | Главная `Home` | Гостевая и рабочая полка, скелетон, пустая и ошибочная загрузка; отдельный вход `--home`. |
| C02 | Поиск `Search` | Поиск по каталогу, пустой запрос, ошибка SQLite и частичная выдача; отдельный вход `--shell --search-empty-only`. |
| C03 | Медиатека — треки `Library / Tracks` | Таблица треков, фильтры, сортировка, выбор и массовые действия; отличается от остальных вкладок медиатеки. |
| C04 | Медиатека — альбомы `Library / Albums` | Сетка альбомов и её пустое/ошибочное состояние; общая оболочка коллекций, отдельная семантика содержимого. |
| C05 | Медиатека — исполнители `Library / Artists` | Список исполнителей и переходы в профиль; отдельная семантика пустого и частичного каталога. |
| C06 | Медиатека — плейлисты `Library / Playlists` | Локальные и умные плейлисты, импорт и создание; отдельные пустые и ошибочные состояния. |
| C07 | Страница плейлиста `Playlist` | Hero, таблица на 10 000 строк, поиск, сортировка, контекстные меню и гостевой Spotify. |
| C08 | Страница альбома `Album` | Hero, треклист, обложка и ошибка загрузки объекта. |
| C09 | Страница исполнителя `Artist` | Hero, секции биографии, релизов, треков и связанных объектов; секции скрываются без содержимого. |
| C10 | Очередь / правая панель `Queue / right panel` | Очередь, инспектор трека, изменение ширины и перетаскивание; отдельная поверхность. |
| C11 | Нижний плеер `Player bar` | Транспорт, перемотка, громкость, устройства и фокус каждого контрола. |
| C12 | Мини-плеер `Mini-player` | Отдельное окно с тремя режимами 420×200, 320×144 и 320×128 DIP. |
| C13 | Настройки `Settings` | Язык, подключения, библиотека, интеграции, оформление и звук; единая страница и общий статус сохранения. |
| C14 | Вход и подключение площадки `Login / provider connection` | Форма OpenSubsonic и состояния ожидания, ошибки и возврата фокуса. |
| C15 | Тексты `Lyrics` | Загрузка, пустой текст, ошибка, частичные версии, караоке и длинные строки. |
| C16 | Видео `Video` | Локальный файл и TorrServer; отдельного видеокаталога в продукте нет. |
| C17 | История и статистика `History / listening statistics` | Календарные группы, повтор записи, пустая история и обход фокуса. |

## Принятые состояния

| ID | Состояние | Определение |
|---|---|---|
| S1 | Заполненное `Populated` | Штатный экран с реальными или синтетическими данными. |
| S2 | Загрузка `Loading` | Скелетон, индикатор или ожидание операции. |
| S3 | Пусто `Empty` | Нет записей, результатов, выбранного трека или содержимого секции. |
| S4 | Ошибка `Error` | Ошибка маршрута, хранилища, провайдера или сохранения, видимая в интерфейсе. |
| S5 | Офлайн / частично `Offline / partial` | Недоступный источник, частичная выдача, гостевой доступ или устаревший кэш. |
| S6 | Длинный текст / минимальное окно `Long content / minimum window` | Длинные подписи, 800×400 DIP, 150% DPI и отсутствие обрезания или наложения. |
| S7 | Клавиатурный фокус `Keyboard focus` | Видимый фокус, порядок Tab, возврат фокуса после меню и сохранение фокуса при обновлении. |

## Правила статусов

- `PASS` — есть кадр и парное дерево доступности или отчёт из одного прогона;
  прогон выполнен после последнего изменения визуального дерева, раскладки
  или семантики состояний класса. Для интерактивной клетки дополнительно
  требуется действие или измеренная геометрия.
- `OPEN` — доказательство отсутствует, непарное или устарело после изменения
  класса. Клетка не считается принятой.
- `N/A` — состояние структурно не существует для класса; причина указана в
  строке. N/A не означает «не проверено».
- Каталог `app2/target/acceptance/` намеренно не хранится в Git. Пути в
  таблице — локальные артефакты приёмочной машины, а не источники сборки.
- Изменение только plumbing-кода сохранения, не меняющее визуальное дерево,
  не инвалидирует кадр класса, но инвалидирует клетку, которая проверяет сам
  статус сохранения.

## Матрица 119 клеток

| # | Класс | Состояние | Статус | Доказательство | Обоснование |
|---|---|---|---|---|---|
| 1 | C01 | S1 | OPEN | — | Свежий кадр заполненной полки с парным A11y в цитируемом наборе отсутствует; `--home` сценарий есть, но не перезапускался после 2026-12-03. |
| 2 | C01 | S2 | OPEN | — | Скелетон Home подтверждался только на `0fbac6d`; после изменений Home нужен новый кадр и дерево. |
| 3 | C01 | S3 | OPEN | — | Пустая полка не входит в текущий набор артефактов. |
| 4 | C01 | S4 | OPEN | — | Гостевая ошибка Home не переснята после 2026-12-03. |
| 5 | C01 | S5 | OPEN | — | Офлайн/частичная полка не переснята после 2026-12-03. |
| 6 | C01 | S6 | OPEN | `gate-controls3/1920x1080/resize-*.png` | Есть кадры resize, но без парного A11y и без длинных подписей; для PASS нужен полный набор. |
| 7 | C01 | S7 | PASS | `gate-controls3/{1920x1080,800x400,800x400-150pct}/home-search-focused.png` + `home-search-focused-a11y.json`, `home-search-typed.png` + `home-search-typed-a11y.json` | Фокус и ввод в поиске Home сняты после последнего изменения Home (7116a9c8) и подтверждены деревом доступности. |
| 8 | C02 | S1 | OPEN | `gate-controls3/1920x1080/search.png` + `search-a11y.json` | Снята оболочка поиска с категориями и сохранённым запросом, но в A11y нет строк результатов; заполненную выдачу нельзя засчитать. |
| 9 | C02 | S2 | OPEN | — | Нет кадра и дерева состояния загрузки поиска. |
| 10 | C02 | S3 | OPEN | — | Сценарий `--shell --search-empty-only` существует, но свежий `search-empty.png` в набор не входит. |
| 11 | C02 | S4 | OPEN | — | Ошибка SQLite в поиске подтверждена только на старом коммите; нужен новый изолированный прогон. |
| 12 | C02 | S5 | OPEN | — | Частичная/офлайн-выдача поиска не снята. |
| 13 | C02 | S6 | OPEN | `gate-controls3/800x400/search.png` + `search-a11y.json` | Минимальное окно снято, но длинный запрос и длинные результаты не проверены. |
| 14 | C02 | S7 | OPEN | `gate-controls3/1920x1080/search-a11y.json` | Фокус стоит на сохранённом запросе, но сценарий не проверяет возврат и удержание фокуса. |
| 15 | C03 | S1 | PASS | `fix29/{1500x850,800x400}/tracks.png` + `tracks-a11y.json` | Заполненная таблица треков снята после e8c07f3a; кадр и A11y совпадают по строке и колонкам. |
| 16 | C03 | S2 | OPEN | — | Нет кадра и дерева загрузки таблицы треков. |
| 17 | C03 | S3 | OPEN | `fix29/{1500x850,800x400}/tracks-empty-search-collapsed-a11y.json` | Есть только дерево пустого поиска без PNG; нужен парный кадр пустого состояния. |
| 18 | C03 | S4 | OPEN | — | Ошибка загрузки медиатеки не снята. |
| 19 | C03 | S5 | OPEN | — | Частичная выдача и индикатор синхронизации не сняты как отдельное состояние. |
| 20 | C03 | S6 | OPEN | `fix29/{1500x850,800x400}/tracks-compact.png` | Компактная раскладка снята, но длинные названия/исполнители не входят в фикстуру. |
| 21 | C03 | S7 | PASS | `fix29/{1500x850,800x400}/tracks-search-open.png` + `tracks-search-open-a11y.json`, `tracks-sort-open.png` + `tracks-sort-open-a11y.json`, `tracks-menu-*` / `tracks-playlist-*` a11y | Поиск, сортировка и контекстные меню проверены клавиатурой после e8c07f3a; A11y фиксирует фокус и возврат. |
| 22 | C04 | S1 | PASS | `gate-controls3/{1920x1080,800x400,800x400-150pct}/navigation-albums.png` + `navigation-albums-a11y.json` | Заполненные альбомы сняты после 64edbb9b; изменение e8c07f3a затрагивает только путь таблицы треков. |
| 23 | C04 | S2 | OPEN | — | Нет кадра и дерева загрузки альбомов. |
| 24 | C04 | S3 | OPEN | — | Пустая сетка альбомов подтверждалась только на старом коммите. |
| 25 | C04 | S4 | OPEN | — | Ошибка загрузки альбомов не снята. |
| 26 | C04 | S5 | OPEN | — | Офлайн/частичный каталог альбомов не снят. |
| 27 | C04 | S6 | PASS | `gate-controls3/{800x400,800x400-150pct}/navigation-albums.png` + `navigation-albums-a11y.json` | Та же заполненная сетка снята в минимальном окне и при 150% DPI с деревом доступности. |
| 28 | C04 | S7 | OPEN | — | Клавиатурный обход и возврат фокуса на сетке альбомов не сняты. |
| 29 | C05 | S1 | PASS | `gate-controls3/{1920x1080,800x400,800x400-150pct}/navigation-artists.png` + `navigation-artists-a11y.json` | Заполненный список исполнителей снят после 64edbb9b; общая оболочка коллекций не менялась по содержимому. |
| 30 | C05 | S2 | OPEN | — | Нет кадра и дерева загрузки исполнителей. |
| 31 | C05 | S3 | OPEN | — | Пустой список исполнителей подтверждался только на старом коммите. |
| 32 | C05 | S4 | OPEN | — | Ошибка загрузки исполнителей не снята. |
| 33 | C05 | S5 | OPEN | — | Офлайн/частичный список исполнителей не снят. |
| 34 | C05 | S6 | PASS | `gate-controls3/{800x400,800x400-150pct}/navigation-artists.png` + `navigation-artists-a11y.json` | Заполненный список снят в минимальном окне и при 150% DPI с деревом доступности. |
| 35 | C05 | S7 | OPEN | — | Клавиатурный обход списка исполнителей не снят. |
| 36 | C06 | S1 | PASS | `gate-controls3/{1920x1080,800x400,800x400-150pct}/navigation-playlists.png` + `navigation-playlists-a11y.json` | Заполненный список плейлистов снят после 64edbb9b; локальные и умные плейлисты видны в A11y. |
| 37 | C06 | S2 | OPEN | — | Нет кадра и дерева загрузки плейлистов. |
| 38 | C06 | S3 | OPEN | — | Пустой список плейлистов подтверждался только на старом коммите. |
| 39 | C06 | S4 | OPEN | — | Ошибка загрузки плейлистов не снята. |
| 40 | C06 | S5 | OPEN | — | Офлайн/частичный список плейлистов не снят. |
| 41 | C06 | S6 | PASS | `gate-controls3/{800x400,800x400-150pct}/navigation-playlists.png` + `navigation-playlists-a11y.json` | Заполненный список снят в минимальном окне и при 150% DPI с деревом доступности. |
| 42 | C06 | S7 | OPEN | — | Клавиатурный обход списка плейлистов не снят. |
| 43 | C07 | S1 | PASS | `fix67-playlist2/{1920x1080,800x400,800x400-150}/playlist.png` + `report.json` | Заполненный плейлист на 10 000 строк снят после 929680c3; `report.json` фиксирует размеры и позицию. |
| 44 | C07 | S2 | OPEN | — | Нет кадра и дерева загрузки страницы плейлиста. |
| 45 | C07 | S3 | OPEN | `fix67-playlist2/{1920x1080,800x400,800x400-150}/filter-empty.json` (`playlist-empty` node, PNG отсутствует) | A11y содержит `playlist-empty`, но PNG пустого плейлиста отсутствует. |
| 46 | C07 | S4 | OPEN | — | Ошибка загрузки плейлиста не снята. |
| 47 | C07 | S5 | PASS | `fix67-playlist2/1920x1080/spotify-unavailable.png` + `report.json` (`spotify_guest_access_denied`) | Гостевой Spotify без доступа снят и подтверждён `spotify_guest_access_denied`; частичное состояние видно без подмены данными. |
| 48 | C07 | S6 | PASS | `fix67-playlist2/{800x400,800x400-150}/playlist.png` + `report.json` | Страница снята в минимальном окне и при 150% DPI; `report.json` фиксирует геометрию без наложения. |
| 49 | C07 | S7 | PASS | `fix67-playlist2/{1920x1080,800x400,800x400-150}/keyboard-report.json`, `menu-keyboard.png`, `sort-report.json` | Клавиатурные отчёты подтверждают очередь, режимы транспорта, Escape, Tab и возврат фокуса после меню. |
| 50 | C08 | S1 | PASS | `fix66/1920x1080/album-hero.png` + `album-hero-a11y.json`, `stage-album.png` + `stage-album-a11y.json` | Заполненный альбом снят после 5774bd83; hero, треклист и A11y совпадают. |
| 51 | C08 | S2 | OPEN | — | Нет кадра и дерева загрузки альбома. |
| 52 | C08 | S3 | OPEN | — | Пустой альбом не снят. |
| 53 | C08 | S4 | OPEN | `gate-details2/1920x1080/failure.png` + `failure-a11y.json` (до 5774bd83) | Ошибка снята до 5774bd83; после изменения страницы нужен новый кадр и дерево. |
| 54 | C08 | S5 | OPEN | — | Офлайн/частичный альбом не снят. |
| 55 | C08 | S6 | OPEN | `fix67-appearance/{800x400,800x400-150pct}/album-*.png` | Есть кадры минимального окна, но без A11y и без длинных названий. |
| 56 | C08 | S7 | OPEN | — | Клавиатурный фокус и возврат на странице альбома не сняты. |
| 57 | C09 | S1 | PASS | `fix66/1920x1080/artist-hero-{large,panorama,small}.png` + соответствующие `-a11y.json`, `artist-section-*` + a11y | Заполненный исполнитель снят после 5774bd83; секции биографии, релизов, треков и связанных объектов подтверждены A11y. |
| 58 | C09 | S2 | OPEN | — | Нет кадра и дерева загрузки исполнителя. |
| 59 | C09 | S3 | OPEN | `fix66/1920x1080/artist-hero-missing.png` + a11y | Это отсутствие портрета, а не пустая страница; пустой исполнитель не снят. |
| 60 | C09 | S4 | OPEN | — | Ошибка загрузки исполнителя не снята. |
| 61 | C09 | S5 | OPEN | — | Офлайн/частичный исполнитель не снят. |
| 62 | C09 | S6 | OPEN | `fix66/1920x1080/artist-hero-small.png` + a11y | Малый hero не равен минимальному окну; 800×400 и длинные подписи не сняты. |
| 63 | C09 | S7 | PASS | `fix66/1920x1080/artist-hero-large-focus.png` + `artist-hero-large-focus-a11y.json`, `artist-platform-menu.png` + a11y, `artist-track-{paused,playing}.png` + a11y | Фокус hero, меню площадок и состояния трека сняты после 5774bd83; A11y подтверждает доступные действия. |
| 64 | C10 | S1 | PASS | `gate-controls3/{1920x1080,800x400,800x400-150pct}/queue.png` + `queue-a11y.json` | Заполненная очередь и инспектор сняты после 0d64247c; 929680c3 меняет только сохранение состояния панели, не визуальное дерево. |
| 65 | C10 | S2 | OPEN | — | Нет кадра и дерева загрузки очереди. |
| 66 | C10 | S3 | OPEN | — | Пустая очередь не снята с парным A11y. |
| 67 | C10 | S4 | OPEN | — | Ошибка панели/очереди не снята. |
| 68 | C10 | S5 | OPEN | — | Частичная очередь и индикатор синхронизации не сняты. |
| 69 | C10 | S6 | PASS | `gate-controls3/{800x400,800x400-150pct}/queue.png` + `queue-a11y.json`, `queue-resize.json` | Очередь снята в минимальном окне и при 150% DPI; отчёт фиксирует изменение ширины. |
| 70 | C10 | S7 | PASS | `gate-controls3/1920x1080/queue-row-focus.png` + `queue-row-focus-a11y.json`, `queue-resized-keyboard.png` + `queue-resized-keyboard-a11y.json` | Фокус строки и клавиатурное изменение размера подтверждены A11y; состояние не зависит от меню, изменённого в 1ba90581. |
| 71 | C11 | S1 | PASS | `gate-controls3/{1920x1080,800x400,800x400-150pct}/playing.png` + `playing-a11y.json` | Заполненный нижний плеер снят после последнего изменения `player.rs`; A11y содержит транспорт, перемотку и громкость. |
| 72 | C11 | S2 | OPEN | — | Нет кадра и дерева загрузки/буферизации плеера. |
| 73 | C11 | S3 | OPEN | `issue64-player/wide-100/empty.png` | Кадр пустого плеера есть, но без A11y и до изменения сохранения настроек; нужен новый набор. |
| 74 | C11 | S4 | OPEN | — | Ошибка воспроизведения в нижнем плеере не снята. |
| 75 | C11 | S5 | OPEN | — | Недоступный источник/офлайн в нижнем плеере не снят. |
| 76 | C11 | S6 | PASS | `gate-controls3/{800x400,800x400-150pct}/playing.png` + `playing-a11y.json` | Плеер снят в минимальном окне и при 150% DPI; контролы остаются доступны. |
| 77 | C11 | S7 | PASS | `gate-controls3/1920x1080/slider-seek-focused.png`, `slider-volume-focused.png`, `sliders.json`, `play-morph.json` | Фокус перемотки, громкости и кнопки очереди снят; `sliders.json` подтверждает seek и изменение громкости. |
| 78 | C12 | S1 | OPEN | `issue64-final/player/mini-{wide,compact,minimal}.png` + `mini-modes.json` (до 929680c3) | Три режима сняты до 929680c3, который изменил сохранение геометрии; нужен повторный кадр после изменения. |
| 79 | C12 | S2 | N/A | — | У мини-плеера нет собственной фазы загрузки: он отражает уже загруженное состояние основного плеера. |
| 80 | C12 | S3 | N/A | — | Окно не открывается без текущего трека; пустое состояние относится к нижнему плееру, а не к мини-плееру. |
| 81 | C12 | S4 | N/A | — | Ошибки воспроизведения показывает основной плеер/панель, а не отдельное окно мини-плеера. |
| 82 | C12 | S5 | N/A | — | Мини-плеер не выполняет сетевых запросов и не имеет собственного офлайн-состояния. |
| 83 | C12 | S6 | OPEN | `issue64-final/player/mini-{wide,compact,minimal}.png` + `mini-modes.json` (до 929680c3) | Режимы 420×200, 320×144 и 320×128 сняты, но до 929680c3; длинные названия в мини-режимах не проверены. |
| 84 | C12 | S7 | OPEN | — | Клавиатурный фокус и возврат в окно мини-плеера не сняты. |
| 85 | C13 | S1 | PASS | `fix67-appearance/{1920x1080,800x400,800x400-150pct}/settings-appearance-*.png` + `settings-appearance-*.json` | Настройки сняты после 1ba90581; A11y содержит язык, подключения, библиотеку, интеграции и оформление. |
| 86 | C13 | S2 | OPEN | — | Нет кадра и дерева загрузки настроек/подключений. |
| 87 | C13 | S3 | OPEN | `fix67-appearance/1920x1080/settings-appearance-1920x1080.json` (`settings-accounts-empty`) | Пустые подключения видны, но это не пустая страница настроек; отдельное состояние не снято. |
| 88 | C13 | S4 | OPEN | — | Статусы `settings-save-failed` и ошибки языка/интеграций не сняты после 929680c3. |
| 89 | C13 | S5 | OPEN | — | Офлайн/частичные интеграции не сняты после изменения сохранения. |
| 90 | C13 | S6 | PASS | `fix67-appearance/{800x400,800x400-150pct}/settings-appearance-*.png` + JSON | Настройки сняты в минимальном окне и при 150% DPI; A11y подтверждает доступность контролов. |
| 91 | C13 | S7 | PASS | `fix67-appearance/1920x1080/editorial-menu-open-a11y.json`, `editorial-select-a11y.json`, `editorial-tooltip-a11y.json`, `editorial-menu-open.png` | Меню, селектор и подсказка оформления проверены клавиатурой после 1ba90581; A11y фиксирует возврат фокуса. |
| 92 | C14 | S1 | OPEN | `--login-ux` (сценарий есть, свежих артефактов в цитируемом наборе нет) | Форма входа и переключение способа входа не пересняты после 2026-12-03. |
| 93 | C14 | S2 | OPEN | — | Состояние ожидания OpenSubsonic не снято. |
| 94 | C14 | S3 | N/A | — | Поверхность входа всегда содержит встроенный список площадок; пустого состояния страницы нет. |
| 95 | C14 | S4 | OPEN | — | Ошибка площадки и возврат фокуса в поле не сняты после 2026-12-03. |
| 96 | C14 | S5 | OPEN | — | Офлайн/частичное подключение не снято. |
| 97 | C14 | S6 | OPEN | — | Длинные адреса и минимальное окно формы не сняты. |
| 98 | C14 | S7 | OPEN | — | Клавиатурный фокус и возврат после ошибки не сняты. |
| 99 | C15 | S1 | OPEN | `--lyrics-stage6` (сценарий есть, свежих артефактов в цитируемом наборе нет) | Состояние текстов не переснято после 2026-12-03; нужен кадр и A11y для каждого применимого состояния. |
| 100 | C15 | S2 | OPEN | `--lyrics-stage6` (сценарий есть, свежих артефактов в цитируемом наборе нет) | Состояние текстов не переснято после 2026-12-03; нужен кадр и A11y для каждого применимого состояния. |
| 101 | C15 | S3 | OPEN | `--lyrics-stage6` (сценарий есть, свежих артефактов в цитируемом наборе нет) | Состояние текстов не переснято после 2026-12-03; нужен кадр и A11y для каждого применимого состояния. |
| 102 | C15 | S4 | OPEN | `--lyrics-stage6` (сценарий есть, свежих артефактов в цитируемом наборе нет) | Состояние текстов не переснято после 2026-12-03; нужен кадр и A11y для каждого применимого состояния. |
| 103 | C15 | S5 | OPEN | `--lyrics-stage6` (сценарий есть, свежих артефактов в цитируемом наборе нет) | Состояние текстов не переснято после 2026-12-03; нужен кадр и A11y для каждого применимого состояния. |
| 104 | C15 | S6 | OPEN | `--lyrics-stage6` (сценарий есть, свежих артефактов в цитируемом наборе нет) | Состояние текстов не переснято после 2026-12-03; нужен кадр и A11y для каждого применимого состояния. |
| 105 | C15 | S7 | OPEN | `--lyrics-stage6` (сценарий есть, свежих артефактов в цитируемом наборе нет) | Состояние текстов не переснято после 2026-12-03; нужен кадр и A11y для каждого применимого состояния. |
| 106 | C16 | S1 | OPEN | `ui::video::tests::visual::native_silent_local_video_visual` | Сценарий существует, но свежий прогон с кадром и A11y в набор не входит. |
| 107 | C16 | S2 | OPEN | — | Загрузка локального файла/потока не снята. |
| 108 | C16 | S3 | N/A | — | Отдельного видеокаталога в продукте нет; отсутствие каталога не считается PASS. Если каталог появится, нужен отдельный TODO с route criteria. |
| 109 | C16 | S4 | OPEN | — | Отказ локального файла и ошибка TorrServer не сняты. |
| 110 | C16 | S5 | OPEN | — | Офлайн/частичный TorrServer не снят. |
| 111 | C16 | S6 | OPEN | — | Минимальное окно и длинные названия видео не сняты. |
| 112 | C16 | S7 | OPEN | — | Клавиатурный фокус и возврат в видеоплеер не сняты. |
| 113 | C17 | S1 | OPEN | `--shell --history-visual-only` (сценарий есть, свежих артефактов в цитируемом наборе нет) | История и статистика не пересняты после 2026-12-03; сценарий `--shell --history-visual-only` нужно прогнать на 1920×1080 и 800×400. |
| 114 | C17 | S2 | OPEN | `--shell --history-visual-only` (сценарий есть, свежих артефактов в цитируемом наборе нет) | История и статистика не пересняты после 2026-12-03; сценарий `--shell --history-visual-only` нужно прогнать на 1920×1080 и 800×400. |
| 115 | C17 | S3 | OPEN | `--shell --history-visual-only` (сценарий есть, свежих артефактов в цитируемом наборе нет) | История и статистика не пересняты после 2026-12-03; сценарий `--shell --history-visual-only` нужно прогнать на 1920×1080 и 800×400. |
| 116 | C17 | S4 | OPEN | `--shell --history-visual-only` (сценарий есть, свежих артефактов в цитируемом наборе нет) | История и статистика не пересняты после 2026-12-03; сценарий `--shell --history-visual-only` нужно прогнать на 1920×1080 и 800×400. |
| 117 | C17 | S5 | OPEN | `--shell --history-visual-only` (сценарий есть, свежих артефактов в цитируемом наборе нет) | История и статистика не пересняты после 2026-12-03; сценарий `--shell --history-visual-only` нужно прогнать на 1920×1080 и 800×400. |
| 118 | C17 | S6 | OPEN | `--shell --history-visual-only` (сценарий есть, свежих артефактов в цитируемом наборе нет) | История и статистика не пересняты после 2026-12-03; сценарий `--shell --history-visual-only` нужно прогнать на 1920×1080 и 800×400. |
| 119 | C17 | S7 | OPEN | `--shell --history-visual-only` (сценарий есть, свежих артефактов в цитируемом наборе нет) | История и статистика не пересняты после 2026-12-03; сценарий `--shell --history-visual-only` нужно прогнать на 1920×1080 и 800×400. |

Итог: **25 PASS**, **88 OPEN**, **6 N/A** из 119.

## Клетки, инвалидированные изменениями после 2026-12-03

Следующие клетки нельзя принимать по старым артефактам; их нужно переснять:

- `C01/S1..S6` — Home менялся 7116a9c8 и последующими правками локализации;
  свежих кадров загрузки, пустой, ошибки и офлайна нет. `C01/S7` переснят
  в `gate-controls3` и остаётся PASS.
- `C02/S1..S6` — поиск менялся 7116a9c8; старые `0fbac6d`-кадры ошибки и
  пустого поиска недействительны. `C02/S7` не доказан.
- `C03/S3..S6` — таблица треков менялась 6b2ff199, 64edbb9b и e8c07f3a;
  пустой поиск, ошибка, частичная выдача и длинные подписи требуют нового
  набора. `C03/S1` и `C03/S7` сняты после e8c07f3a.
- `C07/S3` — у пустого плейлиста есть только `filter-empty.json` без PNG.
- `C08/S4` — ошибка альбома снята в `gate-details2` до 5774bd83; страница
  менялась, нужен новый кадр.
- `C12/S1,S6,S7` — мини-плеер менялся 929680c3 после `issue64-*`; три
  режима и фокус нужно переснять.
- `C13/S3,S4,S5` — статус сохранения и ошибки языка/интеграций менялись
  929680c3; старые кадры не показывают `settings-save-failed`,
  `settings-language-error` и `settings-integrations-error`.
- `C14/S1..S7`, `C15/S1..S7`, `C16/S1..S7`, `C17/S1..S7` — после
  2026-12-03 нет свежих кадров и A11y; сценарии существуют, но не
  перезапускались в цитируемом наборе.
- Все кадры `stage2-gpui/final-visual-2` от 2026-12-02 остаются историческим
  доказательством 81 palette/pattern кейса, но не клеток этой матрицы:
  после них изменились artist/album pages, правая панель, плейлист, лайки,
  выбор, мини-плеер, сохранение настроек и компактные окна.

## Известные несогласованности: единый статус сохранения настроек

Проверка вопроса «покрывает ли единый статус сохранения сортировку, язык и
интеграции» дала подтверждённые расхождения.

1. `MainView::settings_save_status` агрегирует только
   `appearance_writes`, `panel`, `pins` и `mini_player`
   (`app2/src/ui/settings.rs:210-228`). `language_settings` и
   `integrations` в этот набор не входят. `retry_settings_save` повторяет
   только эти четыре записи (`app2/src/ui/settings.rs:255-265`).
2. Язык сохраняется отдельной задачей
   `Store::write_local_change(LocalChange::InterfaceLanguage(locale))`
   (`app2/src/ui/settings/language.rs:136-142`) и имеет собственный флаг
   `save_failed` (`app2/src/ui/settings/language.rs:31`,
   `app2/src/ui/settings/language.rs:109-118`,
   `app2/src/ui/settings/language.rs:165-168`). Общего статуса и общей
   кнопки повтора для него нет.
3. Интеграции сохраняются через `Integrations::set_preferences`
   (`app2/src/ui/integrations.rs:148-182`); занятость и ошибка живут в
   `preferences_task`/`preferences_error` (`app2/src/ui/integrations.rs:133-143`)
   и показываются как `settings-integrations-error`
   (`app2/src/ui/settings/integrations.rs:127-129`). В
   `settings_save_status` они не участвуют.
4. Сортировка медиатеки вообще не является сохраняемой настройкой:
   `change_library_filters` мутирует `LibraryLocation.sort`
   (`app2/src/ui/music/collections/filters.rs:227-237`), а
   `LibraryLocation` живёт в истории маршрутов
   (`app2/src/ui/workspace/routes.rs:209-217`,
   `app2/src/ui/workspace/routes.rs:258-279`) и не пишется в `Store`.
   Поэтому единый индикатор сохранения не может её покрывать; это либо
   осознанное продуктовое ограничение, либо отдельный product TODO на
   персистентность сортировки, но не «сохранено».
5. Следствие: `settings_saved` может стать `true` после успеха одной
   подсистемы (`app2/src/ui/appearance.rs:117`,
   `app2/src/ui/panel.rs:545`, `app2/src/ui/player/mini.rs:195`,
   `app2/src/ui/workspace/pins/commands.rs:276`) при уже неудавшемся сохранении
   языка или интеграций. Общий статус не является транзакционным.

## Команды обновления матрицы

Собирать и запускать только из `app2/` с изолированным
`CARGO_TARGET_DIR` этого worktree. Перед запуском положить `libmpv-2.dll`
рядом с `capture-window.exe`.

```powershell
cargo build --locked --features capture --example capture-window

# Home: загрузка, пустая, ошибка, офлайн, компакт
.\target\debug\examples\capture-window.exe --home target\acceptance\matrix-home skeleton
.\target\debug\examples\capture-window.exe --home target\acceptance\matrix-home empty
.\target\debug\examples\capture-window.exe --home target\acceptance\matrix-home cached
.\target\debug\examples\capture-window.exe --home target\acceptance\matrix-home workspace
.\target\debug\examples\capture-window.exe --home target\acceptance\matrix-home shelf-motion

# Поиск: пустой запрос и ошибка SQLite
.\target\debug\examples\capture-window.exe --shell target\acceptance\matrix-search --search-empty-only

# Медиатека: треки, альбомы, исполнители, плейлисты, выбор и сортировка
.\target\debug\examples\capture-window.exe --library-stage4 target\acceptance\matrix-library wide
.\target\debug\examples\capture-window.exe --music-pages target\acceptance\matrix-collections C:\temp\matrix-profile offline
.\target\debug\examples\capture-window.exe --music-pages target\acceptance\matrix-collections C:\temp\matrix-profile compact

# Плейлист: заполненный, пустой фильтр, гостевой Spotify, сортировка, клавиатура
.\target\debug\examples\capture-window.exe --playlist target\acceptance\matrix-playlist
.\target\debug\examples\capture-window.exe --seed-playlist C:\temp\matrix-profile
.\target\debug\examples\capture-window.exe --playlist-source target\acceptance\matrix-playlist-source C:\temp\matrix-profile\mediadeka.sqlite3 spotify <ID>

# Альбом и исполнитель
.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-details --details
.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-details --details --high-contrast

# Очередь, нижний плеер, фокус и слайдеры
.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-controls --controls
.\target\debug\examples\capture-window.exe --player target\acceptance\matrix-player
.\target\debug\examples\capture-window.exe --silent-player target\acceptance\matrix-silent-player

# Настройки, язык, интеграции и сохранение
.\target\debug\examples\capture-window.exe --settings target\acceptance\matrix-settings
.\target\debug\examples\capture-window.exe --settings target\acceptance\matrix-settings --high-contrast
.\target\debug\examples\capture-window.exe --antislop-settings target\acceptance\matrix-antislop
.\target\debug\examples\capture-window.exe --uncensored-settings target\acceptance\matrix-uncensored

# Вход, тексты, история
.\target\debug\examples\capture-window.exe --login-ux target\acceptance\matrix-login
.\target\debug\examples\capture-window.exe --lyrics-stage6 target\acceptance\matrix-lyrics C:\temp\matrix.mp3
.\target\debug\examples\capture-window.exe --shell target\acceptance\matrix-history --history-visual-only

# Видео: отдельный нативный тест
cargo test --locked --features capture --lib ui::video::tests::visual::native_silent_local_video_visual -- --exact --ignored --nocapture

# Визуальный движок: 81 palette/pattern кейс
.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-visual --visual
.\target\debug\examples\capture-window.exe --fluid-glass target\acceptance\matrix-visual --appearance
```

После прогона обновить таблицу по фактическим PNG, A11y/JSON и отчётам.
Кадр без парного дерева или отчёта не повышает клетку до PASS.

## Связи

- Гейты качества — [quality-gates.md](quality-gates.md).
- Стратегия тестирования — [testing-strategy.md](testing-strategy.md).
- Взаимодействие и фокус — [interaction.md](../gui/interaction.md).
- Локализация — [localization.md](../gui/localization.md).
