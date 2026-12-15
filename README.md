# Mediadeka

Mediadeka — музыкальный плеер для Windows x64, Linux x64 и macOS Apple Silicon. Слушайте музыку с компьютера, домашнего сервера Jellyfin и подключённых сервисов через общую медиатеку, поиск и очередь.

[Выпуски](https://github.com/starsinc1708/mediadeka/releases) · [Roadmap](ROADMAP.md) · [Как внести вклад](#как-внести-вклад)

![Главная страница Mediadeka с подборками, навигацией и плеером Fluid Glass](assets/mediadeka-home.webp)

Главная страница в гостевом режиме с общедоступными подборками YouTube Music.

## Возможности

- В боковом меню Editorial Glass откройте «Перенос», выберите Spotify и Яндекс Музыку, направление и коллекции. Проверьте спорные совпадения перед записью. Автосинхронизация лайков включается отдельно и только добавляет записи.
- В Spotify можно создать закрытый плейлист, добавить выбранные треки из общего меню и изменить порядок, обложку и доступ на странице плейлиста.
- В настройках звука задайте порядок источников и число следующих треков для подготовки (от нуля до двух).

- Локальные файлы и подключения Spotify, YouTube Music, Яндекс Музыка, SoundCloud и Jellyfin. Доступность поиска и воспроизведения зависит от источника.
- Общая очередь, плейлисты, история и избранное. Гостевой режим позволяет открыть локальную музыку без входа в сервис.
- Единые страницы артистов и релизов объединяют подтверждённые данные площадок. У релиза один треклист, а плеер выбирает звук по доступному качеству.
- Синхронные тексты с подсветкой слов, когда доступна пословная разметка. Нажатие на строку переводит плеер к этой части песни.
- Интерфейс Fluid Glass, полноэкранный плеер, клавиатурное управление, повышенный контраст и уменьшенное движение.

## Как запустить

Выберите пакет и файл контрольных сумм на [странице выпусков](https://github.com/starsinc1708/mediadeka/releases).
[Что изменилось в кандидате 0.4.0 Beta и в 0.3.2 Preview](CHANGELOG.md) · [Известные ограничения](KNOWN-LIMITATIONS.md).

- **Windows 11 x64.** Для Windows Preview ориентир — 25H2 (сборка 26200); более ранние сборки не подтверждены. Сверьте SHA-256, распакуйте ZIP целиком и запустите `mediadeka.exe` из распакованной папки. Для встроенного входа в SoundCloud нужен Microsoft Edge WebView2 Runtime.
- **Windows 11 x64, 0.4.0 Beta.** На Windows 11 25H2 (сборка 26200) или новее сверьте SHA-256 setup и запустите его. Пункт «Mediadeka Beta» появится в меню «Пуск». Setup помещает библиотеки Visual C++ и торрент-воркер рядом с приложением. Перед первым запуском с существующим профилем закройте Preview и сохраните копию профиля. [Установка и откат](v2-docs/integrations/release-updates.md#установщик-040-beta-для-windows-x64).
- **Ubuntu 24.04 x64.** Установите скачанный DEB командой `sudo apt install ./Mediadeka-*-linux-x64.deb` и откройте Mediadeka из меню программ. APT установит системные зависимости.
- **macOS 15 Apple Silicon.** Распакуйте ZIP, перенесите `Mediadeka.app` в «Программы» и откройте. Библиотеки для воспроизведения находятся внутри приложения.

Для Windows существуют два вида ZIP:

- **ZIP с комплектным торрент-воркером** (`*-paired-validation.zip`): обе DLL Visual C++ (`vcruntime140.dll` и `vcruntime140_1.dll`) уже находятся рядом с EXE. Не переносите EXE отдельно. Отдельная установка Visual C++ Runtime для этого пакета не предусмотрена; запуск на чистой Windows 11 без установленного пакета ещё не подтверждён.
- **Обычный ZIP**, в том числе `v0.2.1-preview`: обе DLL в архив не входят. Перед первым запуском установите [Microsoft Visual C++ Redistributable v14 x64](https://aka.ms/vc14/vc_redist.x64.exe) с сайта Microsoft или обновите уже установленный пакет. Не скачивайте DLL по отдельности.

В 0.4.0 Beta сразу открывается общая медиатека. Чтобы добавить музыку с компьютера, откройте «Настройки → Медиатека» и выберите папку с файлами. В 0.3.2 Preview сначала выберите «Гостевой вход». Для Spotify установите и сопрягите Soloist из настроек Mediadeka. [Настройка Spotify Soloist](docs/DESKTOP-AUDIO.md#установка-spotify-soloist)

Тестовый пакет macOS имеет подпись ad hoc. Если Gatekeeper попросит подтвердить первый запуск, сначала сверьте хеш ZIP, затем используйте разрешение для конкретного приложения в «Конфиденциальность и безопасность». [Инструкция Apple](https://support.apple.com/en-us/102445)

## Сборка на Windows

Mediadeka написана на Rust с GPUI. Для сборки понадобятся Git, PowerShell 7, Rust `1.100.0` с целью `x86_64-pc-windows-msvc`, Visual Studio Build Tools с компонентами C++ и Windows SDK.

```powershell
rustup toolchain install 1.100.0 --profile minimal --component rustfmt --component clippy
rustup target add --toolchain 1.100.0 x86_64-pc-windows-msvc
rustup override set 1.100.0
Push-Location app2
cargo build --locked
Pop-Location
```

Для воспроизведения в debug-сборке скачайте тот же libmpv в папку с EXE. Запустите команду из корня репозитория.

```powershell
pwsh -File scripts/Get-Libmpv.ps1 -OutputDirectory app2/target/debug
```

Профиль по умолчанию хранится в `%LOCALAPPDATA%/Mediadeka/app2/`. Для проверки на новом профиле задайте `MEDIADEKA_PROFILE_DIR` в текущем процессе.

## Сборка на Linux x64 и macOS Apple Silicon

Для обеих платформ установите Git и [rustup](https://rustup.rs/). Склонируйте репозиторий и выберите версию Rust.

```sh
git clone https://github.com/starsinc1708/mediadeka.git
cd mediadeka
rustup toolchain install 1.100.0 --profile minimal
export RUSTUP_TOOLCHAIN=1.100.0
```

### Ubuntu 24.04 x64

```sh
test "$(uname -m)" = x86_64
test "$(rustc --print host-tuple)" = x86_64-unknown-linux-gnu
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential curl file perl python3 ca-certificates pkg-config \
  libfontconfig-dev libxkbcommon-x11-dev libgtk-3-dev libwebkit2gtk-4.1-dev \
  meson ninja-build dpkg-dev libass-dev libplacebo-dev \
  libavcodec-dev libavfilter-dev libavformat-dev libavutil-dev \
  libswresample-dev libswscale-dev libasound2-dev libpipewire-0.3-dev libpulse-dev
bash scripts/Build-Libmpv.sh dist/runtime-linux-x64
bash scripts/Build-Desktop-Release.sh dist/runtime-linux-x64 dist
sudo apt install ./dist/Mediadeka-*-preview-linux-x64.deb
mediadeka
```

В штатном libmpv Ubuntu 24.04 доступен клиентский API 2.2. Скрипт собирает libmpv 0.40.0 с API 2.5 и включает его в DEB. APT устанавливает системные зависимости пакета.

### macOS 15 и новее, Apple Silicon

Установите полный Xcode и [Homebrew для Apple Silicon](https://brew.sh/). Выполните команды в нативном терминале arm64. При первом запуске Xcode может потребоваться `sudo xcodebuild -runFirstLaunch`.

```sh
test "$(uname -m)" = arm64
test "$(rustc --print host-tuple)" = aarch64-apple-darwin
sudo xcode-select --switch /Applications/Xcode.app/Contents/Developer
xcodebuild -version
xcrun --sdk macosx metal --version || xcodebuild -downloadComponent MetalToolchain
xcrun --sdk macosx --find metallib
brew install python meson ninja pkgconf libass libplacebo
bash scripts/Build-Libmpv.sh dist/runtime-macos-arm64
bash scripts/Build-Desktop-Release.sh dist/runtime-macos-arm64 dist
mkdir -p dist/macos-app
ditto -x -k dist/Mediadeka-*-preview-macos-arm64.zip dist/macos-app
open dist/macos-app/Mediadeka.app
```

ZIP содержит `Mediadeka.app` с собственным libmpv и зависимыми библиотеками. Homebrew и Xcode нужны для сборки. Готовое приложение можно перенести в «Программы».

### Локальный запуск без упаковки

После сборки libmpv команды запускаются из корня репозитория. Пример для Linux. На macOS задайте `runtime="$PWD/dist/runtime-macos-arm64/libmpv.2.dylib"`.

```sh
runtime="$PWD/dist/runtime-linux-x64/libmpv.so.2"
cd app2
cargo +1.100.0 build --locked --bin mediadeka
MEDIADEKA_PROFILE_DIR="$(mktemp -d)" cargo +1.100.0 test --locked --features capture --lib
MEDIADEKA_LIBMPV_PATH="$runtime" MEDIADEKA_PROFILE_DIR="$(mktemp -d)" ./target/debug/mediadeka
```

Обычный профиль Linux хранится в `$XDG_DATA_HOME/Mediadeka/app2/` или `~/.local/share/Mediadeka/app2/` при пустом, незаданном либо относительном `XDG_DATA_HOME`. На macOS профиль хранится в `~/Library/Application Support/Mediadeka/app2/`.

## Пакет сборки

```powershell
pwsh -File scripts/Build-Release.ps1
```

Скрипт компилирует оптимизированную сборку с `--locked`, скачивает закреплённую сборку libmpv и проверяет её SHA-256. В `dist/` появляются ZIP с `mediadeka.exe` и `libmpv-2.dll` и файл `SHA256SUMS.txt`. Файл `build-info.json` внутри ZIP указывает исходный коммит, версию Rust, хеши EXE и DLL и источник libmpv.

Команда выше создаёт обычный ZIP без комплектного воркера и DLL Visual C++. Парный Windows Preview собирается отдельно с `-WithTorrentWorker`; хеши его DLL записываются в `build-info.json` в поле `bundled_runtime_sha256`. [Режимы сборки и проверка состава архива](v2-docs/quality/ci-wave.md).

Для Linux и macOS готовые пакеты, команды и системные зависимости перечислены в разделе сборки выше. На каждой платформе CI проверяет её нативный пакет. [Нативный CI](.github/workflows/linux-macos.yml)

## Как внести вклад

Опишите сценарий в GitHub Issues или приложите его к pull request. Команды проверки запускаются из `app2/`.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --features capture --all-targets -- -D warnings
cargo test --locked --features capture --lib
```
