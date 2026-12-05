# SM809 Control

<img src="assets/icon.png" width="128" height="128" alt="SM809 Control icon: an armored mouse with a gold halo and a red saw-blade sword.">

Open-source control app for the **SOLAKAKA SM809 Pro** mouse. It replaces the online web driver with a small offline desktop app. Windows and Linux.

![Status page](docs/screenshots/status.png)

## Features (v0.2.2)

- **Status**: connection, battery, current DPI stage, polling rate, lighting mode and sensor, read live from the mouse.
- **DPI**: 1 to 8 stages, the DPI of each stage (100 to 24000 in steps of 100) and each stage's color.
- **Lighting**: all 9 effects (off, stars twinkle, colorful streaming, seven-color stretch, seven-color flashing, colorful breath, explosion flash, colorful coverage, solid color with a color picker).
- **Buttons**: remap all 18 buttons to mouse actions, DPI keys, media keys, shortcuts or any keyboard key with Ctrl/Shift/Alt/Win.
- **Profiles**: save, load, import and export whole setups as `.json` files you can share.
- **Factory Reset**: puts the factory lighting, DPI, colors and button map back.
- **Custom background**: any PNG, JPG or WEBP, or an **animated GIF** (it plays), with a darken slider so text stays readable.
- Portable builds for Windows (one `.exe`) and Linux (a small folder). No installer, no admin rights to run the app, no account, no internet.

| DPI | Lighting | Buttons | Settings |
|---|---|---|---|
| ![](docs/screenshots/dpi.png) | ![](docs/screenshots/lighting.png) | ![](docs/screenshots/buttons.png) | ![](docs/screenshots/settings.png) |

## Download and run (Windows)

1. Download `SM809-Control.exe` from the [Releases](../../releases) page.
2. Plug in the SM809's 2.4G dongle and switch the mouse to 2.4G.
3. Double-click the exe.

**SmartScreen:** the app isn't code-signed, so Windows may show "Windows protected your PC" the first time. Click **More info**, then **Run anyway**. This is normal for unsigned apps and has nothing to do with anti-cheat.

## Download and run (Linux)

1. Download `SM809-Control-linux-x86_64.tar.gz` from the [Releases](../../releases) page.
2. Extract it somewhere you can find, for example into a folder called `SM809 Control`.
3. Linux needs a one-time permission rule so a normal user can talk to the mouse (you never run the app itself as root). Paste this into a terminal, change `/path/to/SM809 Control` to the folder you extracted, and type your password:

   ```sh
   sudo cp "/path/to/SM809 Control/70-sm809.rules" /etc/udev/rules.d/ && sudo udevadm control --reload-rules && sudo udevadm trigger
   ```

4. Unplug the 2.4G dongle and plug it back in.
5. Run the `SM809 Control` file in that folder. To add a desktop or app-menu icon, open `SM809 Control.desktop`, replace `/path/to/SM809 Control` on the Exec and Icon lines with your folder, then copy the file to your Desktop and to `~/.local/share/applications`.

The rule covers only the two supported dongle IDs (`04F3:809F` and `04F3:026F`, see below). If you already installed the rule from v0.2.0 and your dongle is `809F`, you don't need to redo it; if your dongle is `026F`, run the command above with the new rule file. Settings are stored in `~/.config/SM809 Control`. Tested on Nobara (Fedora-based); it should work on other distros that use hidraw and udev.

## Supported dongles

| USB ID | Status |
|---|---|
| `04F3:809F` | Tested by the author on a real SM809 Pro. |
| `04F3:026F` | Reported by another owner (shows up as "2.4G_Wireless_mouse" on Linux). **Not tested by the author**, so the app checks it first, see below. **Buttons, Factory Reset and applying whole profiles are switched off** for this ID (see below). DPI and lighting are on, and checked after Apply. |

To see your dongle's ID: on Linux run `lsusb | grep 04f3`; on Windows open Device Manager, open the dongle's Properties, Details tab, Hardware Ids.

### The safety check for `026F`

The app never writes to a dongle it hasn't verified. For `026F`, before anything is enabled it:

1. Reads the dongle's own list of USB messages (its "HID report descriptor") and compares it with the SM809 Pro's: the same private vendor channel (usage page `0x0A`) with a 31-byte status message (report 4), 31-byte request and command messages (reports 5 and 6), the same extra messages (`0xBC` 7 bytes, `0xBD` to `0xBF` 135 bytes each), and the same overall sizes (largest settings message 136 bytes including its id, status message 32 bytes).
2. Does a read-only status request and checks that the answer looks like an SM809 Pro: connection 0 or 1, battery 0 to 100, a known polling rate and lighting mode, a DPI stage 1 to 8, and the PixArt 3311 sensor (the DPI numbers the app sends are made for that sensor).

If anything differs, the Status page says **"This mouse isn't supported yet"**, every Apply button stays off, and nothing is written. If both checks pass, the Status page shows the detected USB ID and the settings turn on. If the mouse is asleep, move it and press Refresh. This check is in the code at `src/gate.rs`, with tests.

### Why buttons are off for `026F`

The `026F` dongle appears to belong to a different hardware generation of the mouse than the tested `809F`: public notes say it has 16 button slots, while the app writes 18. Writing an 18-slot map to a 16-slot mouse could scramble its buttons, so for any ID other than `809F` the Buttons page, Factory Reset and "Apply to mouse" on Profiles are off, with a note on screen. If a button ever gets stuck on the wrong action, use the official SOLAKAKA web driver to restore it. The proper 16-slot support will only be added after it is confirmed against a real `026F` mouse.

### Apply now checks the result

The mouse's "got it" answer is not a reliable sign that a change worked, so the app no longer trusts it. After Apply it reads the mouse's status back:

- **Lighting effect, DPI stage and polling rate** can be read back. If the mouse still shows the old value, the app says **"Sent, but the mouse didn't change"**. If it changed, it says so. If the value was already the same before, the check can't prove anything and it says "not confirmed".
- **DPI values, DPI colors, lighting color and buttons** can't be read back from the mouse. The app says **"Sent, not confirmed"** for those.
- If the mouse looks asleep, its answer can't be trusted, so the app says that instead.

### Something not working? Send a diagnostic

Run the app once from a terminal with `--dump`. It only reads, it never changes a setting, and it prints the dongle's ID, USB product name and version (bcdDevice), each USB interface once, its raw report list, a raw read of reports 5 and 6 (the same read requests the app makes; it never touches the other reports), and the status answer, so the author can see what is different:

- Linux: `"./SM809 Control" --dump` (add a file name to also save it: `"./SM809 Control" --dump dump.txt`)
- Windows: `SM809-Control.exe --dump` saves `SM809-dump.txt` in the folder your terminal is in.

If Linux says it could not open the device, the permission rule in the Linux section isn't installed yet.

## Safety

- **Configure, then close.** No background service, no tray icon, no driver. Settings are stored on the mouse itself, so the app doesn't need to be open while you play.
- **Talks only to the SM809 Pro 2.4G dongle (USB `04F3:809F`, or `04F3:026F` after the safety check above).** Every other device is ignored.
- Never reads or touches games, game files or other programs. **Never writes firmware.**
- Refuses to apply settings while Easy Anti-Cheat, BattlEye, League of Legends or VALORANT is running, including if those are launched through Proton or Wine on Linux.
- **No rapid-fire / auto-fire** actions are offered, and profiles that contain them are rejected.
- Left click can't be remapped. Right and middle click are locked until you unlock them, and the app asks you to plug in a backup mouse first.

## Good to know

- The mouse can't report its DPI values, colors or button map back, so the app keeps its own copy of everything it writes (`%APPDATA%\SM809 Control` on Windows, `~/.config/SM809 Control` on Linux). Until you change something, it assumes factory settings.
- Each Apply rewrites a whole group: all DPI stages, all 8 stage colors, or all 18 buttons.
- Read-only health check: `SM809-Control.exe --check result.txt` (or `./SM809 Control --check result.txt` on Linux) reads the mouse status and writes it to the file. It never changes a setting.

## Roadmap

- Wired and Bluetooth modes (other USB IDs will be added only after someone sends a `--dump` and it is checked)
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

Code layout: `src/proto.rs` (command format), `src/gate.rs` (the safety check for untested dongles), `src/device.rs` (USB HID access), `src/app.rs` (window), `src/bg.rs` (background pictures and GIFs), `src/store.rs` (saved settings and profiles), `src/guard.rs` (game / anti-cheat check).

The command format was worked out from scratch by watching the official web driver and testing on a real SM809 Pro. No code from other projects is included.

## Disclaimer

Not affiliated with SOLAKAKA. Use at your own risk; Factory Reset or the official web driver can always put the mouse back to factory settings.

## License

MIT, see [LICENSE](LICENSE).
