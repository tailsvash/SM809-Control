SM809 Control  -  v0.2.2 (Linux)
================================

A small settings app for the SOLAKAKA SM809 Pro mouse. It replaces the
online web driver. No install, no admin rights to run it, nothing running
in the background: open it, change a setting, press Apply, close it.

Tested on Nobara (Fedora-based). It should work on other Linux distros
that use hidraw and udev.

SETUP (once)
1. Extract this folder somewhere you can find.
2. Linux needs a one-time permission rule so a normal user can talk to
   the mouse. You never run the app itself as root. Paste this into a
   terminal, change /path/to/SM809 Control to the folder you extracted,
   and type your password:

sudo cp "/path/to/SM809 Control/70-sm809.rules" /etc/udev/rules.d/ && sudo udevadm control --reload-rules && sudo udevadm trigger

3. Unplug the 2.4G dongle and plug it back in.
4. Run the "SM809 Control" file in this folder.

That rule only covers two USB IDs: 04F3:809F (tested) and 04F3:026F
(reported by another owner, not tested by the author). It does not give
the app access to any other device. Check yours with: lsusb | grep 04f3

If your dongle is 026F, the app first checks that it behaves exactly like
an SM809 Pro and does a read-only status read. Until that passes, every
Apply button stays off and nothing is written. If it can't verify the
mouse, the Status page says "This mouse isn't supported yet".

For 026F, the Buttons page, Factory Reset and "Apply to mouse" (Profiles)
are switched off, because that model's button format isn't confirmed yet.
DPI and lighting still work and are checked after Apply. If a button is
ever on the wrong action, use the official SOLAKAKA web driver to restore it.

After Apply the app reads the mouse back where it can. It says "Sent, but
the mouse didn't change" if the mouse still shows the old lighting effect
or DPI stage, and "Sent, not confirmed" for things the mouse can't report
back (DPI values, colors, buttons).

DESKTOP ICON (optional)
Open "SM809 Control.desktop" in a text editor. Replace
/path/to/SM809 Control on the Exec and Icon lines with the folder you
extracted this into. Copy the file to your Desktop and to
~/.local/share/applications, then mark it as executable (right-click >
Properties, or: chmod +x "SM809 Control.desktop").

THE PAGES
Status, DPI, Lighting, Buttons, Profiles (including Factory Reset), and
Settings (background picture or animated GIF, darken slider, safety notes).

GOOD TO KNOW
- The mouse can't tell the app its DPI values, colors or buttons. The app
  keeps its own copy of everything it writes, in ~/.config/SM809 Control.
- Until you change something, it assumes factory settings.
- Each Apply rewrites that whole group (all DPI stages, all colors, or all
  18 buttons).
- Settings are stored on the mouse, so you can close the app before gaming.
- The app refuses to apply settings while Easy Anti-Cheat, BattlEye, League
  of Legends or VALORANT is running, including if you launch those through
  Proton or Wine. No rapid-fire, ever.
- Left click is always locked. Right and middle click need an unlock, and
  the app asks you to plug in a backup mouse first.
- It only talks to the SM809 2.4G dongle (04F3:809F, or 04F3:026F after the safety check).
- Not in this version yet: polling rate, sleep timer, sensor options,
  macros, scripts, wired and Bluetooth.

IF IT SAYS THE MOUSE WASN'T FOUND
1. Make sure the 2.4G dongle is plugged in and the mouse is switched to 2.4G.
2. Run the permission command above if you haven't already, then unplug and
   replug the dongle.
3. Move the mouse to wake it, then press Refresh.

A read-only check (never changes a setting) from a terminal, from this folder:

"./SM809 Control" --check

If the app says "This mouse isn't supported yet", or nothing works, run this
from the same folder. It only reads, never changes anything, and prints the
dongle's ID and technical details. Send the output to the author:

"./SM809 Control" --dump
(add a file name to also save it:  "./SM809 Control" --dump dump.txt)

If it says it could not open the device, the permission command in SETUP
hasn't been run yet, or the dongle needs unplugging and replugging.
