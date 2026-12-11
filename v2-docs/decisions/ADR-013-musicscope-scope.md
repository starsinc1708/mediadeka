---
id: decision.musicscope-scope
status: accepted
type: decision
sources:
  - app2/src/music/library/index.rs
  - app2/src/state.rs
  - app2/src/storage.rs
  - app2/src/storage/space_view.rs
  - app2/src/storage/history.rs
  - app2/src/storage/local_changes.rs
  - app2/src/ui/history.rs
  - app2/src/ui/history/jobs.rs
  - app2/src/ui/home/feeds.rs
  - app2/src/ui/workspace/routes.rs
  - app2/src/ui/workspace/startup.rs
  - app2/src/playback.rs
  - app2/src/music/likes.rs
depends_on:
  - media.musicscope-scope
  - media.musicscope-providers
  - integrations.provider-contract
  - gui.navigation
  - architecture.model
  - media.recommendations
  - persistence.database
used_by: []
related:
  - decision.listening-statistics-scope
  - decision.pending-like-intent
  - media.smart-playlists
  - media.listening-history
  - media.desktop-sound
---

# ADR-013 — Пространство MusicScope, аккаунт и навигация

Status: Accepted

## Context

В коде уже есть три разных представления источника: `ActiveSession` для
главной (`app2/src/state.rs`), `Scope` для медиатеки
(`app2/src/music/library/index.rs`) и `FeedSource` для лент
(`app2/src/ui/home/feeds.rs`). Они совпадают не всегда: главная показывает один
аккаунт, медиатека — локальные файлы, все аккаунты или один профиль, а очередь
может звучать из профиля, отличного от активного.

Из этого возникают вопросы, на которые код пока отвечает по-разному: что считать
пространством, можно ли выбрать «все площадки» как активное пространство, где
хранить фильтры и настройки, кому принадлежат фоновые задачи и что происходит
при смене профиля. Без общего контракта легко получить запись лайка в «All»,
потерю очереди при переключении или фильтр, переживший отзыв профиля.

## Decision

1. **Два уровня пространства.**
   - Пространство аккаунта — ровно один `ActiveSession::Guest` или
     `ActiveSession::Account`. Оно определяет главную.
   - Пространство контента — `Scope::Local` или
     `Scope::Provider { provider, profile }`. Оно определяет медиатеку и
     служит долговечным ключом.
2. **`All`, `Provider`, `Custom` — виды, а не ключи источника.**
   `All` — пустой `Vec<Scope>`; `Provider` — фильтр `Option<ProviderId>` и
   `SmartSource::Provider`. `Custom` не введён; `Vec<Scope>` и одно правило
   умного плейлиста не дают сохранённый именованный набор с состоянием вида.
   Ни один вид не является целью записи, потока или очереди. Отдельное
   предложение TIM-146 остаётся [proposed](ADR-021-library-source-presets.md).
3. **Четыре независимые привязки.** Метаданные (`PlaylistKey`,
   `LikeIdentity`), аудио (`SoundSource`, `CachedAudio.owner`), вывод
   (`PlaybackMode`) и действие (`Destination`, `writable`) не выводятся одна из
   другой. Правило метаданных и аудио уже закреплено ADR-009.
4. **Смена пространства транзакционна.** Сессия восстанавливается, привязка
   проверяется, затем `startup` и `account_source` меняются в одной транзакции.
   До коммита активно прежнее пространство; ошибка или отмена оставляют его.
5. **Ключ контентного пространства — `(provider, profile_id)`; локальное — пустая
   пара.** Существующие таблицы уже используют эту форму. Вид `All` в
   `space_view` отличается полем `scope_kind`. Новые пространственные настройки
   добавляются отдельными таблицами `space_view` и `space_selection`, без
   переписывания глобальных настроек. `space_selection` хранит одну строку —
   последний выбранный источник — и читается при запуске до `space_view`.
6. **Задачи принадлежат владельцу.** Лента — `FeedSource`; страница каталога —
   `Account` и объект; медиатека и поиск — агрегат. При смене пространства
   задачи прежнего источника переиспользуются; при отзыве или отключении
   профиля отменяются и удаляются.
7. **Capabilities — производные.** `SpaceCapabilities` вычисляется из
   действующих гейтов (`has_track_radio`, `supports_append`,
   `destinations_for_recordings`, `downloads::providers()`) и не сохраняется.
   `Yes` ставится только при наличии гейта; иначе `Unknown`.

Введённые типы и ключи:

```rust
impl ActiveSession {
    pub(crate) fn scope(&self) -> Option<Scope>;
    pub(crate) fn space_capabilities(&self) -> SpaceCapabilities;
}

pub(crate) enum SpaceSupport { Yes, No, Unknown }

pub(crate) struct SpaceCapabilities {
    pub home: SpaceSupport,
    pub track_radio: SpaceSupport,
    pub like_write: SpaceSupport,
    pub playlist_append: SpaceSupport,
    pub original_download: SpaceSupport,
    pub profile_selection: bool,
    pub device_code: bool,
}

pub(crate) enum SpaceKind {
    All,
    Local,
    Profile,
}

pub(crate) struct SpaceView {
    pub query: String,
    pub sort: LibrarySort,
    pub downloaded: bool,
    pub group: Option<LibraryGroup>,
}

impl Store {
    pub(crate) fn space_view(
        &self,
        kind: SpaceKind,
        provider: &str,
        profile_id: &str,
        tab: &str,
    ) -> Result<Option<String>>;
    pub(crate) fn space_selection(&self) -> Result<Option<(SpaceKind, String, String)>>;
    pub(crate) fn save_space_selection(
        &self,
        kind: SpaceKind,
        provider: &str,
        profile_id: &str,
    ) -> Result<()>;
}
```

`SpaceKind` принадлежит слою хранения и сериализуется строкой `all`, `local`,
`profile`. `SpaceView` и его serde-представление живут рядом с `LibraryLocation`
в UI; `Store::space_view` работает только с ключом и JSON-полезной нагрузкой и
не знает UI-типов. Выбор источника в UI выражается существующим
`Option<Scope>`: `None` — `All`, `Some(Local)`, `Some(Provider)`. Таблица
`space_view` зарегистрирована следующей записью `MIGRATIONS`; запись идёт через
`LocalChange::SpaceView`. Вид сохраняется при уходе с вкладки или маршрута,
смене источника и закрытии, а чтение применяется только к актуальному ключу,
вкладке и поколению. Запись истории навигации с пользовательским видом остаётся
авторитетной в пределах сеанса. `space_selection` — следующая запись реестра:
выбор сохраняется при смене источника и штатном сохранении маршрута, а
отключение профиля, на который он указывает, сбрасывает строку на `All`.

Инварианты:

- Смена пространства не меняет играющий трек и очередь.
- Только явное отключение профиля удаляет его записи из очереди.
- `All` и `Provider` не создают назначений записи и не объединяют профильные
  идентичности Jellyfin и OpenSubsonic.
- Новое пространство не устанавливается до успешного восстановления и коммита.
- Фильтры, история, снимки и кэш принадлежат ключу пространства; навигационный
  стек от пространства не зависит.
- Последний выбранный источник хранится одной строкой `space_selection`;
  отсутствие строки означает `All`, а отключение выбранного профиля сбрасывает
  выбор на `All`.
- Результат фоновой задачи применяется только к своему владельцу и поколению.
- `Unknown` capability не показывается как доступная возможность.

## Alternatives

- **Одно глобальное «текущее пространство» с `All` и `Provider`.** Пришлось бы
  хранить неоднозначную цель записи: непонятно, в какой профиль писать лайк и
  чей поток открывать. Отклонено.
- **Отдельная оболочка или экран на каждую площадку.** Дублирует навигацию,
  медиатеку и очередь; противоречит матрице переиспользования
  [провайдеров MusicScope](../media/musicscope-providers.md).
- **Сбрасывать очередь при смене профиля.** Теряет текущее воспроизведение и
  противоречит существующему независимому восстановлению очереди. Отклонено.
- **Хранить `SpaceCapabilities` в `account.capabilities`.** Флаги устаревают
  при изменении адаптера и начинают обещать неподдерживаемое. Оставлено
  производное вычисление.
- **Ввести `Custom` сейчас.** Отложено до подтверждённой потребности; умные
  плейлисты остаются альтернативой для коллекций по правилам.
- **Хранить фильтры в `workspace_route`.** Маршрут не содержит
  `LibraryLocation`; расширение сломало бы совместимость и смешало навигацию с
  настройками пространства. Отклонено в пользу отдельной таблицы.

## Consequences

- Главная и медиатека могут показывать разные пространства одновременно; это
  осознанное поведение, а не рассинхронизация.
- `Provider`-вид остаётся только для отображения. Для записи и аудио
  интерфейс обязан разрешить его в конкретный профиль.
- Появляется требование к подписи профиля в фильтрах: сейчас
  `Scope::label`/`scope_label` показывает только площадку, поэтому два профиля
  Jellyfin неразличимы. Это долг интерфейса, а не хранения.
- Фильтры по ключу пространства и вкладке сохраняются в `space_view`;
  позиция списка после перезапуска не сохраняется. Последний выбранный источник
  сохраняется в `space_selection`, читается при запуске до `space_view` и
  восстанавливается при первом открытии медиатеки. Очистка `space_view` и
  сброс `space_selection` на `All` при явном отключении профиля реализованы;
  при отзыве строки сохраняются для повторного входа того же профиля.
- Глобальные настройки (звук, оформление, язык, вид коллекций) остаются
  глобальными; их не нужно дублировать по профилям.
- Задачи и кэши получают явного владельца, что упрощает проверку устаревших
  ответов при смене профиля и отзыве.
- Миграции аддитивны и append-only: `space_view` — версия 63,
  `space_selection` — версия 64, индекс журнала — версия 65. Версия — это
  позиция в [реестре миграций](../persistence/database.md#резервирование-миграций),
  а не отдельный счётчик. Новые таблица, индекс и вариант `LocalChange` не
  переписывают существующие ключи. Номера 66–72 остаются за другими
  контрактами: canonical identity 66–68, personalization 69, madok-wave 70,
  search 71, video 72. Порядок шагов — в
  [спецификации](../media/musicscope.md#migration-plan).
- Доменные типы `scope`/`space_capabilities` реализованы; гейт главной и
  определение гостя в интерфейсе используют их без изменения поведения.
  Явные поколения владельцев задач, очистка при отключении и агрегат
  `Provider` остаются вне этого шага.

## Related

- [Спецификация MusicScope](../media/musicscope.md)
- [Провайдеры и пространства](../media/musicscope-providers.md)
- [Навигация](../gui/navigation.md)
- [Доменная модель](../architecture/model.md)
- [База данных](../persistence/database.md)
- [Рекомендации](../media/recommendations.md)
- [Статистика прослушивания](../media/listening-history.md)
- [ADR-009](ADR-009-listening-statistics-scope.md)
- [ADR-006](ADR-006-pending-like-intent.md)
