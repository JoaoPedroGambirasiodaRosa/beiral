# <img src="src-tauri/icons/64x64.png" width="32" align="top" alt=""> Beiral

A dynamic island for Windows, built in Rust. A drawer at the top of your screen that opens when you hover it. [Português](README.md)

**[Download the latest version](https://github.com/JoaoPedroGambirasiodaRosa/beiral/releases/latest)** · 64-bit Windows 11 · English and Portuguese

| ![Home](docs/imagens/en/inicio-midia.png) | ![Tray](docs/imagens/en/prateleira.png) |
|---|---|
| ![System](docs/imagens/en/sistema-audio.png) | ![Settings](docs/imagens/en/config.png) |

## What's in it

- **Home**: media with volume for the app that is playing, clock, timer and stopwatch
- **Tray**: holds files to drag out later; screenshots and downloads are added automatically
- **Notes** and tasks
- **Calendar**: Google Calendar or Outlook, through an ICS link
- **System**: audio output, microphone, network, battery, Bluetooth peripherals, camera and microphone in use
- **Claude Code** (optional): [permission requests on the island](docs/CLAUDE-CODE.md)

Any module can be turned off in the settings. The island hides when something is in full screen.

## Install

Download `setup.exe` and run it; no administrator rights needed. It is not code-signed, so Windows may warn you: click **More info**, then **Run anyway**. Use the `.sha256` file to check the download.

## Privacy

No account and no telemetry. Data stays in `%LOCALAPPDATA%\io.github.joaopedrogambirasiodarosa.beiral`. The app only goes online to download your calendar, if you connect one, and to check for a new version once a day (you can turn that off).

Screenshots that exist only in the clipboard become a temporary PNG, deleted within 1 hour. To avoid that, turn off **Save screenshots to tray**.

## Build

With [Rust](https://rustup.rs), the MSVC Build Tools and Node.js, inside `src-tauri`: `cargo run --release` for the app, or `npx @tauri-apps/cli@2.13.1 build` for the installer. The code and comments are in Portuguese.

## License

[MIT](LICENSE) · [third-party libraries](LICENCAS-DE-TERCEIROS.txt)
