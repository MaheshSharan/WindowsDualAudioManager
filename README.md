![Windows Dual Audio Manager Banner](assets/banner.jpg)

# Windows Dual Audio Manager

Play your PC's audio on several devices at once: speakers, headphones, HDMI, Bluetooth.

## Use

1. Open the app. The top of the window shows the Windows default output.
2. Switch on the other devices you want to hear.
3. If one plays ahead of the rest, raise its delay.

Closing the window keeps audio playing. To quit, right-click the tray icon.

## Install

Download the installer from the [releases page](https://github.com/MaheshSharan/WindowsDualAudioManager/releases). It is not code signed, so Windows may warn before running it.

## Bluetooth delay

Bluetooth plays later than wired devices, and the app cannot delay the Windows default device. Set the Bluetooth device as default, then add delay to the wired ones.

## Build

Needs Windows 10 or 11, [Rust](https://rustup.rs), Microsoft C++ Build Tools and WebView2.

```powershell
cargo build --release --manifest-path app\Cargo.toml
```

The app is written to `app\target\release\audiodual-app.exe`. Its log is in `%APPDATA%\io.github.maheshsharan.audiodual\app.log`.

## Develop

`engine` holds audio capture and routing, `app` the window and tray.

```powershell
cargo test --manifest-path engine\Cargo.toml
```

```powershell
cargo test --manifest-path app\Cargo.toml
```

To print buffer levels and dropouts, run the engine's command line:

```powershell
cargo run --release --manifest-path engine\Cargo.toml -- list
```

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md). MIT, see [LICENSE.md](LICENSE.md).

## Releasing

Set the version in `app/tauri.conf.json` and both `Cargo.toml` files, including the `audiodual` dependency in `app/Cargo.toml`. Run `cargo check` for `engine` and `app` to update both lock files, commit, then push a `v<version>` tag. The workflow builds the installer and creates a draft release to review and publish. Notes come from the matching `CHANGELOG.md` section, or from the commit messages if there is none.
