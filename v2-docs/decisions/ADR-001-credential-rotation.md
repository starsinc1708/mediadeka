---
id: decision.credential-rotation
status: accepted
type: decision
sources:
  - app2/src/providers.rs
  - app2/src/providers/yandex/auth.rs
  - app2/src/providers/spotify.rs
  - app2/src/state/recovery.rs
depends_on: []
used_by: []
related:
  - integrations.authentication
---

# ADR-001: Сохранение ротированного гранта

Status: Accepted

## Context

Spotify и Яндекс Музыка могут выдать новый refresh-токен и сразу сделать
старый недействительным. Проверка профиля выполняется после обмена и может
завершиться сетевой ошибкой или отменой. Если записывать грант только после
успешной проверки, пользователь теряет сессию.

## Decision

`providers::restore` и `providers::renew` принимают изменяемые credentials и
записывают обменённый грант до проверки профиля. `state::recovery` сохраняет
изменение даже при ошибке, условно по старому `credential_ref`, и не считает
ошибку профиля основанием для удаления аккаунта.

## Alternatives

- Сохранять токен внутри провайдера: нарушает границу слоёв и требует Store.
- Возвращать credentials в ошибке: расширяет тип ошибки и все места построения.
- Повторный вход: теряет сессию и требует пользователя.

## Consequences

- Ошибка профиля больше не уничтожает действующую сессию.
- Конкурентный refresh не перезаписывает более новый грант.
- Отозванный токен по-прежнему удаляет аккаунт.

## Related

- [Авторизация](../integrations/authentication.md)
- `app2/src/providers/yandex/auth.rs`
- `app2/src/providers/spotify.rs`
