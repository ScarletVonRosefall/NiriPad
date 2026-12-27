mod bindings;
mod gui;

use bindings::{Bindings, Shortcut};
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, Device, EventSummary, EventType, InputEvent,
    InputId, KeyCode, RelativeAxisCode, UinputAbsSetup, enumerate, uinput::VirtualDevice,
};
use std::collections::{HashMap, HashSet};
use std::env;
use std::error::Error;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::process::{self, Child, Command};
use std::thread;
use std::time::{Duration, Instant};

const XBOX_VENDOR: u16 = 0x045e;
const XBOX_360_PRODUCT: u16 = 0x028e;
const DEADZONE: f64 = 0.15;
const POINTER_SPEED: f64 = 900.0;
const SCROLL_SPEED: f64 = 6.0;
const FRAME_INTERVAL: Duration = Duration::from_millis(8);
const MODE_HOLD: Duration = Duration::from_secs(3);
const GUIDE_DEBOUNCE: Duration = Duration::from_millis(300);
const GUIDE_DOUBLE_TAP_WINDOW: Duration = Duration::from_millis(350);

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let Some(command) = args.next() else {
        return Err(invalid_arguments().into());
    };

    if command == "--gui" || command == "--background" {
        if args.next().is_some() {
            return Err(invalid_arguments().into());
        }
        gui::run_gui(command == "--gui");
        return Ok(());
    }

    match command {
        arg if arg == "--list" => {
            if args.next().is_some() {
                return Err(invalid_arguments().into());
            }
            list_devices();
            Ok(())
        }
        arg if arg == "--mouse" => {
            let Some(path) = args.next() else {
                return Err(invalid_arguments().into());
            };
            if args.next().is_some() {
                return Err(invalid_arguments().into());
            }
            run_mouse(PathBuf::from(path))
        }
        arg if arg == "--run" => {
            let Some(path) = args.next() else {
                return Err(invalid_arguments().into());
            };
            if args.next().is_some() {
                return Err(invalid_arguments().into());
            }
            run_controller(PathBuf::from(path))
        }
        path => {
            if args.next().is_some() {
                return Err(invalid_arguments().into());
            }
            stream_events(PathBuf::from(path))
        }
    }
}

fn invalid_arguments() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "usage: niripad --gui | niripad --background | niripad --list | niripad /dev/input/eventN | niripad --mouse /dev/input/eventN | niripad --run /dev/input/eventN",
    )
}

fn list_devices() {
    for (path, device) in enumerate() {
        let id = device.input_id();
        println!(
            "{}  name={:?}  id={:04x}:{:04x}  bus={}",
            path.display(),
            device.name().unwrap_or("<unnamed>"),
            id.vendor(),
            id.product(),
            id.bus_type()
        );
    }
}

fn stream_events(path: PathBuf) -> Result<(), Box<dyn Error>> {
    let mut device = Device::open(&path)?;
    let id = device.input_id();
    println!(
        "Listening: {}  name={:?}  id={:04x}:{:04x}  (Ctrl+C to stop)",
        path.display(),
        device.name().unwrap_or("<unnamed>"),
        id.vendor(),
        id.product()
    );

    loop {
        for event in device.fetch_events()? {
            println!(
                "type={:?} code={} (0x{:04x}) value={}",
                event.event_type(),
                event.code(),
                event.code(),
                event.value()
            );
        }
    }
}

fn run_mouse(path: PathBuf) -> Result<(), Box<dyn Error>> {
    let mut controller = Device::open(&path)?;
    let id = controller.input_id();
    let device_name = controller.name().unwrap_or("<unnamed>");
    if id.vendor() != XBOX_VENDOR
        || id.product() != XBOX_360_PRODUCT
        || device_name.to_ascii_lowercase().contains("niripad")
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!(
                "{} is not a physical Xbox 360 controller; refusing virtual-device feedback",
                path.display()
            ),
        )
        .into());
    }

    let required_axes = [
        AbsoluteAxisCode::ABS_X,
        AbsoluteAxisCode::ABS_Y,
        AbsoluteAxisCode::ABS_RX,
        AbsoluteAxisCode::ABS_RY,
    ];
    let supported_axes = controller
        .supported_absolute_axes()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "controller has no axes"))?;
    if required_axes
        .iter()
        .any(|axis| !supported_axes.contains(*axis))
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "controller must support ABS_X, ABS_Y, ABS_RX and ABS_RY",
        )
        .into());
    }

    let mut axes = HashMap::new();
    for (code, info) in controller.get_absinfo()? {
        axes.insert(
            code,
            AxisState {
                minimum: info.minimum(),
                maximum: info.maximum(),
                value: info.value(),
                fuzz: info.fuzz(),
                flat: info.flat(),
                resolution: info.resolution(),
            },
        );
    }
    controller.set_nonblocking(true)?;

    let mut mouse = create_virtual_mouse()?;
    println!(
        "Mouse mode: {}; move left stick, scroll right stick, A/B/X click",
        path.display()
    );

    let mut buttons = Buttons::default();
    let mut remainder_x = 0.0;
    let mut remainder_y = 0.0;
    let mut scroll_remainder_x = 0.0;
    let mut scroll_remainder_y = 0.0;
    let mut last_frame = Instant::now();

    loop {
        match controller.fetch_events() {
            Ok(events) => {
                for event in events {
                    match event.destructure() {
                        EventSummary::AbsoluteAxis(_, axis, value) => {
                            if let Some(state) = axes.get_mut(&axis) {
                                state.value = value;
                            }
                        }
                        EventSummary::Key(_, code, value) => {
                            if let Some((mouse_button, state)) = buttons.update(code, value) {
                                mouse.emit(&[InputEvent::new_now(
                                    EventType::KEY.0,
                                    mouse_button.0,
                                    i32::from(state != 0),
                                )])?;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.into()),
        }

        let now = Instant::now();
        let elapsed = now.duration_since(last_frame).as_secs_f64();
        last_frame = now;

        let left = stick(&axes, AbsoluteAxisCode::ABS_X, AbsoluteAxisCode::ABS_Y);
        let right = stick(&axes, AbsoluteAxisCode::ABS_RX, AbsoluteAxisCode::ABS_RY);
        let speed = POINTER_SPEED * buttons.speed_multiplier();
        remainder_x += left.0 * speed * elapsed;
        remainder_y += left.1 * speed * elapsed;
        scroll_remainder_x += right.0 * SCROLL_SPEED * elapsed;
        scroll_remainder_y += right.1 * SCROLL_SPEED * elapsed;

        let move_x = take_whole(&mut remainder_x);
        let move_y = take_whole(&mut remainder_y);
        let scroll_x = take_whole(&mut scroll_remainder_x);
        let scroll_y = take_whole(&mut scroll_remainder_y);
        let mut output = Vec::with_capacity(4);
        if move_x != 0 {
            output.push(InputEvent::new_now(
                EventType::RELATIVE.0,
                RelativeAxisCode::REL_X.0,
                move_x,
            ));
        }
        if move_y != 0 {
            output.push(InputEvent::new_now(
                EventType::RELATIVE.0,
                RelativeAxisCode::REL_Y.0,
                move_y,
            ));
        }
        if scroll_x != 0 {
            output.push(InputEvent::new_now(
                EventType::RELATIVE.0,
                RelativeAxisCode::REL_HWHEEL.0,
                scroll_x,
            ));
        }
        if scroll_y != 0 {
            output.push(InputEvent::new_now(
                EventType::RELATIVE.0,
                RelativeAxisCode::REL_WHEEL.0,
                -scroll_y,
            ));
        }
        if !output.is_empty() {
            mouse.emit(&output)?;
        }

        thread::sleep(FRAME_INTERVAL);
    }
}

fn run_controller(path: PathBuf) -> Result<(), Box<dyn Error>> {
    let mut controller = Device::open(&path)?;
    let id = controller.input_id();
    let device_name = controller.name().unwrap_or("<unnamed>");
    if id.vendor() != XBOX_VENDOR
        || id.product() != XBOX_360_PRODUCT
        || device_name.to_ascii_lowercase().contains("niripad")
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!(
                "{} is not a physical Xbox 360 controller; refusing virtual-device feedback",
                path.display()
            ),
        )
        .into());
    }

    let supported_keys = controller
        .supported_keys()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "controller has no buttons"))?;
    if !supported_keys.contains(KeyCode::BTN_MODE) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "controller does not expose Xbox button as BTN_MODE",
        )
        .into());
    }

    let mut axes = HashMap::new();
    for (code, info) in controller.get_absinfo()? {
        axes.insert(
            code,
            AxisState {
                minimum: info.minimum(),
                maximum: info.maximum(),
                value: info.value(),
                fuzz: info.fuzz(),
                flat: info.flat(),
                resolution: info.resolution(),
            },
        );
    }
    for required in [
        AbsoluteAxisCode::ABS_X,
        AbsoluteAxisCode::ABS_Y,
        AbsoluteAxisCode::ABS_RX,
        AbsoluteAxisCode::ABS_RY,
    ] {
        if !axes.contains_key(&required) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                format!("controller does not expose {required:?}"),
            )
            .into());
        }
    }

    let bindings = Bindings::load()?;
    let mut gamepad = create_virtual_gamepad(&controller, id, &axes)?;
    let mut mouse = create_virtual_mouse()?;
    let mut keyboard = create_virtual_keyboard(&bindings)?;
    controller.set_nonblocking(true)?;
    controller.grab()?;
    let mut wvkbd = start_wvkbd();

    println!(
        "Controller mode: {}; hold Xbox button 3 s to switch; Ctrl+C to stop",
        path.display()
    );

    let mut mode = Mode::Controller;
    let mut guide = GuideHold::default();
    let mut guide_taps = GuideTapTracker::default();
    let mut held_keys = HashSet::new();
    let mut buttons = Buttons::default();
    let hat_dpad = axes.contains_key(&AbsoluteAxisCode::ABS_HAT0X)
        || axes.contains_key(&AbsoluteAxisCode::ABS_HAT0Y);
    if let Some(axis) = axes.get(&AbsoluteAxisCode::ABS_Z) {
        buttons.left_trigger = trigger_pressed(*axis);
    }
    if let Some(axis) = axes.get(&AbsoluteAxisCode::ABS_RZ) {
        buttons.right_trigger = trigger_pressed(*axis);
    }
    let mut remainder_x = 0.0;
    let mut remainder_y = 0.0;
    let mut scroll_remainder_x = 0.0;
    let mut scroll_remainder_y = 0.0;
    let mut last_frame = Instant::now();

    loop {
        match controller.fetch_events() {
            Ok(events) => {
                for event in events {
                    match event.destructure() {
                        EventSummary::AbsoluteAxis(_, axis, value) => {
                            if let Some(state) = axes.get_mut(&axis) {
                                state.value = value;
                            }
                            if matches!(axis, AbsoluteAxisCode::ABS_Z | AbsoluteAxisCode::ABS_RZ)
                                && let Some(state) = axes.get(&axis).copied()
                            {
                                let rising = buttons.update_trigger(axis, trigger_pressed(state));
                                if mouse_shortcuts_enabled(mode)
                                    && rising
                                    && let Some(shortcut) = trigger_binding(&bindings, axis)
                                {
                                    emit_shortcut(&mut keyboard, shortcut)?;
                                }
                            }
                            if mode == Mode::Controller {
                                gamepad.emit(&[event])?;
                            } else if matches!(
                                axis,
                                AbsoluteAxisCode::ABS_HAT0X | AbsoluteAxisCode::ABS_HAT0Y
                            ) && let Some(direction) = buttons.update_hat(axis, value)
                            {
                                handle_dpad(direction, &mut buttons, &mut keyboard, &bindings)?;
                            }
                        }
                        EventSummary::Key(_, code, value) if is_osk_toggle_button(mode, code) => {
                            if is_osk_toggle_press(mode, code, value) {
                                println!("Toggling on-screen keyboard");
                                if let Err(error) = toggle_wvkbd(&mut wvkbd) {
                                    eprintln!("warning: keyboard toggle failed: {error}");
                                }
                            }
                        }
                        EventSummary::Key(_, code, value) if code == KeyCode::BTN_MODE => {
                            if value == 1 {
                                let now = Instant::now();
                                if guide.press(now) {
                                    println!("Xbox button detected");
                                    guide_taps.press(now);
                                }
                            } else if value == 0 {
                                guide.release(Instant::now());
                            }
                        }
                        EventSummary::Key(_, code, value) => match mode {
                            Mode::Controller => {
                                if value == 0 {
                                    held_keys.remove(&code);
                                } else {
                                    held_keys.insert(code);
                                }
                                gamepad.emit(&[event])?;
                            }
                            Mode::Mouse => {
                                handle_mouse_key(
                                    code,
                                    value,
                                    &mut buttons,
                                    &mut mouse,
                                    &mut keyboard,
                                    hat_dpad,
                                    &bindings,
                                )?;
                            }
                        },
                        _ => {}
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.into()),
        }

        let now = Instant::now();
        if guide.toggle_due(now) {
            guide_taps.cancel_pending();
            println!("Xbox button held 3 s; switching modes");
            release_gamepad(&mut gamepad, &mut held_keys, &axes)?;
            let releases = buttons.release_all();
            if !releases.is_empty() {
                mouse.emit(&releases)?;
            }
            mode = mode.toggled();
            remainder_x = 0.0;
            remainder_y = 0.0;
            scroll_remainder_x = 0.0;
            scroll_remainder_y = 0.0;
            last_frame = now;

            let label = match mode {
                Mode::Controller => "Controller mode",
                Mode::Mouse => "Mouse mode",
            };
            println!("{label}");
            notify_mode(label);
            buttons.reset_start_back();
        }
        if mouse_shortcuts_enabled(mode) {
            if let Some(tap) = guide.settle(now)
                && guide_taps.record_tap(tap)
            {
                emit_shortcut(&mut keyboard, &bindings.guide_double_tap)?;
            }
            if guide_taps.single_tap_due(now) {
                emit_shortcut(&mut keyboard, &bindings.guide_tap)?;
            }
        } else {
            guide_taps.cancel_pending();
            let _ = guide.settle(now);
        }

        if mode == Mode::Mouse {
            let elapsed = now.duration_since(last_frame).as_secs_f64();
            last_frame = now;

            let left = stick(&axes, AbsoluteAxisCode::ABS_X, AbsoluteAxisCode::ABS_Y);
            let right = stick(&axes, AbsoluteAxisCode::ABS_RX, AbsoluteAxisCode::ABS_RY);
            let speed = POINTER_SPEED * buttons.speed_multiplier();
            remainder_x += left.0 * speed * elapsed;
            remainder_y += left.1 * speed * elapsed;
            scroll_remainder_x += right.0 * SCROLL_SPEED * elapsed;
            scroll_remainder_y += right.1 * SCROLL_SPEED * elapsed;

            let move_x = take_whole(&mut remainder_x);
            let move_y = take_whole(&mut remainder_y);
            let scroll_x = take_whole(&mut scroll_remainder_x);
            let scroll_y = take_whole(&mut scroll_remainder_y);
            let output = mouse_motion_events(move_x, move_y, scroll_x, scroll_y);
            if !output.is_empty() {
                mouse.emit(&output)?;
            }
        }
        thread::sleep(FRAME_INTERVAL);
    }
}

fn create_virtual_gamepad(
    controller: &Device,
    physical_id: InputId,
    axes: &HashMap<AbsoluteAxisCode, AxisState>,
) -> io::Result<VirtualDevice> {
    let keys = AttributeSet::<KeyCode>::from_iter(
        controller
            .supported_keys()
            .into_iter()
            .flat_map(|supported| supported.iter()),
    );
    let mut builder = VirtualDevice::builder()?
        .name("NiriPad virtual Xbox 360 pad")
        .input_id(InputId::new(
            BusType::BUS_USB,
            XBOX_VENDOR,
            XBOX_360_PRODUCT,
            physical_id.version(),
        ))
        .with_keys(&keys)?;

    for (code, axis) in axes {
        let setup = UinputAbsSetup::new(
            *code,
            AbsInfo::new(
                axis.value,
                axis.minimum,
                axis.maximum,
                axis.fuzz,
                axis.flat,
                axis.resolution,
            ),
        );
        builder = builder.with_absolute_axis(&setup)?;
    }
    builder.build()
}

fn release_gamepad(
    gamepad: &mut VirtualDevice,
    held_keys: &mut HashSet<KeyCode>,
    axes: &HashMap<AbsoluteAxisCode, AxisState>,
) -> io::Result<()> {
    let mut output = held_keys
        .drain()
        .map(|key| InputEvent::new_now(EventType::KEY.0, key.0, 0))
        .collect::<Vec<_>>();
    output.extend(axes.iter().map(|(code, axis)| {
        InputEvent::new_now(EventType::ABSOLUTE.0, code.0, axis.neutral_value(*code))
    }));
    if !output.is_empty() {
        gamepad.emit(&output)?;
    }
    Ok(())
}

fn mouse_motion_events(move_x: i32, move_y: i32, scroll_x: i32, scroll_y: i32) -> Vec<InputEvent> {
    let mut output = Vec::with_capacity(4);
    for (code, value) in [
        (RelativeAxisCode::REL_X, move_x),
        (RelativeAxisCode::REL_Y, move_y),
        (RelativeAxisCode::REL_HWHEEL, scroll_x),
        (RelativeAxisCode::REL_WHEEL, -scroll_y),
    ] {
        if value != 0 {
            output.push(InputEvent::new_now(EventType::RELATIVE.0, code.0, value));
        }
    }
    output
}

fn notify_mode(label: &str) {
    match Command::new("notify-send")
        .arg("NiriPad")
        .arg(label)
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("warning: notify-send exited with {status}"),
        Err(error) => eprintln!("warning: could not run notify-send: {error}"),
    }
}

fn create_virtual_mouse() -> io::Result<VirtualDevice> {
    let buttons = AttributeSet::<KeyCode>::from_iter([
        KeyCode::BTN_LEFT,
        KeyCode::BTN_RIGHT,
        KeyCode::BTN_MIDDLE,
    ]);
    let axes = AttributeSet::from_iter([
        RelativeAxisCode::REL_X,
        RelativeAxisCode::REL_Y,
        RelativeAxisCode::REL_WHEEL,
        RelativeAxisCode::REL_HWHEEL,
    ]);
    VirtualDevice::builder()?
        .name("NiriPad virtual mouse")
        .with_keys(&buttons)?
        .with_relative_axes(&axes)?
        .build()
}

fn create_virtual_keyboard(bindings: &Bindings) -> io::Result<VirtualDevice> {
    let keys = keyboard_key_codes(bindings);
    VirtualDevice::builder()?
        .name("NiriPad virtual keyboard")
        .with_keys(&keys)?
        .build()
}

fn keyboard_key_codes(bindings: &Bindings) -> AttributeSet<KeyCode> {
    let mut keys = AttributeSet::<KeyCode>::from_iter([
        KeyCode::KEY_LEFT,
        KeyCode::KEY_RIGHT,
        KeyCode::KEY_UP,
        KeyCode::KEY_DOWN,
        KeyCode::KEY_LEFTMETA,
        KeyCode::KEY_TAB,
        KeyCode::KEY_HOME,
        KeyCode::KEY_END,
        KeyCode::KEY_PAGEUP,
        KeyCode::KEY_PAGEDOWN,
        KeyCode::KEY_ENTER,
        KeyCode::KEY_ESC,
        KeyCode::KEY_SYSRQ,
        KeyCode::KEY_R,
        KeyCode::KEY_F,
        KeyCode::KEY_S,
        KeyCode::KEY_A,
    ]);
    for key in bindings
        .all_key_codes()
        .chain(start_back_shortcut().key_codes())
    {
        keys.insert(key);
    }
    keys
}

fn start_wvkbd() -> Option<Child> {
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("warning: run NiriPad as session user to start wvkbd");
        return None;
    }
    match Command::new("wvkbd-mobintl-centered")
        .args([
            "--hidden",
            "--center",
            "--dock",
            "right",
            "--ratio",
            "0.5",
            "--non-exclusive",
        ])
        .spawn()
    {
        Ok(child) => Some(child),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            eprintln!(
                "warning: wvkbd-mobintl-centered missing; build it using config/wvkbd-center.patch"
            );
            None
        }
        Err(error) => {
            eprintln!("warning: could not start wvkbd-mobintl-centered: {error}");
            None
        }
    }
}

fn toggle_wvkbd(wvkbd: &mut Option<Child>) -> io::Result<()> {
    let Some(child) = wvkbd.as_mut() else {
        return Err(io::Error::new(
            ErrorKind::NotFound,
            "wvkbd-mobintl is not running",
        ));
    };
    if let Some(status) = child.try_wait()? {
        *wvkbd = None;
        return Err(io::Error::new(
            ErrorKind::BrokenPipe,
            format!("wvkbd-mobintl exited with {status}"),
        ));
    }
    if unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGRTMIN()) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn is_osk_toggle_button(mode: Mode, code: KeyCode) -> bool {
    mode == Mode::Mouse && code == KeyCode::BTN_WEST
}

fn is_osk_toggle_press(mode: Mode, code: KeyCode, value: i32) -> bool {
    is_osk_toggle_button(mode, code) && value == 1
}

fn mouse_shortcuts_enabled(mode: Mode) -> bool {
    mode == Mode::Mouse
}

fn handle_mouse_key(
    code: KeyCode,
    value: i32,
    controls: &mut Buttons,
    mouse: &mut VirtualDevice,
    keyboard: &mut VirtualDevice,
    hat_dpad: bool,
    bindings: &Bindings,
) -> io::Result<()> {
    match code {
        KeyCode::BTN_SELECT | KeyCode::BTN_START => {
            if let Some(action) = controls.update_start_back(code, value) {
                match action {
                    StartBackAction::Escape => emit_key_tap(keyboard, KeyCode::KEY_ESC)?,
                    StartBackAction::Enter => emit_key_tap(keyboard, KeyCode::KEY_ENTER)?,
                    StartBackAction::SuperQ => emit_start_back_shortcut(keyboard)?,
                }
            }
            return Ok(());
        }
        KeyCode::BTN_THUMBL if value == 1 => {
            controls.precision_lock = !controls.precision_lock;
            println!("Precision lock: {}", controls.precision_lock);
        }
        KeyCode::BTN_THUMBR if value == 1 => {
            controls.fast_lock = !controls.fast_lock;
            println!("Fast lock: {}", controls.fast_lock);
        }
        KeyCode::BTN_TL if value == 1 => emit_shortcut(keyboard, &bindings.lb)?,
        KeyCode::BTN_TR if value == 1 => emit_shortcut(keyboard, &bindings.rb)?,
        _ => {
            if !hat_dpad && let Some(direction) = controls.update_dpad_button(code, value) {
                handle_dpad(direction, controls, keyboard, bindings)?;
                return Ok(());
            }
            if let Some((mouse_button, state)) = controls.update(code, value) {
                mouse.emit(&[InputEvent::new_now(EventType::KEY.0, mouse_button.0, state)])?;
            }
        }
    }
    Ok(())
}

fn handle_dpad(
    direction: Direction,
    controls: &mut Buttons,
    keyboard: &mut VirtualDevice,
    bindings: &Bindings,
) -> io::Result<()> {
    if controls.back_down {
        controls.back_used = true;
        emit_key_tap(keyboard, direction.back_key())?;
    } else {
        emit_shortcut(keyboard, dpad_binding(bindings, direction))?;
    }
    Ok(())
}

fn emit_shortcut(keyboard: &mut VirtualDevice, shortcut: &Shortcut) -> io::Result<()> {
    let events: Vec<_> = shortcut
        .events()
        .into_iter()
        .map(|(key, value)| InputEvent::new_now(EventType::KEY.0, key.0, value))
        .collect();
    keyboard.emit(&events)
}

fn emit_start_back_shortcut(keyboard: &mut VirtualDevice) -> io::Result<()> {
    emit_shortcut(keyboard, &start_back_shortcut())
}

fn start_back_shortcut() -> Shortcut {
    Shortcut::parse("Super+Q").expect("built-in Start+Back shortcut")
}

fn emit_key_tap(keyboard: &mut VirtualDevice, key: KeyCode) -> io::Result<()> {
    keyboard.emit(&[
        InputEvent::new_now(EventType::KEY.0, key.0, 1),
        InputEvent::new_now(EventType::KEY.0, key.0, 0),
    ])
}

fn trigger_binding(bindings: &Bindings, axis: AbsoluteAxisCode) -> Option<&Shortcut> {
    match axis {
        AbsoluteAxisCode::ABS_Z => Some(&bindings.lt),
        AbsoluteAxisCode::ABS_RZ => Some(&bindings.rt),
        _ => None,
    }
}

fn dpad_binding(bindings: &Bindings, direction: Direction) -> &Shortcut {
    match direction {
        Direction::Up => &bindings.dpad_up,
        Direction::Down => &bindings.dpad_down,
        Direction::Left => &bindings.dpad_left,
        Direction::Right => &bindings.dpad_right,
    }
}

#[derive(Clone, Copy)]
struct AxisState {
    minimum: i32,
    maximum: i32,
    value: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

impl AxisState {
    fn neutral_value(self, code: AbsoluteAxisCode) -> i32 {
        match code {
            AbsoluteAxisCode::ABS_Z
            | AbsoluteAxisCode::ABS_RZ
            | AbsoluteAxisCode::ABS_THROTTLE
            | AbsoluteAxisCode::ABS_GAS
            | AbsoluteAxisCode::ABS_BRAKE => self.minimum,
            AbsoluteAxisCode::ABS_HAT0X
            | AbsoluteAxisCode::ABS_HAT0Y
            | AbsoluteAxisCode::ABS_HAT1X
            | AbsoluteAxisCode::ABS_HAT1Y
            | AbsoluteAxisCode::ABS_HAT2X
            | AbsoluteAxisCode::ABS_HAT2Y
            | AbsoluteAxisCode::ABS_HAT3X
            | AbsoluteAxisCode::ABS_HAT3Y => 0.clamp(self.minimum, self.maximum),
            _ => ((self.minimum as i64 + self.maximum as i64) / 2) as i32,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Controller,
    Mouse,
}

impl Mode {
    fn toggled(self) -> Self {
        match self {
            Self::Controller => Self::Mouse,
            Self::Mouse => Self::Controller,
        }
    }
}

#[derive(Default)]
struct GuideHold {
    started_at: Option<Instant>,
    last_event_at: Option<Instant>,
    is_down: bool,
    consumed: bool,
    second_press_at: Option<Instant>,
}

impl GuideHold {
    fn press(&mut self, now: Instant) -> bool {
        let new_press = self.started_at.is_none()
            || self
                .last_event_at
                .is_some_and(|last_event| now.duration_since(last_event) > GUIDE_DEBOUNCE);
        if new_press {
            self.started_at = Some(now);
            self.consumed = false;
            self.second_press_at = None;
        } else if !self.is_down && self.second_press_at.is_none() {
            self.second_press_at = Some(now);
        }
        self.is_down = true;
        self.last_event_at = Some(now);
        new_press
    }

    fn toggle_due(&mut self, now: Instant) -> bool {
        let signal_active = self.is_down
            || self
                .last_event_at
                .is_some_and(|last_event| now.duration_since(last_event) <= GUIDE_DEBOUNCE);
        if signal_active
            && !self.consumed
            && self
                .started_at
                .is_some_and(|pressed_at| now.duration_since(pressed_at) >= MODE_HOLD)
        {
            self.consumed = true;
            true
        } else {
            false
        }
    }

    fn release(&mut self, now: Instant) {
        if self.is_down {
            self.is_down = false;
            self.last_event_at = Some(now);
        }
    }

    fn settle(&mut self, now: Instant) -> Option<GuideTap> {
        let quiet = !self.is_down
            && self
                .last_event_at
                .is_some_and(|last_event| now.duration_since(last_event) >= GUIDE_DEBOUNCE);
        if !quiet {
            return None;
        }
        let tap = if self.consumed {
            None
        } else {
            self.started_at.map(|pressed_at| GuideTap {
                pressed_at,
                second_press_at: self.second_press_at,
            })
        };
        *self = Self::default();
        tap
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct GuideTap {
    pressed_at: Instant,
    second_press_at: Option<Instant>,
}

#[derive(Default)]
struct GuideTapTracker {
    pending_tap_at: Option<Instant>,
    second_tap_started_at: Option<Instant>,
}

impl GuideTapTracker {
    fn press(&mut self, now: Instant) {
        self.second_tap_started_at = self
            .pending_tap_at
            .filter(|pending| now.duration_since(*pending) <= GUIDE_DOUBLE_TAP_WINDOW)
            .map(|_| now);
    }

    fn record_tap(&mut self, tap: GuideTap) -> bool {
        let same_gesture_double = tap.second_press_at.is_some_and(|second_press| {
            second_press.duration_since(tap.pressed_at) <= GUIDE_DOUBLE_TAP_WINDOW
        });
        let next_gesture_double = self.pending_tap_at.is_some_and(|pending| {
            tap.pressed_at.duration_since(pending) <= GUIDE_DOUBLE_TAP_WINDOW
        });
        let started_candidate_double = self.second_tap_started_at.is_some_and(|second_press| {
            self.pending_tap_at.is_some_and(|pending| {
                second_press.duration_since(pending) <= GUIDE_DOUBLE_TAP_WINDOW
            })
        });
        let double_tap = same_gesture_double || next_gesture_double || started_candidate_double;
        if double_tap {
            *self = Self::default();
            true
        } else {
            self.pending_tap_at = Some(tap.pressed_at);
            self.second_tap_started_at = None;
            false
        }
    }

    fn cancel_pending(&mut self) {
        *self = Self::default();
    }

    fn single_tap_due(&mut self, now: Instant) -> bool {
        if self.second_tap_started_at.is_some() {
            return false;
        }
        if self
            .pending_tap_at
            .is_some_and(|pending| now.duration_since(pending) >= GUIDE_DOUBLE_TAP_WINDOW)
        {
            self.pending_tap_at = None;
            true
        } else {
            false
        }
    }
}

fn stick(
    axes: &HashMap<AbsoluteAxisCode, AxisState>,
    x_axis: AbsoluteAxisCode,
    y_axis: AbsoluteAxisCode,
) -> (f64, f64) {
    let Some(x) = axes.get(&x_axis) else {
        return (0.0, 0.0);
    };
    let Some(y) = axes.get(&y_axis) else {
        return (0.0, 0.0);
    };
    shape_stick(normalize_axis(*x), normalize_axis(*y))
}

fn normalize_axis(axis: AxisState) -> f64 {
    let center = (axis.minimum as f64 + axis.maximum as f64) / 2.0;
    let half_range = (axis.maximum as f64 - axis.minimum as f64) / 2.0;
    if half_range <= 0.0 {
        return 0.0;
    }
    ((axis.value as f64 - center) / half_range).clamp(-1.0, 1.0)
}

fn shape_stick(x: f64, y: f64) -> (f64, f64) {
    let magnitude = x.hypot(y).min(1.0);
    if magnitude <= DEADZONE {
        return (0.0, 0.0);
    }
    let response = ((magnitude - DEADZONE) / (1.0 - DEADZONE)).powi(2) / magnitude;
    (x * response, y * response)
}

fn take_whole(value: &mut f64) -> i32 {
    let whole = value.trunc() as i32;
    *value -= whole as f64;
    whole
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StartBackAction {
    Escape,
    Enter,
    SuperQ,
}

#[derive(Default)]
struct Buttons {
    left_bumper: bool,
    right_bumper: bool,
    held_mouse_buttons: HashSet<KeyCode>,
    precision_lock: bool,
    fast_lock: bool,
    back_down: bool,
    back_used: bool,
    start_down: bool,
    start_back_used: bool,
    hat_x: i32,
    hat_y: i32,
    dpad_buttons: HashSet<KeyCode>,
    left_trigger: bool,
    right_trigger: bool,
}

impl Buttons {
    fn update_start_back(&mut self, code: KeyCode, value: i32) -> Option<StartBackAction> {
        match (code, value) {
            (KeyCode::BTN_SELECT, 1) => {
                if self.back_down {
                    return None;
                }
                self.back_down = true;
                self.back_used = false;
                if self.start_down {
                    self.back_used = true;
                    self.start_back_used = true;
                    Some(StartBackAction::SuperQ)
                } else {
                    None
                }
            }
            (KeyCode::BTN_SELECT, 0) => {
                let action = (self.back_down && !self.back_used && !self.start_back_used)
                    .then_some(StartBackAction::Escape);
                self.back_down = false;
                if !self.start_down {
                    self.start_back_used = false;
                }
                action
            }
            (KeyCode::BTN_START, 1) => {
                if self.start_down {
                    return None;
                }
                self.start_down = true;
                if self.back_down {
                    self.back_used = true;
                    self.start_back_used = true;
                    Some(StartBackAction::SuperQ)
                } else {
                    None
                }
            }
            (KeyCode::BTN_START, 0) => {
                let action =
                    (self.start_down && !self.start_back_used).then_some(StartBackAction::Enter);
                self.start_down = false;
                if !self.back_down {
                    self.start_back_used = false;
                }
                action
            }
            _ => None,
        }
    }

    fn reset_start_back(&mut self) {
        self.back_down = false;
        self.back_used = false;
        self.start_down = false;
        self.start_back_used = false;
    }

    fn update(&mut self, code: KeyCode, value: i32) -> Option<(KeyCode, i32)> {
        let pressed = value != 0;
        match code {
            KeyCode::BTN_TL => self.left_bumper = pressed,
            KeyCode::BTN_TR => self.right_bumper = pressed,
            KeyCode::BTN_SOUTH => return self.mouse_button(KeyCode::BTN_LEFT, pressed),
            KeyCode::BTN_EAST => return self.mouse_button(KeyCode::BTN_RIGHT, pressed),
            KeyCode::BTN_NORTH => return self.mouse_button(KeyCode::BTN_MIDDLE, pressed),
            _ => {}
        }
        None
    }

    fn update_hat(&mut self, axis: AbsoluteAxisCode, value: i32) -> Option<Direction> {
        let value = value.signum();
        match axis {
            AbsoluteAxisCode::ABS_HAT0X if value != self.hat_x => {
                self.hat_x = value;
                match value {
                    -1 => Some(Direction::Left),
                    1 => Some(Direction::Right),
                    _ => None,
                }
            }
            AbsoluteAxisCode::ABS_HAT0Y if value != self.hat_y => {
                self.hat_y = value;
                match value {
                    -1 => Some(Direction::Up),
                    1 => Some(Direction::Down),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn update_dpad_button(&mut self, code: KeyCode, value: i32) -> Option<Direction> {
        let direction = match code {
            KeyCode::BTN_DPAD_UP => Direction::Up,
            KeyCode::BTN_DPAD_DOWN => Direction::Down,
            KeyCode::BTN_DPAD_LEFT => Direction::Left,
            KeyCode::BTN_DPAD_RIGHT => Direction::Right,
            _ => return None,
        };
        if value == 0 {
            self.dpad_buttons.remove(&code);
            None
        } else if self.dpad_buttons.insert(code) {
            Some(direction)
        } else {
            None
        }
    }

    fn update_trigger(&mut self, axis: AbsoluteAxisCode, pressed: bool) -> bool {
        let state = match axis {
            AbsoluteAxisCode::ABS_Z => &mut self.left_trigger,
            AbsoluteAxisCode::ABS_RZ => &mut self.right_trigger,
            _ => return false,
        };
        let rising = pressed && !*state;
        *state = pressed;
        rising
    }

    fn mouse_button(&mut self, button: KeyCode, pressed: bool) -> Option<(KeyCode, i32)> {
        if pressed {
            self.held_mouse_buttons.insert(button);
        } else {
            self.held_mouse_buttons.remove(&button);
        }
        Some((button, i32::from(pressed)))
    }

    fn release_all(&mut self) -> Vec<InputEvent> {
        self.left_bumper = false;
        self.right_bumper = false;
        self.precision_lock = false;
        self.fast_lock = false;
        self.back_down = false;
        self.back_used = false;
        self.hat_x = 0;
        self.hat_y = 0;
        self.dpad_buttons.clear();
        self.held_mouse_buttons
            .drain()
            .map(|button| InputEvent::new_now(EventType::KEY.0, button.0, 0))
            .collect()
    }

    fn speed_multiplier(&self) -> f64 {
        if self.left_bumper || self.precision_lock {
            0.3
        } else if self.right_bumper || self.fast_lock {
            2.0
        } else {
            1.0
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    fn back_key(self) -> KeyCode {
        match self {
            Self::Up => KeyCode::KEY_HOME,
            Self::Down => KeyCode::KEY_END,
            Self::Left => KeyCode::KEY_PAGEUP,
            Self::Right => KeyCode::KEY_PAGEDOWN,
        }
    }
}

fn trigger_pressed(axis: AxisState) -> bool {
    let range = axis.maximum - axis.minimum;
    range > 0 && (axis.value - axis.minimum) as f64 / range as f64 >= 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radial_deadzone_suppresses_center_noise() {
        assert_eq!(shape_stick(0.1, 0.1), (0.0, 0.0));
    }

    #[test]
    fn stick_response_reaches_full_range_at_edge() {
        assert_eq!(shape_stick(1.0, 0.0), (1.0, 0.0));
    }

    #[test]
    fn fractional_motion_accumulates_without_loss() {
        let mut remainder = 0.75;
        assert_eq!(take_whole(&mut remainder), 0);
        remainder += 0.5;
        assert_eq!(take_whole(&mut remainder), 1);
        assert_eq!(remainder, 0.25);
    }

    #[test]
    fn buttons_map_clicks_and_speed_modifiers() {
        let mut buttons = Buttons::default();
        assert_eq!(
            buttons.update(KeyCode::BTN_SOUTH, 1),
            Some((KeyCode::BTN_LEFT, 1))
        );
        assert_eq!(
            buttons.update(KeyCode::BTN_EAST, 0),
            Some((KeyCode::BTN_RIGHT, 0))
        );
        assert_eq!(
            buttons.update(KeyCode::BTN_NORTH, 1),
            Some((KeyCode::BTN_MIDDLE, 1))
        );
        buttons.update(KeyCode::BTN_TL, 1);
        assert_eq!(buttons.speed_multiplier(), 0.3);
        buttons.update(KeyCode::BTN_TR, 1);
        assert_eq!(buttons.speed_multiplier(), 0.3);
        buttons.update(KeyCode::BTN_TL, 0);
        assert_eq!(buttons.speed_multiplier(), 2.0);
        buttons.update(KeyCode::BTN_TR, 0);
        buttons.precision_lock = true;
        assert_eq!(buttons.speed_multiplier(), 0.3);
        buttons.fast_lock = true;
        assert_eq!(buttons.speed_multiplier(), 0.3);
        buttons.precision_lock = false;
        assert_eq!(buttons.speed_multiplier(), 2.0);
    }

    #[test]
    fn dpad_edges_produce_single_direction() {
        let mut buttons = Buttons::default();
        assert!(matches!(
            buttons.update_hat(AbsoluteAxisCode::ABS_HAT0X, -1),
            Some(Direction::Left)
        ));
        assert!(
            buttons
                .update_hat(AbsoluteAxisCode::ABS_HAT0X, -1)
                .is_none()
        );
        assert!(buttons.update_hat(AbsoluteAxisCode::ABS_HAT0X, 0).is_none());
        assert_eq!(
            dpad_binding(&Bindings::default(), Direction::Up).as_text(),
            "Super+Up"
        );
        assert_eq!(Direction::Up.back_key(), KeyCode::KEY_HOME);
        assert_eq!(Direction::Down.back_key(), KeyCode::KEY_END);
        assert_eq!(Direction::Left.back_key(), KeyCode::KEY_PAGEUP);
        assert_eq!(Direction::Right.back_key(), KeyCode::KEY_PAGEDOWN);
    }

    #[test]
    fn start_back_chord_sends_super_q_without_single_button_actions() {
        let mut buttons = Buttons::default();
        assert_eq!(buttons.update_start_back(KeyCode::BTN_START, 1), None);
        assert_eq!(
            buttons.update_start_back(KeyCode::BTN_SELECT, 1),
            Some(StartBackAction::SuperQ)
        );
        assert_eq!(buttons.update_start_back(KeyCode::BTN_START, 0), None);
        assert_eq!(buttons.update_start_back(KeyCode::BTN_SELECT, 0), None);

        assert_eq!(Shortcut::parse("Super+Q").unwrap().as_text(), "Super+Q");

        assert_eq!(buttons.update_start_back(KeyCode::BTN_SELECT, 1), None);
        assert_eq!(
            buttons.update_start_back(KeyCode::BTN_START, 1),
            Some(StartBackAction::SuperQ)
        );
        assert_eq!(buttons.update_start_back(KeyCode::BTN_SELECT, 0), None);
        assert_eq!(buttons.update_start_back(KeyCode::BTN_START, 0), None);
    }

    #[test]
    fn virtual_keyboard_advertises_start_back_shortcut_keys() {
        let keys = keyboard_key_codes(&Bindings::default());
        assert!(keys.contains(KeyCode::KEY_LEFTMETA));
        assert!(keys.contains(KeyCode::KEY_Q));
    }

    #[test]
    fn start_and_back_single_taps_keep_enter_and_escape_actions() {
        let mut buttons = Buttons::default();
        assert_eq!(buttons.update_start_back(KeyCode::BTN_START, 1), None);
        assert_eq!(
            buttons.update_start_back(KeyCode::BTN_START, 0),
            Some(StartBackAction::Enter)
        );
        assert_eq!(buttons.update_start_back(KeyCode::BTN_SELECT, 1), None);
        assert_eq!(
            buttons.update_start_back(KeyCode::BTN_SELECT, 0),
            Some(StartBackAction::Escape)
        );
    }

    #[test]
    fn x_button_toggles_osk_only_in_mouse_mode() {
        assert!(is_osk_toggle_button(Mode::Mouse, KeyCode::BTN_WEST));
        assert!(is_osk_toggle_press(Mode::Mouse, KeyCode::BTN_WEST, 1));
        assert!(!is_osk_toggle_press(Mode::Mouse, KeyCode::BTN_WEST, 0));
        assert!(!is_osk_toggle_press(Mode::Mouse, KeyCode::BTN_WEST, 2));
        assert!(!is_osk_toggle_button(Mode::Controller, KeyCode::BTN_WEST));
        assert!(!is_osk_toggle_button(Mode::Mouse, KeyCode::BTN_NORTH));
    }

    #[test]
    fn dpad_niri_shortcut_presses_and_releases_super_with_arrow() {
        let events = Shortcut::parse("Super+Left").unwrap().events();
        assert_eq!(
            events,
            vec![
                (KeyCode::KEY_LEFTMETA, 1),
                (KeyCode::KEY_LEFT, 1),
                (KeyCode::KEY_LEFT, 0),
                (KeyCode::KEY_LEFTMETA, 0),
            ]
        );
    }

    #[test]
    fn trigger_edges_fire_once_and_precision_lock_wins() {
        let mut buttons = Buttons::default();
        assert!(buttons.update_trigger(AbsoluteAxisCode::ABS_Z, true));
        assert!(!buttons.update_trigger(AbsoluteAxisCode::ABS_Z, true));
        assert!(!buttons.update_trigger(AbsoluteAxisCode::ABS_Z, false));
        let bindings = Bindings::default();
        assert_eq!(
            trigger_binding(&bindings, AbsoluteAxisCode::ABS_Z)
                .unwrap()
                .as_text(),
            "Super+R"
        );
        assert_eq!(
            trigger_binding(&bindings, AbsoluteAxisCode::ABS_RZ)
                .unwrap()
                .as_text(),
            "Super+F"
        );
        assert_eq!(bindings.lb.as_text(), "Super+S");
        assert_eq!(bindings.rb.as_text(), "Super+A");
        buttons.precision_lock = true;
        buttons.fast_lock = true;
        assert_eq!(buttons.speed_multiplier(), 0.3);
    }

    #[test]
    fn short_guide_press_is_detected_after_debounce() {
        let start = Instant::now();
        let mut guide = GuideHold::default();
        assert!(guide.press(start));
        guide.release(start + FRAME_INTERVAL);
        assert!(!guide.toggle_due(start + GUIDE_DEBOUNCE));
        assert_eq!(guide.settle(start + GUIDE_DEBOUNCE - FRAME_INTERVAL), None);
        let tap = guide
            .settle(start + GUIDE_DEBOUNCE + FRAME_INTERVAL)
            .expect("released short press");
        assert_eq!(tap.pressed_at, start);
        assert_eq!(tap.second_press_at, None);
    }

    #[test]
    fn repeated_short_guide_signals_count_as_one_hold() {
        let start = Instant::now();
        let mut guide = GuideHold::default();
        assert!(guide.press(start));
        for pulse in 1..=14 {
            let pressed_at = start + Duration::from_millis(pulse * 200);
            guide.release(pressed_at - Duration::from_millis(100));
            assert!(!guide.press(pressed_at));
        }
        guide.release(start + Duration::from_millis(2_950));
        assert!(guide.toggle_due(start + MODE_HOLD));
        assert_eq!(guide.settle(start + MODE_HOLD + GUIDE_DEBOUNCE), None);
    }

    #[test]
    fn steady_guide_hold_toggles_once() {
        let start = Instant::now();
        let mut guide = GuideHold::default();
        guide.press(start);
        assert!(guide.toggle_due(start + MODE_HOLD));
        assert!(!guide.toggle_due(start + MODE_HOLD + FRAME_INTERVAL));
        guide.release(start + MODE_HOLD + FRAME_INTERVAL);
        assert_eq!(guide.settle(start + MODE_HOLD + GUIDE_DEBOUNCE), None);
    }

    #[test]
    fn two_guide_pulses_register_as_double_tap() {
        let start = Instant::now();
        let mut guide = GuideHold::default();
        guide.press(start);
        guide.release(start + FRAME_INTERVAL);
        assert!(!guide.press(start + FRAME_INTERVAL * 2));
        guide.release(start + FRAME_INTERVAL * 3);
        let tap = guide
            .settle(start + GUIDE_DEBOUNCE + FRAME_INTERVAL * 3)
            .expect("two presses");
        assert_eq!(tap.pressed_at, start);
        assert_eq!(tap.second_press_at, Some(start + FRAME_INTERVAL * 2));
    }

    #[test]
    fn guide_tap_tracker_measures_double_tap_from_press_times() {
        let start = Instant::now();
        let mut tracker = GuideTapTracker::default();
        assert!(!tracker.record_tap(GuideTap {
            pressed_at: start,
            second_press_at: None,
        }));
        assert!(!tracker.single_tap_due(start + GUIDE_DOUBLE_TAP_WINDOW - FRAME_INTERVAL));
        tracker.press(start + GUIDE_DOUBLE_TAP_WINDOW - FRAME_INTERVAL);
        assert!(tracker.record_tap(GuideTap {
            pressed_at: start + GUIDE_DOUBLE_TAP_WINDOW - FRAME_INTERVAL,
            second_press_at: None,
        }));
        assert!(!tracker.single_tap_due(start + GUIDE_DOUBLE_TAP_WINDOW + GUIDE_DEBOUNCE));
    }

    #[test]
    fn delayed_second_guide_press_never_becomes_screenshot() {
        let start = Instant::now();
        let mut tracker = GuideTapTracker::default();
        assert!(!tracker.record_tap(GuideTap {
            pressed_at: start,
            second_press_at: None,
        }));
        tracker.press(start + GUIDE_DOUBLE_TAP_WINDOW + Duration::from_secs(10));
        assert!(!tracker.record_tap(GuideTap {
            pressed_at: start + GUIDE_DOUBLE_TAP_WINDOW + Duration::from_secs(10),
            second_press_at: None,
        }));
    }

    #[test]
    fn single_guide_press_times_out_as_super_tab() {
        let start = Instant::now();
        let mut tracker = GuideTapTracker::default();
        assert!(!tracker.record_tap(GuideTap {
            pressed_at: start,
            second_press_at: None,
        }));
        assert!(!tracker.single_tap_due(start + GUIDE_DOUBLE_TAP_WINDOW - FRAME_INTERVAL));
        assert!(tracker.single_tap_due(start + GUIDE_DOUBLE_TAP_WINDOW));
    }

    #[test]
    fn mode_toggle_cycles_between_controller_and_mouse() {
        assert_eq!(Mode::Controller.toggled(), Mode::Mouse);
        assert_eq!(Mode::Mouse.toggled(), Mode::Controller);
        assert!(!mouse_shortcuts_enabled(Mode::Controller));
        assert!(mouse_shortcuts_enabled(Mode::Mouse));
    }

    #[test]
    fn releasing_mouse_buttons_clears_click_state() {
        let mut buttons = Buttons::default();
        assert_eq!(
            buttons.update(KeyCode::BTN_SOUTH, 1),
            Some((KeyCode::BTN_LEFT, 1))
        );
        let releases = buttons.release_all();
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].code(), KeyCode::BTN_LEFT.0);
        assert_eq!(releases[0].value(), 0);
        assert!(buttons.release_all().is_empty());
    }
}
