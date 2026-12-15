---
id: quality.license-audit
status: active
type: audit
sources:
  - LICENSE
  - app2/Cargo.toml
  - app2/Cargo.lock
  - v2-docs/SPEC.md
  - docs/QUALITY.md
  - licenses
  - scripts/Get-Libmpv.ps1
  - scripts/Get-Windows-MediaSources.ps1
  - scripts/Build-Libmpv.sh
  - scripts/Build-MacOS-FFmpeg.sh
  - scripts/Build-Desktop-Release.sh
  - scripts/Check-Desktop-Release.sh
  - scripts/Check-Desktop-Runtime-Sources.py
  - scripts/Check-Windows-Beta.py
  - scripts/Build-Release.ps1
  - scripts/Relocate-MacOS-Libraries.py
  - .github/workflows/linux-macos.yml
  - app2/src/integrations/COPYING
  - v2-docs/integrations/provider-contract.md
  - v2-docs/media/android-cast.md
depends_on:
  - quality.quality-gates
  - quality.engineering-directive
  - integrations.provider-contract
used_by: []
---

# Сторонние компоненты: технический аудит и вопросы владельцу

## Назначение и граница

Документ фиксирует технические факты о сторонних компонентах Mediadeka:
ревизию, заявленную upstream-лицензию, способ поставки, наличие файлов
уведомлений и исходников, а также открытые вопросы для владельца. Он не
содержит юридических выводов, не разрешает и не запрещает распространение и не
заменяет проверку владельцем.

- Заявленная лицензия и SPDX-идентификатор ниже — непроверенный upstream-факт.
  Они приведены для атрибуции и технического обзора, а не как подтверждённое
  право использования.
- Статус прав по всем компонентам — `OWNER_REVIEW_REQUIRED`, пока владелец не
  подтвердит иное. Технический статус (`linked`, `bundled`, `subprocess`,
  `weights`, `reference`) от него не зависит.
- Технические GO/NO-GO по работоспособности, производительности, стабильности,
  архитектуре, сопровождению и безопасности разрешены. Юридические и
  лицензионные GO/NO-GO остаются за владельцем.
- Подтверждённые владельцем продуктовые решения сохраняются. В частности,
  Spotify остаётся основной интеграцией с существующим Client ID, OAuth PKCE и
  полным воспроизведением через Soloist.

## Способы поставки

| Способ | Значение |
| --- | --- |
| `linked` | Компонент линкуется в приложение или разделяемую библиотеку. |
| `bundled` | Файлы поставляются в пакете и линкуются приложением. |
| `subprocess` | Отдельный процесс с простым интерфейсом. |
| `weights` | Модель или данные, отдельные от кода. |
| `reference` | Только ссылка на проект; код и данные не поставляются. |

## Техническая матрица

Заявленная лицензия не проверена владельцем. Вопросы в последней колонке
адресованы владельцу; агенты не принимают по ним решение.

| Компонент | Версия / ревизия | Заявленная лицензия | Поставка | Техническая заметка | Вопрос владельцу |
| --- | --- | --- | --- | --- | --- |
| Mediadeka | `842d9c52` | MIT | `linked` | `LICENSE` в корне | Подтвердить выбранную лицензию продукта |
| FFmpeg, macOS | 7.1.5, `--disable-gpl --disable-nonfree --disable-version3` | LGPL-2.1-or-later | `bundled` dylibs | В пакете есть LGPL-текст, `ffmpeg-source.json` и исходники | Подтвердить полноту уведомлений и исходников |
| FFmpeg, Linux | 6.1.1 из Ubuntu 24.04 `libav*-dev` | Заявлено GPL-2.0-or-later, пакет собран с `--enable-gpl` | `linked` в `libmpv.so.2` | DEB не содержит FFmpeg; зависит от системных `libav*` | Какие условия применяются к динамической зависимости и что писать в release notes |
| FFmpeg, Windows | `N-129133-g1328c5613` внутри `libmpv-2.dll` | Заявлено LGPL; флаги зафиксированы для соседнего upstream EXE | `bundled` внутри DLL | Beta включает уведомления и отдельный архив исходников | Подтвердить достаточность уведомлений, исходников и рецептов |
| mpv / libmpv, Linux и macOS | 0.40.0, `-Dgpl=false` | LGPL-2.1-or-later | `bundled` shared library | Есть `libmpv-LICENSE.LGPL` и tarball mpv | Подтвердить достаточность исходников и возможности замены |
| mpv / libmpv, Windows | git `b7339522cd` из `zhongfly/mpv-winbuild`, ассет `mpv-dev-lgpl` | Заявлено LGPL | `bundled` DLL | Beta включает upstream-тексты и отдельные исходники mpv и двух рецептов сборки | Подтвердить достаточность комплекта |
| Aubio | 0.4.9 | Заявлено GPL-3.0-or-later | Не включён; предлагается | Технически возможно `linked` или `subprocess` | Допустимо ли использование и на каких условиях |
| Essentia | 2.1-beta | Заявлено AGPL-3.0-or-later | Не включён; предлагается | Технически возможно `bundled`/`subprocess` | Допустимо ли использование в продукте |
| MusiCNN / MTG weights | Артефакты `essentia-models` | Заявлено CC BY-NC-SA 4.0 | `weights` | Нужна атрибуция UPF/MTG | Допустима ли поставка и для какого использования |
| ONNX Runtime | Пока не закреплён | Заявлено MIT | `bundled` native library | Нужны `LICENSE` и `ThirdPartyNotices.txt` | Подтвердить версию и уведомления |
| `ort` | 2.0.0-rc.15 | Заявлено MIT OR Apache-2.0 | `linked` | Нужен текст лицензии | Подтвердить уведомления |
| `tract-onnx` | 0.23.11 | Заявлено MIT OR Apache-2.0 | `linked` | Нужен текст лицензии | Подтвердить уведомления |
| `candle-core` | 0.11.1 | Заявлено MIT OR Apache-2.0 | `linked` | Нужны текст лицензии и `NOTICE` | Подтвердить уведомления |
| `symphonia` | 0.6.1 | Заявлено MPL-2.0 | `linked` | Нужны текст и исходники изменённых MPL-файлов | Подтвердить, были ли изменения |
| `rubato` | 5.1.0 | Заявлено MIT OR Apache-2.0 | `linked` | Нужен текст лицензии | Подтвердить уведомления |
| `realfft` | 3.5.1 | Заявлено MIT | `linked` | Нужен текст лицензии | Подтвердить уведомления |
| `ebur128` | 0.1.11 | Заявлено MIT | `linked` | Нужен текст лицензии | Подтвердить уведомления |
| `fundsp` | 0.23.0 | Заявлено MIT OR Apache-2.0 | `linked` | Нужны текст лицензии и `NOTICE` | Подтвердить уведомления |
| `nnnoiseless` | 0.5.2 | Заявлено BSD-3-Clause | `linked` | Нужен copyright notice | Подтвердить уведомления |
| `bliss-audio` | 0.14.0 | Заявлено GPL-3.0-only | Не включён | Технически возможен `linked` | Допустимо ли использование |
| `rubberband` | 0.1.5 | Заявлено GPL-2.0-or-later | Не включён | Технически возможен `linked` | Допустимо ли использование |
| Madok.Media | `4b9b4c6c` | Лицензия не указана | `reference` | Только ссылка на проект | Допустимо ли копирование идей и кода |
| Sonora и `ytmusic-rs` | Перенесённые интеграции | Заявлено GPL-3.0 | `linked` | `app2/src/integrations/COPYING` | Подтвердить происхождение и условия использования |
| FckCensor / FckCensorData | `64ccdfc7` / `10187b7a` | MIT / лицензия не указана | `reference` | Ссылка на проект; данные не включены | Подтвердить допустимость ссылок и данных |

## FFmpeg и libmpv: подтверждённые технические факты

- macOS-сборка явно отключает GPL, nonfree и version3; в пакет входят
  LGPL-текст, манифест исходников и tarball.
- Linux DEB поставляет `libmpv.so.2`, LGPL-текст и исходники mpv. FFmpeg в
  пакет не входит: `Depends` указывает на системные `libavcodec60`,
  `libavfilter9`, `libavformat60`, `libavutil58`, `libswresample4` и
  `libswscale7` Ubuntu 24.04, собранные с `--enable-gpl`.
  Флаг присутствует в `debian/rules` исходного пакета Ubuntu 6.1.1.
  [Исходный пакет Ubuntu Noble](https://packages.ubuntu.com/noble/video/ffmpeg).
- Windows Beta использует закреплённый `libmpv-2.dll` из ассета
  `mpv-dev-lgpl`. Из DLL извлекается строка версии FFmpeg
  `N-129133-g1328c5613`. В том же upstream-job для упаковки извлечён
  соседний `ffmpeg.exe` из каталога сборки. Его `-version` выдаёт ту же
  версию, включает `--enable-version3` и не содержит
  `--enable-gpl` или `--enable-nonfree`. Это наблюдение для
  соседнего EXE. Полная команда линковки конкретной DLL отдельно не
  аттестована.
  [Upstream-сборка Windows LGPL](https://github.com/zhongfly/mpv-winbuild/actions/runs/44539108590/job/135612458698).
- Наличие GPL-зависимости само по себе не является доказательством нарушения.
  Применимые условия и достаточность упаковки определяет владелец; агенты
  фиксируют факты и готовят вопрос.

## Технический чеклист упаковки

Фактическое наличие файлов, а не юридический вывод:

- Windows Beta setup и ZIP включают `LICENSE`, GPUI-тексты,
  `build-info.json` и upstream-уведомления libmpv и FFmpeg. Отдельный
  каталог рядом с setup включает архивы исходников libmpv и FFmpeg
  по точным SHA, исходники `zhongfly/mpv-winbuild` с
  `compile-lgpl-libmpv.patch` и базовый рецепт
  `shinchiro/mpv-winbuild-cmake`. Все четыре архива сверяются при скачивании
  и входят в манифест SHA-256. У прежних Preview этих дополнений нет.
- Linux DEB: `libmpv-LICENSE.LGPL`, `libmpv-source.tar.gz`, MIT `copyright`;
  FFmpeg не поставляется.
- macOS ZIP: `ffmpeg-LICENSE.LGPLv2.1`, `ffmpeg-source.json`, исходники
  FFmpeg/mpv.
- `THIRD-PARTY-NOTICES` для всех bundled-компонентов пока не собран.

### Воспроизводимая проверка комплекта (TIM-176)

После распаковки Linux DEB или macOS ZIP штатный
`Check-Desktop-Release.sh` проверяет документированное содержимое комплекта
перед запуском приложения или установленного worker. Отдельная проверка не
запускает бинарники из пакета и не требует сборки:

```bash
python3 scripts/Check-Desktop-Runtime-Sources.py linux <распакованный-DEB>
python3 scripts/Check-Desktop-Runtime-Sources.py macos <распакованный-ZIP>
```

- Linux: проверка требует непустой `libmpv-LICENSE.LGPL` и сверяет SHA-256
  исходного архива libmpv с `build-info.json`. Она не делает выводов о версии
  или флагах установленного FFmpeg. Системные зависимости Ubuntu 24.04
  и Debian 13 проверяются отдельно по `Depends` и пакетам соответствующей
  системы; зафиксированные выше флаги Ubuntu не переносятся на Debian 13.
- macOS: проверка требует оба лицензионных файла и сверяет оба архива с
  `build-info.json` и `ffmpeg-source.json`. В сохранённой команде сборки
  проверяются `--disable-gpl --disable-nonfree --disable-version3` без
  противоречащих флагов включения. Это проверка сохранённых параметров, не
  новая аттестация бинарников.
- Windows: [проверка дистрибутива Beta](../integrations/release-updates.md#повторная-сборка-и-проверка)
  сверяет ZIP, setup, хеш DLL, четыре архива исходников и байты семи
  upstream-текстов с исходными архивами. После изолированной установки
  `verify-dist --installed` сверяет весь payload setup с ZIP.
  `build-info.json` содержит версию
  и наблюдавшиеся флаги соседнего артефакта FFmpeg и указывает его URL и
  хеш. Для повтора измерения на согласованном стенде сверяют хеш этого
  артефакта и сохраняют вывод `ffmpeg.exe -version`.

На синтетических распакованных деревьях проверены оба формата, изменённый
SHA-256, отсутствующие и нулевые файлы, символьная ссылка вместо уведомления,
невалидные манифесты и конфликтующие флаги. Для предварительного Windows
пакета `17897b35c6c9e2ee7f572d11c47bcd6bc26e70a9` сверены восемь сумм,
включая четыре исходных архива, и семь upstream-текстов. В самой DLL
найдена версия `N-129133-g1328c5613`. Реальные Linux DEB и macOS ZIP
из [CI PR #156](https://github.com/starsinc1708/mediadeka/actions/runs/49476131847)
на `f4e4ce660a10e9a5043aefd27a7d18ac42f6b49c` прошли проверку источников
и хешей. В закреплённом соседнем Windows EXE та же строка версии и флаги
проверены чтением встроенной конфигурации. DEB содержит шесть зависимостей `libav*` и
`libsw*` в `Depends`, а ZIP macOS содержит FFmpeg 7.1.5 с сохранённой
командой сборки и исходным архивом. Повтор на итоговом RC2 остаётся
критерием TIM-176.

Эти проверки подтверждают наличие файлов и совпадение архивов с записанными
хешами, но не полноту уведомлений, соответствие исходников установленным
системным библиотекам или юридическую достаточность комплекта.

## Вопросы владельцу

1. `OWNER_REVIEW_REQUIRED`: достаточны ли перед публикацией Windows
   upstream-уведомления, четыре архива исходников и рецептов, app-local
   Visual C++ DLL и выбранный компилятор Inno Setup? Если нужен иной способ
   поставки, подтвердить состав и размещение файлов.
2. Какие условия применяются к Linux DEB, который динамически зависит от
   GPL-включённого FFmpeg Ubuntu, и что указывать в release notes?
3. Допустимо ли использование Aubio, Essentia, MusiCNN/MTG, `bliss-audio` и
   `rubberband` в продукте, и на каких условиях?
4. Каков подтверждённый статус кода Sonora и `ytmusic-rs` в
   `app2/src/integrations`?
5. Нужен ли отдельный `THIRD-PARTY-NOTICES` и кто утверждает его состав?

Несрочные вопросы фиксируются в Linear Backlog и при необходимости в
[USER-ACTIONS](../USER-ACTIONS.md) без дубликатов.

## Источники upstream

Ссылки приведены для проверки владельцем; они не подтверждают лицензию:

- FFmpeg: https://ffmpeg.org/legal.html · https://ffmpeg.org/releases/
- mpv: https://github.com/mpv-player/mpv/blob/v0.40.0/README.md
- Aubio: https://aubio.org/ · https://github.com/aubio/aubio/blob/master/COPYING
- Essentia: https://github.com/MTG/essentia/blob/master/COPYING.txt ·
  https://essentia.upf.edu/licensing_information.html
- MTG models: https://github.com/MTG/essentia-models/blob/master/LICENSE ·
  https://essentia.upf.edu/models/
- ONNX Runtime: https://github.com/microsoft/onnxruntime/blob/main/LICENSE
- Madok.Media: https://github.com/dok2d/Madok.Media
- Ubuntu FFmpeg: https://sources.debian.org/src/ffmpeg/ ·
  https://packages.ubuntu.com/noble/libavcodec-dev
- Permissive models: https://github.com/qiuqiangkong/audioset_tagging_cnn ·
  https://www.tensorflow.org/hub/tutorials/yamnet

## Проверки

- `sources` и `depends_on` сверены с деревом.
- `cargo xtask quality --docs` проверяет граф документов.
