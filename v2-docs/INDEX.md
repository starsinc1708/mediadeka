# Mediadeka: индекс технической документации

Продуктовая спецификация: [SPEC.md](SPEC.md). Карта зависимостей: [GRAPH.md](GRAPH.md).
Историческая хронология: [PROGRESS.md](PROGRESS.md).
Правила работы и документации: [DIRECTIVE.md](DIRECTIVE.md).
Очередь Linear, распределение работы и приёмка описаны в [регламенте LEAD](LEAD-PROTOCOL.md).
Передача контекста между агентами: [WORK-STATUS.md](WORK-STATUS.md).
[Изменения Astra-субагентов](notes/README.md) — сводки, реестр коммитов и непроведённая приёмка.
[Изменения Astra-субагентов](notes/README.md) — сводки, реестр коммитов и непроведённая приёмка.
Внешняя приёмка: [действия пользователя](USER-ACTIONS.md).

## Архитектура

- [Обзор](architecture/overview.md) — слои и направление зависимостей.
- [Границы модулей](architecture/module-boundaries.md) — домен, провайдеры, хранилище, UI; устранённый цикл `music ↔ providers` и оставшийся долг.
- [Доменная модель](architecture/model.md) — общий словарь ниже провайдеров и единственные правила идентификаторов.
- [Каноническая идентичность](domain/canonical-identity.md) — recording/release/release group, MBID/ISRC, provenance, confidence, ambiguity.
- [Исполнители](runtime/executors.md) — GPUI, пулы ввода-вывода и фазы восстановления.
- [Завершение приложения](runtime/graceful-shutdown.md) — ожидание пользовательских записей.
- [База данных](persistence/database.md) — SQLite, миграции, транзакции.
- [Резервная копия профиля](persistence/profile-backup.md) — экспорт, предварительный просмотр, слияние, восстановление и совместимость версий.
- [Кэши](cache/architecture.md) — профильные пределы, вытеснение, предзагрузка и офлайн-классификация в хранилище; [интерфейс и сценарии приёмки](gui/future-surfaces-ux.md#5-управление-кэшем-и-офлайн-медиатекой) описаны отдельно.
- [Поиск](media/local-search.md) — FTS5, локальные и сетевые результаты, область MusicScope, история и фокус, кэш поиска и палитра Ctrl+K.

## Исследования

- [Local-first Intelligent Music Library](research/local-first-library.md) — сводное исследование и шесть направлений (TIM-182–191).

- [Поиск](research/search-technologies.md) — локальный полнотекст, FTS5, ранжирование, кириллица и нечёткий поиск (TIM-45).
- [Аудиодвижок и DSP](research/audio-dsp.md) — границы реального времени, libmpv-фильтры и визуализация (TIM-46).
- [Видеокаталоги](research/video-catalogs.md) — локальная видеотека, метаданные и внешние каталоги (TIM-47).
- [Провайдеры](research/provider-matrix.md) — матрица возможностей, авторизации и рисков площадок (TIM-48).
- [Платформы и устройства](research/platforms.md) — desktop, Android, TV, DLNA и Cast (TIM-49); границы и условия приёмки Android/TV (TIM-105).
- [Архитектурный аудит](research/architecture-audit.md) — границы модулей, долги и приоритеты (TIM-63).
- [Распознавание записей](research/recording-recognition.md) — Chromaprint/AcoustID, альтернативы, заявленные лицензии, приватность и локальный прототип (TIM-147).
- [Пользовательские MusicScope](research/musicscope-composition.md) — именованные наборы источников, дубликаты и UX без второй медиатеки (TIM-146).
- [Расширения провайдеров](research/provider-extensions.md) — static adapter, Flacora, WASM/sidecar, permissions и credentials (TIM-111).
- [Синхронизация устройств](research/device-sync.md) — private/syncable, export, threat model, change log и конфликты (TIM-140).
- [Резолюция ADR-019](research/adr-019-review-resolution.md) — решения MAIN LEAD после ревью, MVP-1, FolderTarget, SAS и резерв миграций.
- [Mediadeka Sync](media/device-sync.md) — проект протокола сопряжения, отзыва и репликации двух профилей (TIM-61, TIM-102, TIM-123).
- [Handoff advanced technology](research/advanced-technology-handoff.md) — сводка TIM-147/146/111/140 для LEAD.

## Интеграции и безопасность

- [Контракт провайдеров](integrations/provider-contract.md) — DTO, восстановление, ошибки.
- [Единый адаптер плейлистов Spotify](integrations/provider-contract.md#единый-адаптер-плейлистов-spotify) — Playlist v2, rootlist, управление и восстановление.
- [Перенос и синхронизация](integrations/provider-contract.md#перенос-и-синхронизация) — плейлисты и лайки Spotify ↔ Яндекс Музыка.
- [Авторизация](integrations/authentication.md) — восстановление привязки и ротация refresh-токенов.
- [HTTP-транспорт](integrations/http-transport.md) — таймауты, rate limiting.
- [Lidarr](integrations/lidarr.md) — опциональный каталог своего сервера и импорт проверенных локальных файлов.
- [OpenSubsonic](integrations/opensubsonic.md) — подключение к Navidrome, каталог и настольное воспроизведение.
- [Spotify Connect](integrations/spotify-connect.md) — список устройств, перенос воспроизведения и громкость.
- [MusicBrainz](integrations/musicbrainz.md) — идентичность записей, ISRC, доказательства и кэш.
- [lrc.red](integrations/lrc-red.md) — ручной источник текстов, синхронизация TTML и LRC.
- [ListenBrainz](integrations/listenbrainz.md) — скробблинг, публичная история, статистика, CF/радио и граница аудио.
- [Настольные обновления](integrations/release-updates.md) — версии, заметки и граница проверки установщика.
- [Soloist](integrations/soloist.md) — сопряжение, управление Spotify Connect и граница аудиовыхода.
- [Учётные данные](security/credentials.md) — vault, DLL/URL-границы.

## Медиа и интерфейс

- [Torrent Acquisition](media/torrent-acquisition.md) — разрешённый закрытый транспорт, валидация и импорт (TIM-185/186).
- [Native Intelligent Music Library](media/native-library.md) — управление локальной коллекцией без отдельного сервера.
- [Локальные подписки и качество изданий](media/native-release-watch.md)
- [Сопоставление файлов и изданий](domain/native-file-matching.md)
- [Локальная медиатека](media/local-library.md) — наблюдатель, инкрементальная индексация.
- [Умные плейлисты](media/smart-playlists.md) — правила и обновляемая выборка медиатеки.
- [Рекомендации и автопродолжение](media/recommendations.md) — подборки, очереди и фильтр «Антислоп».
- [Taste Profile](media/taste-profile.md) — локальный профиль вкуса, детерминированные полки и объяснения.
- [MusicScope: провайдеры и пространства](media/musicscope-providers.md) — матрица функций, пробелов и переиспользования по источникам.
- [MusicScope: пространство и аккаунт](media/musicscope.md) — All/Provider/Profile/Local, назначения записи, capabilities, правила смены и ключи хранения.
- [Madok.Media: анализаторы и волна](media/madok-wave.md) — исследование переносимых идей, SQLite-модель и ADR.
- [Аудиоанализ](media/audio-analysis.md) — технологии, технические факты, benchmark TIM-133 и контракт TIM-56.
- [Журнал и статистика прослушивания](media/listening-history.md) — измерения плеера, недели и рейтинги.
- [Персонализация](media/personalization.md) — контракт отправки, чтений, согласия и durable outbox.
- [Звук в настольном плеере](media/desktop-sound.md) — выбор источника, аудиоконтракт, выход, переходы, эквалайзер и таймер сна.
- [Аудиотракт](media/audio-pipeline.md) — единый путь сигнала, режимы вывода, подтверждение bit-perfect, многополосный эквалайзер, AutoEQ и состояние тракта.
- [Совместное прослушивание](media/shared-listening.md) — приглашения, общая очередь и синхронизация OpenSubsonic.
- [Воспроизведение на Android](media/android-playback.md) — локальная медиатека, очередь и системная медиасессия.
- [Google Cast на Android](media/android-cast.md) — выбор приёмника, перенос очереди и временная выдача локальных файлов.
- [Android TV](media/android-tv.md) — самостоятельный клиент Jellyfin с навигацией пультом.
- [Вывод на UPnP/DLNA](media/dlna-output.md) — локальные файлы, управление рендерером, возврат к системному выводу.
- [Видео](media/local-video.md) — локальные файлы, TorrServer и восстановление позиции.
- [Видеомедиатека](media/video-library.md) — индексация локальных папок (TIM-80), серверные источники (TIM-81), экраны каталога (TIM-95), карточки фильмов и сериалов (TIM-160), история и продолжение просмотра (TIM-110).
- [Навигация](gui/navigation.md) — маршруты и фоновая каноникализация.
- [Единые музыкальные страницы](gui/unified-music-pages.md) — один каркас треков, релизов, плейлистов и артистов.
- [Язык настольного интерфейса](gui/localization.md) — выбор языка, ресурсы и добавление переводов.
- [Взаимодействие](gui/interaction.md) — autoscroll, кадры скрытого окна, громкость, оформление текстов.
- [Мини-плеер и системный трей](gui/desktop-controls.md) — отдельное окно, геометрия и команды плеера.
- [MusicScope UX](gui/musicscope-ux.md) — пространства All/Provider/Profile/Local, три режима главной, клавиатурный фокус и адаптивность.
- [Визуальная приёмка MusicScope](gui/musicscope-visual-acceptance.md) — сценарии, окна, DPI, команды и артефакты для пространств и режимов главной.
- [Будущие поверхности](gui/future-surfaces-ux.md) — proposed UX эквалайзера и выхода, статистики, радио, переноса, офлайна, поиска, видео и устройств; связь с существующими задачами Linear.
- [Визуальная доска будущих поверхностей](gui/future-surfaces-concepts.html) — статическая доска концепций на существующих токенах Fluid Glass.
- [Quality Gates](quality/quality-gates.md)
- [CI волны](quality/ci-wave.md) — один полный кроссплатформенный прогон на волну, локальные проверки задач и защита `main`.
- [Готовность Beta](quality/beta-release-readiness.md) — обязательные и условные критерии, фактические блокеры и решения перед релиз-кандидатом.
- [Сценарии внешней приёмки](quality/external-acceptance.md) — сервисы, Spotify Connect, Soloist, DLNA, Cast, авторизация, API и оборудование.
- [Docker-стенд для медиапровайдеров](quality/docker-acceptance.md) — реальная серверная проверка Jellyfin, TorrServer и OpenSubsonic.
- [Проектные Agent Skills](quality/agent-skills.md) — роли, активация в Codex, источники, ревизии и лицензии.
- [Происхождение бинаря и handoff](quality/artifact-provenance.md) — target worktree, SHA-256, свежесть и продолжение без истории чата.
- [Аудит резервных stash и ветки wip](quality/backup-audit-2026-12-07.md) — классификация уникальных и устаревших изменений без восстановления.
- [Стратегия тестирования](quality/testing-strategy.md)
- [Приёмка встроенной музыкальной медиатеки](quality/native-library-acceptance.md)
- [Нативная проверка музыкальных страниц](quality/unified-music-pages.md)
- [Аудит компонентов](quality/license-audit.md) — анализаторы, модели, FFmpeg/libmpv и Madok.Media: технические факты, наличие уведомлений/исходников и вопросы владельцу.
- [Матрица нативных экранов](quality/visual-matrix.md) — 17 классов × 7 состояний, доказательства и инвалидация после 2026-12-03.
- [Остаточные нативные сценарии](quality/native-scenarios.md) — команды, доказательства и статусы NOT VERIFIED/OPEN на текущей базе.
- [Базовые показатели производительности](quality/performance-baseline.md) — сценарии и бюджеты #30/#31, evidence и границы доказательств.
- [Измерение времени сборки](quality/performance-baseline.md#build-and-check-budget-31) — `measure-build.ps1`, сценарии cold/no-op/touched и Quality Gates.

## Решения

- [ADR-001](decisions/ADR-001-credential-rotation.md) — сохранение ротированного гранта.
- [ADR-002](decisions/ADR-002-shutdown-gate.md) — ожидание записей при закрытии.
- [ADR-003](decisions/ADR-003-incremental-folder-index.md) — инкрементальная индексация папок.
- [ADR-004](decisions/ADR-004-domain-model-extraction.md) — доменная модель ниже провайдеров; цикл `music ↔ providers` устранён.
- [ADR-005](decisions/ADR-005-credential-vault-mutex.md) — мьютекс vault; первопричина нестабильного credential-теста.
- [ADR-006](decisions/ADR-006-pending-like-intent.md) — намерение лайка до сети и повтор после перезапуска.
- [ADR-007](decisions/ADR-007-credential-cleanup.md) — согласование SQLite и vault при сбое записи.
- [ADR-008](decisions/ADR-008-android-media-session.md) — системная медиасессия Android.
- [ADR-009](decisions/ADR-009-listening-statistics-scope.md) — привязки аудио и метаданных в статистике.
- [ADR-010](decisions/ADR-010-android-cast-relay.md) — временный HTTP relay для Google Cast.
- [ADR-011](decisions/ADR-011-shared-listening-lan.md) — граница доверия LAN-комнаты и собственный доступ к каталогу.
- [ADR-012](decisions/ADR-012-desktop-audio-input.md) — граница входа PCM, общий тракт libmpv и внешний вывод.
- [ADR-013](decisions/ADR-013-musicscope-scope.md) — пространства MusicScope, транзакционная смена и ключи хранения.
- [ADR-014](decisions/ADR-014-canonical-identity.md) — личная медиатека TIM-182, идентичность записей и границы fingerprint.
- [ADR-015](decisions/ADR-015-personalization-consent.md) — источник истины, очередь, согласие и experimental-чтения.
- [ADR-016](decisions/ADR-016-audio-analysis.md) — собственный DSP над PCM libmpv, границы анализа и отложенный ML.
- [ADR-017](decisions/ADR-017-audio-output-modes.md) — режимы вывода, подтверждение bit-perfect и отказ от второго движка.
- [ADR-018](decisions/ADR-018-video-library.md) — модель видеомедиатеки, один медиадвижок libmpv и схема каталога (миграция 67).
- [ADR-019](decisions/ADR-019-device-sync.md) — user-owned target, E2EE, идентичность устройства, change log и конфликты Mediadeka Sync.
- [ADR-019: пакет ревью](decisions/ADR-019-review-package.md) — MVP-1, транспорт, свойства и вопросы Security/Architect.
- [ADR-020](decisions/ADR-020-bundled-torrent-worker.md) — комплектный libtorrent worker, точный loopback-допуск и критерии включения.
- [ADR-021](decisions/ADR-021-library-source-presets.md) — proposed: локальные именованные фильтры медиатеки, строгий состав источников и жизненный цикл (TIM-146).
- [ADR-022](decisions/ADR-022-local-fingerprint-candidates.md) — proposed: локальный аудиоотпечаток только как подсказка, без автосвязи и сетевой отправки (TIM-147).
- [ADR-023](decisions/ADR-023-smart-playlist-account-binding.md) — принятое решение о привязке умного плейлиста к аккаунту, барьер версии и откат (TIM-153).
- [ADR-025](decisions/ADR-025-verified-library-import.md) — идентичность файла, подтверждение импорта, синхронизация и автозапуск.
- [ADR-024](decisions/ADR-024-provider-extension-boundaries.md) — встроенные адаптеры, модель угроз и условия пересмотра решения о расширениях (TIM-111).
