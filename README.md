# NiriPad

Xbox 360 controller -> mouse + keyboard shortcuts for Niri.

Tested on CachyOS + Niri + Xbox 360 controller.

## Features

- Mouse mode + controller passthrough mode
- Controller mode starts at launch
- Hidden background window; controller runtime continues after window close
- **QUIT** button stops controller runtime + exits app
- Pixelated system-tray icon shows runtime active state
- Optional login startup through systemd user service
- Editable keyboard shortcuts
- Optional centered on-screen keyboard

## Requirements

- Linux + Niri
- Xbox 360 controller
- `uinput` kernel module + device permissions
- Rust + GTK4 development files, for source builds

## Install

Clone repository:

```bash
git clone https://github.com/ScarletVonRosefall/NiriPad.git
cd NiriPad
```

Install from project directory:

```bash
cargo install --path .
install -Dm644 data/io.github.niripad.NiriPad.desktop \
  ~/.local/share/applications/io.github.niripad.NiriPad.desktop
```

Desktop launcher needs `~/.cargo/bin` in graphical-session `PATH`.
systemd service sets that path automatically.

## Device permissions

Run once from project directory:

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

Log out + log back in. Reconnect controller.

Run NiriPad as your desktop user; never use `sudo`.

## Start

Open **NiriPad** from your app menu, or run:

```bash
niripad --gui
```

Select controller -> **SCAN** -> **Start**.

Close window -> hidden; controller runtime keeps running.

**QUIT** -> stop controller runtime + exit NiriPad completely.

Desktop launcher -> window visible again.

Tray icon: green when runtime runs; gray when stopped.
Click icon -> open window; right-click -> open or quit.
Panel must support StatusNotifierItem/System Tray (Waybar `tray` module).

## Login startup

Optional hidden startup during graphical login:

```bash
install -Dm644 data/systemd/user/niripad.service \
  ~/.config/systemd/user/niripad.service
systemctl --user daemon-reload
systemctl --user enable --now niripad.service
```

Controller connected at login -> runtime starts automatically.

No controller at login -> open window + scan + start manually.

Disable startup:

```bash
systemctl --user disable --now niripad.service
```

## Controls

### Mouse mode

| Input | Action |
| --- | --- |
| Left stick | Move pointer |
| Right stick | Scroll |
| A | Left click; hold for drag |
| B | Right click |
| Y | Middle click |
| X | OSK |
| LB | `Super+S` |
| RB | `Super+A` |
| LT / L2 | `Super+R` |
| RT / R2 | `Super+F` |
| D-pad | `Super` + arrow |
| Back | `Escape`; Back + D-pad: Home/End/PageUp/PageDown |
| Start | `Enter` |
| Start + Back | `Super+Q` |
| L3 | Toggle precision |
| R3 | Toggle fast movement |

### Both modes

| Input | Action |
| --- | --- |
| Xbox tap | `Super+Tab` |
| Xbox double tap | `Print` screenshot by default |
| Hold Xbox 3 seconds | Switch controller / mouse mode |
| Y | Toggle on-screen keyboard; consumed in both modes |

Other buttons pass through to virtual gamepad in controller mode.

Xbox double tap window: 350 ms.

## Shortcuts

Open **SHORTCUTS** tab -> edit mapping -> **SAVE SHORTCUTS**.

Stop + restart runtime to apply saved shortcuts.

Supported modifiers: `Super`, `Ctrl`, `Shift`, `Alt`.

Supported keys: letters, `Tab`, `Print`, arrows, `Home`, `End`,
`PageUp`, `PageDown`, `Enter`, `Escape`, `Space`, `Backspace`.

Config path: `~/.config/niripad/bindings.conf`.

Shortcut defaults assume matching Niri keybinds; edit them in **SHORTCUTS**.

## On-screen keyboard

Optional dependency: `wvkbd-mobintl-centered`.

Build from NiriPad project directory:

```bash
NIRIPAD_DIR="$PWD"
git clone https://github.com/jjsullivan5196/wvkbd.git /tmp/niripad-wvkbd
git -C /tmp/niripad-wvkbd apply "$NIRIPAD_DIR/config/wvkbd-center.patch"
make -C /tmp/niripad-wvkbd
install -Dm755 /tmp/niripad-wvkbd/wvkbd-mobintl \
  ~/.local/bin/wvkbd-mobintl-centered
```

Patch: [config/wvkbd-center.patch](config/wvkbd-center.patch).
Patch targets upstream source; no upstream commit pin.

Keep `~/.local/bin` in session `PATH`.

Press Y to show or hide keyboard.

Keyboard starts hidden; text focus never opens it automatically.

## Troubleshooting

- Controller permission error: reconnect controller after installing udev rule.
- `/dev/uinput` permission error: check `uinput` group + log out/in.
- Keyboard warning: install `wvkbd-mobintl-centered`; check `PATH`.
- Start fails: check **ACTIVITY** log in app.

Mouse mode uses system cursor; circle mode indicator not implemented.

## Uninstall

```bash
systemctl --user disable --now niripad.service
cargo uninstall niripad
rm -f ~/.local/share/applications/io.github.niripad.NiriPad.desktop
rm -f ~/.config/systemd/user/niripad.service
sudo rm -f /etc/udev/rules.d/70-niripad-input.rules
sudo udevadm control --reload-rules
```

Optional config removal: `rm -rf ~/.config/niripad`.

Keep `uinput` group if other devices use it.

## License

NiriPad: [MIT License](LICENSE).

Centered `wvkbd` patch targets GPL-3.0 software; preserve upstream notices.
