# Crash Cart Console

A Mac app for USB crash cart adapters (USB id `152a:8460`). Plug the adapter into a server's
VGA and USB ports and into your Mac, and the server's screen appears in a window. Your
keyboard and mouse then control the server. No monitor or keyboard cart needed.

![One-Tap Key menu](docs/screenshots/one-tap-key.png)

## Features

- **Fast video.** Only the parts of the screen that change are redrawn, and the window redraws
  as soon as new video arrives.
- **Keyboard and mouse.** Click the picture to type on the server. ⌘ is sent as the Windows
  key, and left Control-Option-Shift lets go of the keyboard and mouse. Absolute and relative
  mouse modes are available.
- **One-Tap Key.** Keeps tapping F1, F2, F11, F12, Del and other keys while the server
  starts, to reach its setup or boot menu.
- **Type Text on Server.** Paste a password or command, and the app types it.
- **On-screen keyboard** with the usual shortcuts (Ctrl-Alt-Del, Win+R, Alt-Tab and more).
- **Picture controls.** Sharpness, auto-adjust, position (remembered for each screen size),
  noise filter, and sharp 1:1 pixels at 100%.
- **A Mac app** that follows Apple's Human Interface Guidelines: a full menu bar, Settings
  (⌘,), the system font and colours, and light and dark mode.

| Settings (dark) | Settings (light) | On-screen keyboard |
|---|---|---|
| ![](docs/screenshots/settings-dark.png) | ![](docs/screenshots/settings-light.png) | ![](docs/screenshots/keyboard.png) |

## Requirements

- macOS 11 or later, Apple silicon or Intel.
- A USB crash cart adapter that shows up as `152a:8460`.
- The adapter's support files, which come with the vendor's own app and are **not included
  here**:
  - `usbip.fgz` (required: the adapter loads it each time it starts)
  - `cc.fc5` (optional: used to check the adapter's firmware)

  If the vendor's app is in `/Applications`, Crash Cart Console finds the files on its own.
  Otherwise, choose their folder in Settings → Advanced → Dongle files.

## Building

You need [Rust](https://rustup.rs). Then run:

```sh
bash packaging/macos/build-mac.sh
```

The script builds a universal app plus a disk image and a zip in `dist/mac/`. Open the `.dmg`
and drag **Crash Cart Console** into Applications. The app isn't signed with an Apple
developer ID, so the first time you open it, right-click the app in Applications and choose
**Open**.

For a quick development run, use `cargo run`.

### Building on GitHub

`.github/workflows/package.yml` builds the Mac zip when you push a tag such as `v2.0.0`, or
when you click "Run workflow" on the Actions tab. The zip appears under the run's
**Artifacts**.

## Project layout

| Path | What it is |
|---|---|
| `src/main.rs` | Starts the app and handles the command-line options |
| `src/console.rs` | The main window: video, keyboard and mouse, the connection logic |
| `src/chrome.rs` | Toolbar, Settings window, keyboard viewer, alerts, empty state |
| `src/macmenu.rs` | The Mac menu bar |
| `src/theme.rs` | Colours, fonts and control styles |
| `src/native.rs` | What the app asks macOS for directly: SF Symbols, alerts, the folder picker, accent colour |
| `src/proto.rs` | The adapter's protocol and the video tile decoder |
| `src/usbdev.rs` | The USB connection (commands, replies and video stream) |
| `src/files.rs` | Support-file lookup and saved preferences |
| `packaging/macos/` | Build script and app icon (`AppIcon.icon` is the Liquid Glass icon, built when Xcode 26 is installed) |
| `docs/PROTOCOL.md` | Notes on how the adapter talks over USB |

Run the tests with `cargo test`.

## Notes

This project isn't affiliated with or endorsed by the adapter's manufacturer. It was written
for interoperability with hardware the author owns. Don't redistribute the vendor's support
files unless you're allowed to.
