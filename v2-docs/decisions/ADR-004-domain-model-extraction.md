---
id: decision.domain-model-extraction
status: accepted
type: decision
sources:
  - app2/src/model.rs
  - app2/src/model/reference.rs
  - app2/xtask/src/main.rs
depends_on:
  - architecture.model
used_by: []
related:
  - architecture.module-boundaries
---

# ADR-004: Выделение доменной модели

Status: Accepted

## Context

`music` и `providers` импортировали друг друга: провайдеры строили доменные
`MusicPage`, `ObjectRef` и типы текстов из `music`, а музыка вызывала
провайдерские валидаторы идентификаторов и URL-форматы. Правила проверки
идентификаторов существовали в двух местах (`music/reference.rs` и
`providers/playlists.rs`) и расходились для SoundCloud и Jellyfin. Любое
изменение wire-формата или доменного поля затрагивало оба модуля.

## Decision

Общий словарь вынесен в `src/model/`: `ProviderId`, `ObjectRef`/`ObjectKind`,
`Home*`, `MusicPage`, плейлист, типы текстов, чистый разбор публичных ссылок и
единственные валидаторы идентификаторов. `providers` и `music` зависят только
от `model`; `music` может зависеть от `providers`, но не наоборот. Публичные
пути (`providers::ProviderId`, `playlist::PlaylistTrack`,
`music::ObjectRef`) сохранены повторным экспортом, поэтому сериализованные
данные и внешний API не меняются.

`src/model` не импортирует другие модули crate. `cargo xtask quality
--architecture` проверяет это, а также запрещает `crate::music`, `crate::ui` и
`crate::visual` внутри `providers`.

## Alternatives

- Оставить цикл и задокументировать: не устраняет связность и не даёт гейту
  ничего проверять.
- Отдельный crate: лишняя сборочная единица для одного продукта, замедляет
  итерацию и не нужна для направления зависимостей.
- Перенести всё в `providers`: домен начал бы зависеть от адаптеров и сети.
- Оставить типы в `music` и передавать их в провайдеры через generic-параметры:
  усложняет каждый адаптер без практической выгоды.

## Consequences

- Цикл `music ↔ providers` физически отсутствует; повторное появление ловит
  architecture gate.
- Идентификаторы площадок проверяются в одном месте; расхождение SoundCloud и
  Jellyfin устранено.
- Добавление площадки требует типа в `model` и адаптера в `providers`, но не
  меняет экраны.
- Часть правил URL осталась в `model`: это чистые функции без сети. Сетевые
  части адресов по-прежнему в `providers::catalog` и `music::links`.
- Остальные циклы (`storage ↔ providers`, `playback ↔ music` и другие) не
  входили в это решение и перечислены в границах модулей.

## Related

- [Границы модулей](../architecture/module-boundaries.md)
- [Доменная модель](../architecture/model.md)
