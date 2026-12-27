# NiriPad

Use an Xbox 360 controller as a mouse on Niri, then hold Xbox for 3 seconds
to switch back to controller passthrough.

Tested on CachyOS + Niri + Xbox 360 controller.

## Features

- Mouse controls, Niri shortcuts + controller passthrough
- Pixelated tray indicator: green while running, gray while stopped
- Close window to hide; tray menu **Quit** to exit
- Optional login autostart and centered on-screen keyboard

## Install

```bash
git clone https://github.com/ScarletVonRosefall/NiriPad.git
cd NiriPad
cargo install --path .
install -Dm644 data/io.github.niripad.NiriPad.desktop \
  ~/.local/share/applications/io.github.niripad.NiriPad.desktop
```

Make sure `~/.cargo/bin` is in your graphical session's `PATH`.
Builds require Rust + GTK4 development files.

## Device access

Run once from the project folder:

```bash
getent group uinput >/dev/null || sudo groupadd --system uinput
sudo usermod -aG uinput "$USER"
sudo install -Dm644 config/udev/70-niripad-input.rules \
  /etc/udev/rules.d/70-niripad-input.rules
sudo udevadm control --reload-rules
sudo modprobe uinput
printf 'uinput\n' | sudo tee /etc/modules-load.d/uinput.conf
sudo udevadm trigger --subsystem-match=misc --sysname-match=uinput
```

Log out and back in; reconnect the controller. Run NiriPad as your desktop
user, never with `sudo`.

## Start

Open **NiriPad** from the app menu, or run `niripad --gui`.
Choose controller -> **SCAN** -> **Start**.

Close the window to hide it; the runtime keeps running. Use **QUIT** in the
window or **Quit NiriPad** in the tray menu to stop it completely.

The tray icon needs a panel with StatusNotifierItem/System Tray support.

## Optional login autostart

Autostart is off until explicitly enabled:

```bash
install -Dm644 data/systemd/user/niripad.service \
  ~/.config/systemd/user/niripad.service
systemctl --user daemon-reload
systemctl --user enable --now niripad.service
```

Disable it with `systemctl --user disable --now niripad.service`.

## Controls

| Input | Mouse mode | Controller mode |
| --- | --- | --- |
| Left stick | Move pointer | Controller |
| Right stick | Scroll | Controller |
| A / B | Left / right click | Controller |
| X | Toggle OSK | Controller |
| Y | Middle click | Controller |
| LB / RB | `Super+S` / `Super+A` | Controller |
| LT / RT | `Super+R` / `Super+F` | Controller |
| D-pad | `Super` + arrow | Controller |
| Back | `Escape`; with D-pad: navigation keys | Controller |
| Start | `Enter`; Start + Back: `Super+Q` | Controller |
| Xbox tap / double tap | `Super+Tab` / `Print` | `Super+Tab` / `Print` |
| Hold Xbox 3 seconds | Switch modes | Switch modes |
| L3 / R3 | Toggle precision / fast movement | Controller |

Xbox double-tap window: 350 ms. Defaults assume matching Niri keybinds.
Edit shortcuts in the **SHORTCUTS** tab; restart runtime to apply.

## Optional on-screen keyboard

NiriPad uses [wvkbd](https://github.com/jjsullivan5196/wvkbd), an upstream
GPL-3.0 project. Build its centered variant from the project folder:

```bash
NIRIPAD_DIR="$PWD"
git clone https://github.com/jjsullivan5196/wvkbd.git /tmp/niripad-wvkbd
git -C /tmp/niripad-wvkbd apply "$NIRIPAD_DIR/config/wvkbd-center.patch"
make -C /tmp/niripad-wvkbd
install -Dm755 /tmp/niripad-wvkbd/wvkbd-mobintl \
  ~/.local/bin/wvkbd-mobintl-centered
```

Keep `~/.local/bin` in `PATH`. Press X in mouse mode to toggle the keyboard;
it starts hidden and does not open automatically on text focus.

## Credits

- Input: [evdev](https://github.com/cmr/evdev) (MIT OR Apache-2.0)
- GUI: [gtk4-rs](https://github.com/gtk-rs/gtk4-rs) (MIT)
- System tray: [ksni](https://github.com/iovxw/ksni) (Unlicense)
- System bindings: [libc](https://github.com/rust-lang/libc) (MIT OR Apache-2.0)
- On-screen keyboard: [wvkbd](https://github.com/jjsullivan5196/wvkbd) (GPL-3.0)
- Tray protocol: [Freedesktop StatusNotifierItem](https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem/StatusNotifierItem/)
- Icon names: [Freedesktop Icon Naming Specification](https://specifications.freedesktop.org/icon-naming/latest/)

NiriPad's pixel tray icon is drawn in its source; no icon-pack artwork is
bundled. The app-menu `input-gaming` icon comes from the user's installed
desktop icon theme.

## License

NiriPad: [MIT](LICENSE). The optional modified wvkbd build remains subject
to its upstream GPL-3.0 license; retain its notices when distributing it.
