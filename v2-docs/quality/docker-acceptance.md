---
id: quality.docker-acceptance
status: active
type: guide
sources:
  - infra/acceptance/compose.yaml
  - infra/acceptance/nginx.conf
  - infra/acceptance/prepare-media.ps1
  - infra/acceptance/seed-fixture.py
  - infra/acceptance/stand.ps1
  - app2/src/ui/video/tests/torrserver.rs
depends_on:
  - quality.testing-strategy
  - integrations.authentication
  - integrations.opensubsonic
  - media.local-video
related:
  - quality.external-acceptance
  - quality.artifact-provenance
---

# Docker-стенд для приёмки медиапровайдеров

Стенд запускает реальные Jellyfin, Navidrome и TorrServer на отдельной
внутренней сети Compose. Шлюз публикует HTTP только на `127.0.0.1`.
Серверы получают сгенерированные файлы через монтирования только для
чтения. Фикстура включает FLAC и MP3, обложку альбома, фильм, сериал из
двух сезонов по два эпизода и MKV с двумя аудиодорожками, субтитрами и
главами. Приватный торрент содержит этот MKV и текстовый файл. Одноразовый
трекер принимает только хеш фикстуры, а локальный пир передаёт части
TorrServer по BitTorrent. Внешние трекеры и поиск пиров отключены.

| Провайдер | Адрес | Версия |
| --- | --- | --- |
| Jellyfin | `http://127.0.0.1:18096` | [12.4.0](https://github.com/jellyfin/jellyfin/releases/tag/v12.4) |
| OpenSubsonic | `http://127.0.0.1:14533` | [Navidrome 0.65.0](https://github.com/navidrome/navidrome/releases/tag/v0.65.0) |
| TorrServer | `http://127.0.0.1:18090` | [MatriX.152](https://github.com/YouROK/TorrServer/releases/tag/MatriX.152) |

Образы провайдеров, шлюза Nginx и Python закреплены по digest в
[Compose](../../infra/acceptance/compose.yaml). Для запуска нужны локальный
Linux Docker Engine с Compose, PowerShell 7.4+ и `ffmpeg` с `libx264` и
`libmp3lame` в `PATH`. На Windows проверка выполнена через Docker Desktop
с Linux Engine. Серверное аппаратное транскодирование в таком окружении
выходит за рамки стенда. [Контейнеры Jellyfin](https://jellyfin.org/docs/general/installation/container/).

## Запуск и проверка

Из корня репозитория запустить команды в PowerShell. Каталог `$fixture`
создаётся при первом `Up`. Для повторного запуска используйте тот же
каталог. Одновременно порты занимает один проект стенда.

```powershell
$fixture = Join-Path ([IO.Path]::GetTempPath()) ('mediadeka-acceptance-' + [Guid]::NewGuid().ToString('N'))
& ./infra/acceptance/stand.ps1 Up $fixture
& ./infra/acceptance/stand.ps1 Verify $fixture
& ./infra/acceptance/stand.ps1 Recover $fixture
```

`Up` печатает адреса, каноническую ссылку TorrServer `/stream` и путь к
локальному `acceptance-state.json`. В файле создаются отдельные тестовые
администраторы и обычные пользователи Jellyfin и Navidrome со случайными
паролями. Для подключения приложения используйте имя из `Listener` и
`JellyfinPassword` или `NavidromePassword`. Держите файл с паролями локально.

`Verify` проверяет API Jellyfin, включая обычный вход и Quick Connect,
каталог, поиск, пагинацию, постер, оригинальный диапазон, дорожки и сохранение
позиции. Для OpenSubsonic он проверяет восстановление по паролю, артиста,
альбом, поиск, порядок плейлиста и совпадение обоих аудиопотоков с исходными
файлами. Для TorrServer он проверяет описание и выбор файла, диапазон
байтов, декодирование кадров после перемотки и HTTP 404 для неверного индекса.
Доказательство сохраняется в `server-acceptance.json`.

`Recover` останавливает и поднимает каждый сервер стенда по очереди. Он
проверяет ошибку шлюза при остановке, восстановление токена Jellyfin и
обычного аккаунта Navidrome, повторное добавление фикстуры и проверку
байтов TorrServer. Результат сохраняется в `server-recovery.json`.
Выполняйте его до нативной приёмки либо в рамках сценария потери связи.

## Нативное приложение

Запустите собранный EXE с отдельным `MEDIADEKA_PROFILE_DIR`, добавьте
подключения на адреса стенда и сохраните SHA бинаря, кадры и UIA по правилам
[происхождения артефактов](artifact-provenance.md). В Jellyfin откройте
музыкальный альбом и серию, проверьте смену эпизода, дорожки, субтитры,
перемотку и продолжение просмотра. В OpenSubsonic откройте альбом и
`Mediadeka Acceptance Playlist`, проверьте оба оригинала и восстановление
подключения после перезапуска клиента. Для TorrServer вставьте ссылку,
выданную `Up`, в поле видео либо задайте её в `MEDIADEKA_REAL_TORRSERVER_URL`
для существующего Windows-теста `native_real_torrserver_restores_seek`.
Перед повторным тестом после простоя можно ещё раз запустить `Up`, чтобы
загрузить метаданные приватного торрента. Серверные JSON и доказательства
из приложения фиксируются отдельно.

## Остановка

```powershell
& ./infra/acceptance/stand.ps1 Down $fixture
& ./infra/acceptance/stand.ps1 Purge $fixture
```

`Down` останавливает и удаляет контейнеры и сети выбранного проекта,
сохраняя его тома. `Purge` удаляет также именованные тома этого проекта.
Обе команды сохраняют каталог фикстуры, локальные файлы и отчёты.
