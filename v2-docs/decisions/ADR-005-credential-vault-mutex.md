---
id: decision.credential-vault-mutex
status: accepted
type: decision
sources:
  - app2/src/storage/vault.rs
  - app2/src/storage/tests.rs
depends_on:
  - security.credentials
used_by: []
related:
  - persistence.database
---

# ADR-005: Именованный мьютекс для Windows Credential Manager

Status: Accepted

## Context

Доступ к общему на пользователя Credential Manager сериализовался файловой
блокировкой `%LOCALAPPDATA%\Mediadeka\app2-vault.lock`: открытие с
`share_mode(0)`, повтор каждые 10 мс и общий дедлайн 3 секунды. Тест
`storage::tests::concurrent_apps_keep_separate_credentials` запускает шесть
копий приложения, и при полном прогоне к ним добавляются другие тесты vault.
Под нагрузкой часть процессов исчерпывала дедлайн и получала
`TimedOut("Windows credential storage is busy")`; тест падал без диагностики,
потому что stderr дочерних процессов отбрасывался.

## Evidence

Старая реализация воспроизведена на текущем коде: 32 параллельных процесса
`verified_account_and_vault_survive_restart_and_abort_an_uncommitted_rotation`
— 30/32 прошли, 2 упали с `TimedOut`. Та же нагрузка после замены блокировки —
32/32. Полный набор: 526 тестов, 0 падений.

## Decision

Windows-доступ сериализуется именованным мьютексом
`Local\Mediadeka-app2-vault` (`CreateMutexW` + `WaitForSingleObject(INFINITE)`),
освобождается в `Drop`. Ожидание блокирующее и очередь отдаёт ОС, поэтому нет
ни опроса, ни дедлайна, ни голодания процессов.

## Alternatives

- Увеличить таймаут: маскирует голодание и задерживает закрытие.
- Повторять упавший тест: не устраняет production-риск.
- Отказаться от сериализации: `CredWriteW` к разным целям допустим, но
  очистка и чтение одного target из двух процессов гоняются.
- Named pipe/мьютекс на профиль: сложнее, профили делят один vault.

## Consequences

- Параллельные экземпляры приложения больше не теряют запись credential.
- Ожидание не ограничено таймаутом; зависший держатель блокирует остальных,
  но падение процесса освобождает мьютекс (`WAIT_ABANDONED`).
- Тест теперь сохраняет stderr детей, поэтому будущие падения диагностируемы.

## Related

- [Учётные данные](../security/credentials.md)
