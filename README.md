# Mediadeka

Mediadeka — музыкальный плеер для Windows x64, Linux x64 и macOS Apple Silicon. Слушайте музыку с компьютера, домашнего сервера Jellyfin и подключённых сервисов через общую медиатеку, поиск и очередь.

[Выпуски](https://github.com/starsinc1708/mediadeka/releases) · [Roadmap](ROADMAP.md) · [Как внести вклад](#как-внести-вклад)

![Главная страница Mediadeka с подборками, навигацией и плеером Fluid Glass](assets/mediadeka-home.webp)

Главная страница в гостевом режиме с общедоступными подборками YouTube Music.

## Возможности

- Локальные файлы и подключения Spotify, YouTube Music, Яндекс Музыка, SoundCloud и Jellyfin. Доступность поиска и воспроизведения зависит от источника.
- Общая очередь, плейлисты, история и избранное. Гостевой режим позволяет открыть локальную музыку без входа в сервис.
- Единые страницы артистов и релизов объединяют подтверждённые данные площадок. У релиза один треклист, а плеер выбирает звук по доступному качеству.
- Синхронные тексты с подсветкой слов, когда доступна пословная разметка. Нажатие на строку переводит плеер к этой части песни.
- Интерфейс Fluid Glass, полноэкранный плеер, клавиатурное управление, повышенный контраст и уменьшенное движение.

## Как запустить

Выберите пакет и файл контрольных сумм на [странице выпусков](https://github.com/starsinc1708/mediadeka/releases).

- **Windows x64.** Распакуйте ZIP целиком и запустите `mediadeka.exe`. Для встроенного входа в SoundCloud нужен Microsoft Edge WebView2 Runtime.
- **Ubuntu 24.04 x64.** Установите скачанный DEB командой `sudo apt install ./Mediadeka-*-preview-linux-x64.deb` и откройте Mediadeka из меню программ. APT установит системные зависимости.
- **macOS 15 Apple Silicon.** Распакуйте ZIP, перенесите `Mediadeka.app` в «Программы» и откройте. Библиотеки для воспроизведения находятся внутри приложения.

Для локальной музыки выберите «Гостевой вход». Для Spotify установите и сопрягите Soloist из настроек Mediadeka. [Настройка Spotify Soloist](docs/DESKTOP-AUDIO.md#установка-spotify-soloist)

Тестовый пакет macOS имеет подпись ad hoc. Если Gatekeeper попросит подтвердить первый запуск, сначала сверьте хеш ZIP, затем используйте разрешение для конкретного приложения в «Конфиденциальность и безопасность». [Инструкция Apple](https://support.apple.com/en-us/102445)

## Сборка на Windows

Mediadeka написана на Rust с GPUI. Для сборки понадобятся Git, PowerShell 7, Rust `1.100.0` с целью `x86_64-pc-windows-msvc`, Visual Studio Build Tools с компонентами C++ и Windows SDK.

```powershell
rustup toolchain install 1.100.0 --profile minimal --component rustfmt --component clippy
rustup target add --toolchain 1.100.0 x86_64-pc-windows-msvc
rustup override set 1.100.0
Push-Location app2
cargo build --locked --features fluid-glass-default
Pop-Location
```

Для воспроизведения в debug-сборке скачайте тот же libmpv в папку с EXE. Запустите команду из корня репозитория.

```powershell
pwsh -File scripts/Get-Libmpv.ps1 -OutputDirectory app2/target/debug
```

Профиль по умолчанию хранится в `%LOCALAPPDATA%/Mediadeka/app2/`. Для проверки на новом профиле задайте `MEDIADEKA_PROFILE_DIR` в текущем процессе.

## Сборка на Linux x64 и macOS Apple Silicon

На Ubuntu 24.04 установите зависимости сборки GPUI для Wayland и X11.

```sh
sudo apt-get update
sudo apt-get install --no-install-recommends build-essential pkg-config libfontconfig-dev libxkbcommon-x11-dev
```

На macOS 15 выберите полный Xcode и проверьте компилятор Metal. Если Xcode сообщает об отсутствующем компоненте, установите его командой `xcodebuild -downloadComponent MetalToolchain`.

```sh
xcodebuild -version
xcrun --sdk macosx metal --version
```

Команды сборки и библиотечных тестов для обеих платформ.

```sh
rustup toolchain install 1.100.0 --profile minimal
cd app2
cargo +1.100.0 build --locked --bin mediadeka --features fluid-glass-default
MEDIADEKA_PROFILE_DIR="$(mktemp -d)" cargo +1.100.0 test --locked --features capture --lib
```

В графической сессии запустите `MEDIADEKA_PROFILE_DIR="$(mktemp -d)" ./target/debug/mediadeka` и выберите «Гостевой вход». Обычный профиль Linux хранится в `$XDG_DATA_HOME/Mediadeka/app2/` или `~/.local/share/Mediadeka/app2/` при пустом, незаданном либо относительном `XDG_DATA_HOME`. На macOS профиль хранится в `~/Library/Application Support/Mediadeka/app2/`.

Для звука в сборке из исходников нужен libmpv с клиентским API 2.3 или новее в ABI 2.x. В Ubuntu 24.04 штатная версия предоставляет API 2.2. Используйте `scripts/Build-Libmpv.sh`, чтобы собрать совместимую библиотеку, и задайте её абсолютный путь в `MEDIADEKA_LIBMPV_PATH` при локальной разработке.

## Пакет сборки

```powershell
pwsh -File scripts/Build-Release.ps1
```

Скрипт компилирует оптимизированную сборку с `--locked` и `fluid-glass-default`, скачивает закреплённую сборку libmpv и проверяет её SHA-256. В `dist/` появляются ZIP с `mediadeka.exe` и `libmpv-2.dll` и файл `SHA256SUMS.txt`. Файл `build-info.json` внутри ZIP указывает исходный коммит, версию Rust, хеши EXE и DLL и источник libmpv.

На Linux и macOS зависимости для сборки перечислены в [нативном CI](.github/workflows/linux-macos.yml). Для упаковки запустите из корня репозитория `bash scripts/Build-Libmpv.sh dist/runtime` и `bash scripts/Build-Desktop-Release.sh dist/runtime dist`.

## Как внести вклад

Опишите сценарий в GitHub Issues или приложите его к pull request. Команды проверки запускаются из `app2/`.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --features capture --all-targets -- -D warnings
cargo test --locked --features capture --lib
```
