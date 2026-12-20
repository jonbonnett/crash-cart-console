# Crash Cart Console

A Mac app and a portable Windows app for USB crash cart adapters (USB id `152a:8460`) and the
Openterface KVM-Go. Plug the adapter into a server's video and USB ports and into your
computer, and the server's screen appears in a window. Your keyboard and mouse then control the server. No monitor or keyboard
cart needed.

![One-Tap Key menu](docs/screenshots/one-tap-key.png)

## Features

- **Fast video.** Only the parts of the screen that change are redrawn, and the window redraws
  as soon as new video arrives.
- **Keyboard and mouse.** Click the picture to type on the server. On a Mac, ⌘ is sent as the
  Windows key, and left Control-Option-Shift lets go of the keyboard and mouse. On Windows,
  every key goes to the server (the Windows key and Alt+Tab included), and Ctrl+Alt+Shift
  lets go. Absolute and relative mouse modes are available.
- **One-Tap Key.** Keeps tapping F1, F2, F11, F12, Del and other keys while the server
  starts, to reach its setup or boot menu.
- **Type Text on Server.** Paste a password or command, and the app types it.
- **Copy Text from Screen.** Drag across part of the server's screen (or click to take all of
  it), and the text there is read and copied to the clipboard: error codes, IP addresses,
  serial numbers, a kernel panic. Check or correct it, then paste it anywhere, or type it back
  on the server. It uses the computer's own text recognition (Apple's Vision framework on a
  Mac, Windows OCR on Windows), so it works offline with nothing to install. On Windows it
  needs a language with "Optical character recognition" (most Windows installs have one).
  ([screenshot](docs/screenshots/text-from-screen.png))
- **On-screen keyboard** with the usual shortcuts (Ctrl-Alt-Del, Win+R, Alt-Tab and more).
- **Picture controls.** Sharpness, auto-adjust, position (remembered for each screen size),
  noise filter, and sharp 1:1 pixels at 100%.
- **Openterface KVM-Go support.** The KVM-Go (and the older Openterface Mini-KVM) works too,
  with no support files or drivers: see below.
- **A Mac app** that follows Apple's [Human Interface Guidelines for macOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-macos):
  a full menu bar, Settings (⌘,), the system font and colours, and light and dark mode.
- **A Windows app** that follows Microsoft's Fluent 2 design and [Windows app controls](https://learn.microsoft.com/en-us/windows/apps/develop/ui/controls/)
  guidance: a command bar with a "See more" menu, Windows 11-style Settings (Ctrl+,), Segoe UI
  Variable and Fluent icons, your accent colour, light and dark themes, and F11 for full screen.
  It's one portable `.exe`: nothing to install.

| Settings (dark) | Settings (light) | On-screen keyboard |
|---|---|---|
| ![](docs/screenshots/settings-dark.png) | ![](docs/screenshots/settings-light.png) | ![](docs/screenshots/keyboard.png) |

## Requirements

- macOS 11 or later (Apple silicon or Intel), or Windows 10 or 11 (x64).
- A USB crash cart adapter that shows up as `152a:8460`.
- The adapter's support files, which come with the vendor's own app and are **not included
  here**:
  - `usbip.fgz` (required: the adapter loads it each time it starts)
  - `cc.fc5` (optional: used to check the adapter's firmware)

  If the vendor's app is in `/Applications` (Mac) or Program Files (Windows), Crash Cart
  Console finds the files on its own. On Windows they can also sit next to the `.exe`.
  Otherwise, choose their folder in Settings → Advanced → Dongle files.
- **Windows only:** if StarTech's own Windows app is installed, Crash Cart Console uses its
  driver (Thesycon USBIO, renamed dccdrv) and both apps work with the adapter. Otherwise the
  adapter needs Windows' built-in WinUSB driver, once per PC. Select
  Settings → Advanced → Install driver, or do it by hand: in Device Manager, right-click the
  adapter ("Analog VGA with USB/PS2 Adapter" under "Digital Crash Carts" while the vendor's
  driver is on it; hardware ID `VID_152A&PID_8460`) → Update driver → Browse my
  computer → Let me pick → Have Disk → `C:\Windows\INF\winusb.inf` → WinUsb Device. [Zadig](https://zadig.akeo.ie) also
  works (Options → List All Devices, `152A 8460`, WinUSB, Replace Driver). The vendor's own
  Windows app may not work with the adapter afterwards. Full steps are in
  `packaging/windows/README.txt`.

### Openterface KVM-Go

The [Openterface KVM-Go](https://github.com/TechxArtisanStudio) is a different kind of
adapter: HDMI (or DP or VGA, by model) in, and two standard USB devices out, a video capture
chip (`345f:2132`, or `345f:2109` on some models) that your computer sees as a camera and a keyboard-and-mouse chip
(`1a86:fe0c`) that it sees as a serial port. Crash Cart Console finds it on its own; nothing
needs installing.

- **Mac:** the first time, macOS asks whether Crash Cart Console may use the camera. Allow it:
  that's how a Mac app reads the KVM-Go's picture. (Changed your mind? System Settings →
  Privacy & Security → Camera.) A rebuilt, ad-hoc-signed app can be asked again.
- **Windows:** Windows has the drivers for both parts built in.
- **USB drive:** the KVM-Go's microSD card appears as a USB drive on one side at a time.
  Switch it with "This Mac | Server" in the toolbar on a Mac, or "This PC | Server" on
  Windows (also in the More menu). Eject it before moving it away from this computer.
- The picture is digital, so the Picture settings (sharpness, position, noise) and the
  dongle's files and firmware don't apply and are hidden. The picture comes in at the largest
  capture size up to 1920 × 1600 (normally 1920 × 1080), scaled by the KVM-Go from whatever the
  server sends.
- The older Openterface Mini-KVM (`534d:2109` or `345f:2130`, with a CH340 serial chip) uses
  the same keyboard-and-mouse protocol and should work the same way.

## Building

You need [Rust](https://rustup.rs). Then run:

```sh
bash packaging/macos/build-mac.sh
```

The script builds a universal app plus a disk image and a zip in `dist/mac/`. Open the `.dmg`
and drag **Crash Cart Console** into Applications. The app isn't signed with an Apple
developer ID, so the first time you open it, right-click the app in Applications and choose
**Open**.

For a quick development run, use `cargo run`. To see the Windows look on a Mac, use
`cargo run --features fluent-preview`.

### Windows

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools it asks for. Then
run, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -File packaging\windows\build-windows.ps1
```

The script builds `Crash Cart Console.exe` and a zip in `dist\windows\`. The `.exe` is the
whole app, with its icon and the C runtime built in, so it runs from anywhere, a USB stick
included. It isn't signed, so the first time you open it, Windows SmartScreen may stop it:
select **More info**, then **Run anyway**. Settings are kept next to the `.exe` when that
folder can be written to, otherwise in `%APPDATA%\Crash Cart Console`.

### Building on GitHub

`.github/workflows/package.yml` builds the Mac zip and the Windows zip when you push a tag
such as `v2.0.0`, or when you click "Run workflow" on the Actions tab. The zips appear under
the run's **Artifacts**.

## Project layout

| Path | What it is |
|---|---|
| `src/main.rs` | Starts the app and handles the command-line options |
| `src/console.rs` | The main window: video, keyboard and mouse, the connection logic |
| `src/commands.rs` | What each command does, the window title, saved choices (shared) |
| `src/chrome.rs` | Mac: toolbar, Settings window, keyboard viewer, alerts, empty state |
| `src/theme.rs` | Mac: colours, fonts and control styles (Apple's guidelines) |
| `src/macmenu.rs` | Mac: the menu bar |
| `src/fluent/chrome.rs` | Windows: command bar and menu, flyouts, Settings, dialog, empty state |
| `src/fluent/theme.rs` | Windows: Fluent 2 colours, type, spacing, shapes, icons |
| `src/winkeys.rs` | Windows: sends every key (Windows key, Alt+Tab…) to the server |
| `src/native.rs` | What the app asks the system for: SF Symbols, alerts, accent colour, folder picker (Mac); accent colour, folder picker, Pictures folder (Windows) |
| `src/platform.rs` | Words that differ between Mac and Windows |
| `src/proto.rs` | The adapter's protocol and the video tile decoder |
| `src/usbdev.rs` | The USB connection (commands, replies and video stream) |
| `src/openterface.rs` | Openterface KVM-Go: finds it, and turns the app's key and mouse messages into its serial protocol |
| `src/capture/` | Openterface KVM-Go: its picture through the system's camera support (AVFoundation on a Mac, Media Foundation on Windows) |
| `src/usbio.rs` | Windows: the USB connection through StarTech's own driver (Thesycon USBIO) |
| `src/windriver.rs` | Windows: the Install driver button (puts WinUSB on the adapter) |
| `src/files.rs` | Support-file lookup and saved preferences |
| `packaging/macos/` | Mac build script and app icon (`AppIcon.icon` is the Liquid Glass icon, built when Xcode 26 is installed) |
| `packaging/windows/` | Windows build script, icon, manifest and read-me |
| `build.rs` | Puts the icon, version and manifest into the Windows `.exe` |
| `docs/PROTOCOL.md` | Notes on how the adapter talks over USB |

Run the tests with `cargo test`.

## Platform code

There's one `main` branch for both systems. Shared code (protocol, video, USB, commands)
stays shared; what differs is behind `#[cfg(windows)]` or `#[cfg(target_os = "macos")]`, and
each system has its own chrome and theme. Make changes on short-lived branches and merge them
by pull request, so a fix lands for both systems at once.

## Notes

This project isn't affiliated with or endorsed by the adapter's manufacturer, or by
Openterface / TechxArtisan. Its KVM-Go support is written from WCH's published CH9329 serial
protocol, not from Openterface's own (AGPL) apps. It was written
for interoperability with hardware the author owns. Don't redistribute the vendor's support
files unless you're allowed to. The Windows app's icons are from Microsoft's
[Fluent System Icons](https://github.com/microsoft/fluentui-system-icons) (MIT licence).
