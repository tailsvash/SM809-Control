# SM809 Control

<img src="assets/icon.png" width="128" height="128" alt="SM809 Control icon: an armored mouse with a gold halo and a red saw-blade sword.">

Open-source control app for the **SOLAKAKA SM809 Pro** mouse. It replaces the online web driver with a small offline desktop app. Windows today, Linux next.

![Status page](docs/screenshots/status.png)

## Features (v0.1.0)

- **Status**: connection, battery, current DPI stage, polling rate, lighting mode and sensor, read live from the mouse.
- **DPI**: 1 to 8 stages, the DPI of each stage (100 to 24000 in steps of 100) and each stage's color.
- **Lighting**: all 9 effects (off, stars twinkle, colorful streaming, seven-color stretch, seven-color flashing, colorful breath, explosion flash, colorful coverage, solid color with a color picker).
- **Buttons**: remap all 18 buttons to mouse actions, DPI keys, media keys, shortcuts or any keyboard key with Ctrl/Shift/Alt/Win.
- **Profiles**: save, load, import and export whole setups as `.json` files you can share.
- **Factory Reset**: puts the factory lighting, DPI, colors and button map back.
- **Custom background**: any PNG, JPG or WEBP, or an **animated GIF** (it plays), with a darken slider so text stays readable.
- One portable `.exe`. No installer, no admin rights, no account, no internet.

| DPI | Lighting | Buttons | Settings |
|---|---|---|---|
| ![](docs/screenshots/dpi.png) | ![](docs/screenshots/lighting.png) | ![](docs/screenshots/buttons.png) | ![](docs/screenshots/settings.png) |

## Download and run (Windows)

1. Download `SM809-Control.exe` from the [Releases](../../releases) page.
2. Plug in the SM809's 2.4G dongle and switch the mouse to 2.4G.
3. Double-click the exe.

**SmartScreen:** the app isn't code-signed, so Windows may show "Windows protected your PC" the first time. Click **More info**, then **Run anyway**. This is normal for unsigned apps and has nothing to do with anti-cheat.

## Linux

A Linux build is included in this source tree. It needs a one-time permission rule so a normal user can talk to the mouse (no root needed to run the app):

1. Copy [`packaging/70-sm809.rules`](packaging/70-sm809.rules) to `/etc/udev/rules.d/` and reload udev (this part needs your password once):

   ```sh
   sudo cp packaging/70-sm809.rules /etc/udev/rules.d/ && sudo udevadm control --reload-rules && sudo udevadm trigger
   ```

2. Unplug the 2.4G dongle and plug it back in, then start SM809 Control.

The rule covers only the SM809 Pro dongle (`04F3:809F`). Settings are stored in `~/.config/SM809 Control`.

## Safety

- **Configure, then close.** No background service, no tray icon, no driver. Settings are stored on the mouse itself, so the app doesn't need to be open while you play.
- **Talks only to the SM809 Pro 2.4G dongle (USB `04F3:809F`).** Every other device is ignored.
- Never reads or touches games, game files or other programs. **Never writes firmware.**
- Refuses to apply settings while Easy Anti-Cheat, BattlEye, League of Legends or VALORANT is running.
- **No rapid-fire / auto-fire** actions are offered, and profiles that contain them are rejected.
- Left click can't be remapped. Right and middle click are locked until you unlock them, and the app asks you to plug in a backup mouse first.

## Good to know

- The mouse can't report its DPI values, colors or button map back, so the app keeps its own copy of everything it writes (`%APPDATA%\SM809 Control` on Windows, `~/.config/SM809 Control` on Linux). Until you change something, it assumes factory settings.
- Each Apply rewrites a whole group: all DPI stages, all 8 stage colors, or all 18 buttons.
- Read-only health check: `SM809-Control.exe --check result.txt` reads the mouse status and writes it to the file. It never changes a setting.

## Roadmap

- Linux (Nobara / Fedora) build with a udev rule limited to the SM809's IDs
- Wired (`04F3:809E`) and Bluetooth modes
- Polling rate, sleep timer and sensor options (each tested on a real mouse first)
- On-mouse macros (no rapid-fire)
- Optional desktop scripts. On Windows they will stay off while Riot Vanguard is installed, on purpose.

## Building from source

Requires Rust (stable).

```sh
cargo test
cargo build --release                      # Linux (needs libudev-dev)
# Windows exe cross-compiled from Linux:
rustup target add x86_64-pc-windows-gnu    # plus the mingw-w64 gcc toolchain
cargo build --release --target x86_64-pc-windows-gnu
```

Code layout: `src/proto.rs` (command format), `src/device.rs` (USB HID access), `src/app.rs` (window), `src/bg.rs` (background pictures and GIFs), `src/store.rs` (saved settings and profiles), `src/guard.rs` (game / anti-cheat check).

The command format was worked out from scratch by watching the official web driver and testing on a real SM809 Pro. No code from other projects is included.

## Disclaimer

Not affiliated with SOLAKAKA. Use at your own risk; Factory Reset or the official web driver can always put the mouse back to factory settings.

## License

MIT, see [LICENSE](LICENSE).
