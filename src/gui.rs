use crate::bindings::{Bindings, Shortcut};
use evdev::{Device, enumerate};
use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow};
use ksni::blocking::TrayMethods;
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

const APPLICATION_ID: &str = "io.github.niripad.NiriPad";
const XBOX_VENDOR: u16 = 0x045e;
const XBOX_360_PRODUCT: u16 = 0x028e;

#[derive(Clone)]
struct Controller {
    path: PathBuf,
    label: String,
}

struct WindowState {
    child: Option<Child>,
    wait_error_reported: bool,
}

struct TimeoutArgs {
    receiver: Receiver<String>,
    tray_receiver: Receiver<TrayAction>,
    tray: Option<ksni::blocking::Handle<NiriPadTray>>,
    sender: Sender<String>,
    app: Application,
    window: ApplicationWindow,
    state: Rc<RefCell<WindowState>>,
    status: gtk4::Label,
    button: gtk4::Button,
    buffer: gtk4::TextBuffer,
}

#[derive(Clone, Copy)]
enum TrayAction {
    ShowWindow,
    Quit,
}

struct NiriPadTray {
    active: bool,
    status: String,
    sender: Sender<TrayAction>,
}

impl ksni::Tray for NiriPadTray {
    fn id(&self) -> String {
        APPLICATION_ID.to_string()
    }

    fn title(&self) -> String {
        "NiriPad".to_string()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![tray_icon(self.active)]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            icon_name: String::new(),
            icon_pixmap: vec![tray_icon(self.active)],
            title: "NiriPad".to_string(),
            description: self.status.clone(),
        }
    }

    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        let _ = self.sender.send(TrayAction::ShowWindow);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;

        let open_sender = self.sender.clone();
        let quit_sender = self.sender.clone();
        vec![
            StandardItem {
                label: "Open NiriPad".to_string(),
                icon_name: "input-gaming".to_string(),
                activate: Box::new(move |_, _| {
                    let _ = open_sender.send(TrayAction::ShowWindow);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit NiriPad".to_string(),
                icon_name: "application-exit".to_string(),
                activate: Box::new(move |_, _| {
                    let _ = quit_sender.send(TrayAction::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

fn tray_icon(active: bool) -> ksni::Icon {
    const PIXELS: [&str; 16] = [
        "................",
        ".....######.....",
        "...##########...",
        "..############..",
        ".##############.",
        ".##############.",
        ".##.########.##.",
        ".##.########.##.",
        ".##############.",
        "..###.####.###..",
        "...##.####.##...",
        "....########....",
        ".....######.....",
        "......####......",
        "................",
        "................",
    ];
    let color = if active {
        [255, 169, 223, 69]
    } else {
        [255, 113, 128, 112]
    };
    let mut data = Vec::with_capacity(16 * 16 * 4);
    for row in PIXELS {
        for pixel in row.bytes() {
            if pixel == b'#' {
                data.extend_from_slice(&color);
            } else {
                data.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    ksni::Icon {
        width: 16,
        height: 16,
        data,
    }
}

pub fn run_gui(show_window_on_start: bool) {
    let app = Application::builder()
        .application_id(APPLICATION_ID)
        .build();
    app.connect_activate(move |app| {
        if let Some(window) = app.windows().first() {
            window.present();
        } else {
            build_window(app, show_window_on_start);
        }
    });
    app.run_with_args(&["niripad"]);
}

fn build_window(app: &Application, show_window_on_start: bool) {
    install_theme();
    let (sender, receiver) = mpsc::channel::<String>();
    let (tray_sender, tray_receiver) = mpsc::channel::<TrayAction>();
    let state = Rc::new(RefCell::new(WindowState {
        child: None,
        wait_error_reported: false,
    }));

    let window = ApplicationWindow::builder()
        .application(app)
        .title("NiriPad")
        .default_width(760)
        .default_height(700)
        .build();
    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 20);
    root.set_margin_top(24);
    root.set_margin_bottom(24);
    root.set_margin_start(24);
    root.set_margin_end(24);
    root.add_css_class("app-shell");
    window.set_child(Some(&root));

    let masthead = gtk4::Box::new(gtk4::Orientation::Horizontal, 14);
    masthead.set_valign(gtk4::Align::Center);
    let brand_mark = gtk4::Label::new(Some("NP"));
    brand_mark.add_css_class("brand-mark");
    masthead.append(&brand_mark);
    let brand_text = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    let title = gtk4::Label::new(Some("NiriPad"));
    title.add_css_class("app-title");
    title.set_halign(gtk4::Align::Start);
    let subtitle = gtk4::Label::new(Some("PIXEL-READY CONTROLLER DECK"));
    subtitle.add_css_class("eyebrow");
    subtitle.set_halign(gtk4::Align::Start);
    brand_text.append(&title);
    brand_text.append(&subtitle);
    brand_text.set_hexpand(true);
    masthead.append(&brand_text);
    let quit_button = gtk4::Button::with_label("QUIT");
    quit_button.add_css_class("destructive-action");
    quit_button.set_tooltip_text(Some("Stop controller runtime and exit NiriPad"));
    masthead.append(&quit_button);
    root.append(&masthead);

    let pages = gtk4::Notebook::new();
    pages.set_vexpand(true);
    pages.add_css_class("page-switcher");
    root.append(&pages);

    let controls_page = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    controls_page.set_margin_top(18);
    controls_page.add_css_class("page-content");
    let (device_panel, device_content) = section(
        "INPUT DEVICE",
        Some("Choose the controller connected to this session."),
    );
    let device_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let device_label = gtk4::Label::new(Some("Controller"));
    device_label.add_css_class("field-label");
    device_label.set_halign(gtk4::Align::Start);
    let device_model = gtk4::StringList::new(&[]);
    let device_picker = gtk4::DropDown::new(Some(device_model.clone()), None::<gtk4::Expression>);
    device_picker.set_hexpand(true);
    let refresh = gtk4::Button::with_label("SCAN");
    refresh.add_css_class("quiet-action");
    device_row.append(&device_label);
    device_row.append(&device_picker);
    device_row.append(&refresh);
    device_content.append(&device_row);
    controls_page.append(&device_panel);

    let (runtime_panel, runtime_content) = section(
        "RUNTIME",
        Some("Close hides NiriPad; QUIT stops app + controller runtime."),
    );
    let action_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let start_stop = gtk4::Button::with_label("Start");
    start_stop.add_css_class("suggested-action");
    start_stop.add_css_class("start-action");
    let mode_status = gtk4::Label::new(Some("Stopped"));
    mode_status.add_css_class("status-value");
    mode_status.set_halign(gtk4::Align::Start);
    mode_status.set_hexpand(true);
    action_row.set_valign(gtk4::Align::Center);
    action_row.append(&mode_status);
    action_row.append(&start_stop);
    runtime_content.append(&action_row);
    controls_page.append(&runtime_panel);

    let (activity_panel, activity_content) =
        section("ACTIVITY", Some("Recent controller and runtime messages."));
    let log = gtk4::TextView::new();
    log.set_editable(false);
    log.set_cursor_visible(false);
    log.set_monospace(true);
    log.set_wrap_mode(gtk4::WrapMode::WordChar);
    log.add_css_class("activity-log");
    let log_scroll = gtk4::ScrolledWindow::builder()
        .min_content_height(150)
        .vexpand(true)
        .child(&log)
        .build();
    activity_content.append(&log_scroll);
    controls_page.append(&activity_panel);
    pages.append_page(&controls_page, Some(&gtk4::Label::new(Some("CONTROL"))));

    let mapping_page = gtk4::Box::new(gtk4::Orientation::Vertical, 16);
    mapping_page.set_margin_top(18);
    mapping_page.add_css_class("page-content");
    let (mapping_panel, mapping_content) = section(
        "SHORTCUT MAPPINGS",
        Some("Set keyboard shortcuts sent by each controller input."),
    );
    let mapping_help = gtk4::Label::new(Some("SYNTAX  Super+Tab   Ctrl+Shift+P   Super+Left"));
    mapping_help.add_css_class("helper-text");
    mapping_help.set_halign(gtk4::Align::Start);
    mapping_content.append(&mapping_help);

    let grid = gtk4::Grid::new();
    grid.set_row_spacing(10);
    grid.set_column_spacing(18);
    grid.add_css_class("mapping-grid");
    let mapping_fields = [
        ("guide_tap", "Xbox tap"),
        ("guide_double_tap", "Xbox double tap"),
        ("lb", "LB"),
        ("rb", "RB"),
        ("lt", "L2 / LT"),
        ("rt", "R2 / RT"),
        ("dpad_up", "D-pad up"),
        ("dpad_down", "D-pad down"),
        ("dpad_left", "D-pad left"),
        ("dpad_right", "D-pad right"),
    ];
    let mut entries = Vec::new();
    for (row, (key, title)) in mapping_fields.iter().enumerate() {
        let label = gtk4::Label::new(Some(title));
        label.add_css_class("field-label");
        label.set_halign(gtk4::Align::Start);
        let entry = gtk4::Entry::new();
        entry.add_css_class("shortcut-entry");
        entry.set_hexpand(true);
        entry.set_placeholder_text(Some("e.g. Super+Tab"));
        grid.attach(&label, 0, row as i32, 1, 1);
        grid.attach(&entry, 1, row as i32, 1, 1);
        entries.push((*key, entry));
    }
    mapping_content.append(&grid);
    let mapping_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .child(&mapping_panel)
        .build();
    mapping_page.append(&mapping_scroll);

    let mapping_actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let save_bindings = gtk4::Button::with_label("SAVE SHORTCUTS");
    save_bindings.add_css_class("suggested-action");
    let reset_bindings = gtk4::Button::with_label("RESET DEFAULTS");
    reset_bindings.add_css_class("quiet-action");
    mapping_actions.append(&save_bindings);
    mapping_actions.append(&reset_bindings);
    mapping_page.append(&mapping_actions);
    let binding_status =
        gtk4::Label::new(Some("Stop and restart NiriPad to apply saved shortcuts."));
    binding_status.add_css_class("helper-text");
    binding_status.set_halign(gtk4::Align::Start);
    mapping_page.append(&binding_status);
    pages.append_page(&mapping_page, Some(&gtk4::Label::new(Some("SHORTCUTS"))));

    let loaded_bindings = Bindings::load();
    match loaded_bindings {
        Ok(bindings) => {
            for (key, entry) in &entries {
                if let Some(shortcut) = bindings.binding(key) {
                    entry.set_text(&shortcut.as_text());
                }
            }
        }
        Err(error) => {
            let defaults = Bindings::default();
            for (key, entry) in &entries {
                if let Some(shortcut) = defaults.binding(key) {
                    entry.set_text(&shortcut.as_text());
                }
            }
            binding_status.set_text(&format!("Cannot load shortcuts: {error}"));
        }
    }

    let controller_list = Rc::new(RefCell::new(Vec::new()));
    refresh_devices(
        &device_picker,
        &device_model,
        &controller_list,
        &state,
        &mode_status,
    );

    {
        let device_picker = device_picker.clone();
        let device_model = device_model.clone();
        let controller_list = controller_list.clone();
        let state = state.clone();
        let mode_status = mode_status.clone();
        refresh.connect_clicked(move |_| {
            refresh_devices(
                &device_picker,
                &device_model,
                &controller_list,
                &state,
                &mode_status,
            );
        });
    }

    {
        let state = state.clone();
        let controller_list = controller_list.clone();
        let device_picker = device_picker.clone();
        let mode_status = mode_status.clone();
        let start_stop = start_stop.clone();
        let sender = sender.clone();
        start_stop.connect_clicked(move |button| {
            if state.borrow().child.is_some() {
                stop_runtime(&state, button, &mode_status, &sender);
                return;
            }
            let index = device_picker.selected() as usize;
            let controller_path = {
                let controllers = controller_list.borrow();
                let Some(controller) = controllers.get(index) else {
                    mode_status.set_text("Select a connected Xbox 360 controller");
                    return;
                };
                controller.path.clone()
            };
            let executable = match std::env::current_exe() {
                Ok(executable) => executable,
                Err(error) => {
                    mode_status.set_text(&format!("Cannot locate NiriPad: {error}"));
                    return;
                }
            };
            let mut command = Command::new(executable);
            command
                .arg("--run")
                .arg(controller_path)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .process_group(0);
            let child = command.spawn();
            match child {
                Ok(mut child) => {
                    if let Some(stdout) = child.stdout.take() {
                        forward_output(stdout, sender.clone(), "out");
                    }
                    if let Some(stderr) = child.stderr.take() {
                        forward_output(stderr, sender.clone(), "err");
                    }
                    state.borrow_mut().child = Some(child);
                    state.borrow_mut().wait_error_reported = false;
                    button.set_label("Stop");
                    button.remove_css_class("suggested-action");
                    button.add_css_class("destructive-action");
                    button.remove_css_class("start-action");
                    mode_status.set_text("Starting");
                }
                Err(error) => mode_status.set_text(&format!("Could not start: {error}")),
            }
        });
    }

    {
        let entries = entries.clone();
        let binding_status = binding_status.clone();
        save_bindings.connect_clicked(move |_| {
            let mut updated = Bindings::default();
            for (name, entry) in &entries {
                let shortcut = match Shortcut::parse(entry.text().as_str()) {
                    Ok(shortcut) => shortcut,
                    Err(error) => {
                        binding_status.set_text(&error);
                        return;
                    }
                };
                *updated.binding_mut(name).expect("known mapping field") = shortcut;
            }
            match updated.save() {
                Ok(()) => {
                    binding_status.set_text("Saved. Stop and restart NiriPad to apply shortcuts.");
                }
                Err(error) => {
                    binding_status.set_text(&format!("Could not save shortcuts: {error}"));
                }
            }
        });
    }

    {
        let entries = entries.clone();
        let binding_status = binding_status.clone();
        reset_bindings.connect_clicked(move |_| {
            let defaults = Bindings::default();
            for (name, entry) in &entries {
                if let Some(shortcut) = defaults.binding(name) {
                    entry.set_text(&shortcut.as_text());
                }
            }
            binding_status.set_text("Defaults loaded; save to write config.");
        });
    }

    window.connect_close_request(|window| {
        window.set_visible(false);
        gtk4::glib::Propagation::Stop
    });

    {
        let state = state.clone();
        let start_stop = start_stop.clone();
        let mode_status = mode_status.clone();
        let sender = sender.clone();
        let app = app.clone();
        quit_button.connect_clicked(move |_| {
            if state.borrow().child.is_some() {
                stop_runtime(&state, &start_stop, &mode_status, &sender);
            }
            app.quit();
        });
    }

    {
        let state = state.clone();
        let mode_status = mode_status.clone();
        let start_stop = start_stop.clone();
        let log_buffer = log.buffer();
        let tray = match (NiriPadTray {
            active: false,
            status: "Stopped".to_string(),
            sender: tray_sender,
        })
        .spawn()
        {
            Ok(tray) => Some(tray),
            Err(error) => {
                let mut end = log_buffer.end_iter();
                log_buffer.insert(&mut end, &format!("System tray unavailable: {error}\n"));
                None
            }
        };
        glib_timeout(TimeoutArgs {
            receiver,
            tray_receiver,
            tray,
            sender: sender.clone(),
            app: app.clone(),
            window: window.clone(),
            state,
            status: mode_status,
            button: start_stop,
            buffer: log_buffer,
        });
    }

    if show_window_on_start {
        window.present();
    } else {
        start_stop.emit_clicked();
    }
}

fn install_theme() {
    let provider = gtk4::CssProvider::new();
    provider.load_from_data(
        r#"
        * {
            font-family: monospace;
        }
        window {
            background-color: #101510;
            color: #e5ecdf;
        }
        .app-shell {
            background-color: #101510;
        }
        .brand-mark {
            min-width: 52px;
            min-height: 52px;
            padding: 4px;
            background-color: #a9df45;
            color: #17210e;
            font-size: 20px;
            font-weight: 900;
        }
        .app-title {
            color: #eff5e9;
            font-size: 26px;
            font-weight: 800;
        }
        .eyebrow {
            color: #8b9b86;
            font-size: 10px;
            font-weight: 700;
            letter-spacing: 1px;
        }
        notebook > header {
            background-color: transparent;
            border-bottom: 2px solid #29382d;
        }
        notebook tab {
            min-width: 100px;
            padding: 10px 14px;
            color: #8b9b86;
            font-size: 11px;
            font-weight: 700;
        }
        notebook tab:checked {
            background-color: #18211a;
            color: #b8eb62;
            border: 2px solid #354a39;
            border-bottom-color: #18211a;
        }
        .panel {
            background-color: #18211a;
            border: 2px solid #354a39;
            border-radius: 0;
        }
        .panel-title {
            color: #dce8d4;
            font-size: 12px;
            font-weight: 800;
            letter-spacing: 1px;
        }
        .panel-description,
        .helper-text {
            color: #8b9b86;
            font-size: 11px;
        }
        .field-label {
            color: #cad5c3;
            font-size: 12px;
        }
        .status-value {
            color: #b8eb62;
            font-size: 13px;
            font-weight: 700;
        }
        button {
            min-height: 38px;
            padding: 0 14px;
            background-color: #232f25;
            color: #e5ecdf;
            border: 2px solid #435845;
            border-radius: 0;
            font-size: 11px;
            font-weight: 800;
        }
        button:hover {
            background-color: #2e3c30;
            border-color: #76935e;
        }
        button.suggested-action {
            background-color: #a9df45;
            color: #17210e;
            border-color: #a9df45;
        }
        button.suggested-action:hover {
            background-color: #c0f06a;
        }
        button.destructive-action {
            background-color: #a64239;
            color: #fff0e9;
            border-color: #d05c4d;
        }
        button.quiet-action {
            background-color: #18211a;
            color: #b8c5b2;
        }
        button.start-action {
            min-width: 120px;
        }
        entry,
        dropdown > button {
            min-height: 36px;
            background-color: #101711;
            color: #e5ecdf;
            border: 2px solid #354a39;
            border-radius: 0;
            padding: 0 10px;
            caret-color: #b8eb62;
        }
        entry:focus,
        dropdown > button:focus {
            border-color: #a9df45;
        }
        textview,
        textview text {
            background-color: #101711;
            color: #c7d4c0;
        }
        scrolledwindow {
            background-color: #101711;
            border: 2px solid #29382d;
        }
        "#,
    );
    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn section(title: &str, description: Option<&str>) -> (gtk4::Frame, gtk4::Box) {
    let panel = gtk4::Frame::new(None);
    panel.add_css_class("panel");
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    content.set_margin_top(14);
    content.set_margin_bottom(14);
    content.set_margin_start(14);
    content.set_margin_end(14);

    let heading = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let title = gtk4::Label::new(Some(title));
    title.add_css_class("panel-title");
    title.set_halign(gtk4::Align::Start);
    heading.append(&title);
    if let Some(description) = description {
        let description = gtk4::Label::new(Some(description));
        description.add_css_class("panel-description");
        description.set_halign(gtk4::Align::Start);
        heading.append(&description);
    }
    content.append(&heading);
    panel.set_child(Some(&content));
    (panel, content)
}

fn refresh_devices(
    picker: &gtk4::DropDown,
    model: &gtk4::StringList,
    list: &Rc<RefCell<Vec<Controller>>>,
    state: &Rc<RefCell<WindowState>>,
    status: &gtk4::Label,
) {
    let controllers: Vec<_> = enumerate()
        .filter_map(|(path, device)| {
            let id = device.input_id();
            (id.vendor() == XBOX_VENDOR
                && id.product() == XBOX_360_PRODUCT
                && !device
                    .name()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains("niripad"))
            .then(|| controller_entry(path, device))
        })
        .collect();
    model.splice(
        0,
        model.n_items(),
        &controllers
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
    );
    list.replace(controllers);
    picker.set_selected(0);
    if list.borrow().is_empty() {
        status.set_text("No Xbox 360 controller detected");
    } else if state.borrow().child.is_none() {
        status.set_text("Stopped");
    }
}

fn controller_entry(path: PathBuf, device: Device) -> Controller {
    let name = device.name().unwrap_or("Xbox 360 controller");
    Controller {
        label: format!("{name} — {}", path.display()),
        path,
    }
}

fn forward_output<R: Read + Send + 'static>(
    reader: R,
    sender: Sender<String>,
    channel: &'static str,
) {
    thread::spawn(move || {
        for line in BufReader::new(reader).lines() {
            match line {
                Ok(line) => {
                    if sender.send(format!("{channel}:{line}")).is_err() {
                        return;
                    }
                }
                Err(error) => {
                    let _ = sender.send(format!("err:Could not read process output: {error}"));
                    return;
                }
            }
        }
    });
}

fn stop_runtime(
    state: &Rc<RefCell<WindowState>>,
    button: &gtk4::Button,
    status: &gtk4::Label,
    sender: &Sender<String>,
) {
    let child = state.borrow_mut().child.take();
    if let Some(mut child) = child {
        let process_group = -(child.id() as libc::pid_t);
        if unsafe { libc::kill(process_group, libc::SIGTERM) } == -1 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                let _ = sender.send(format!("err:Could not stop NiriPad: {error}"));
            }
        }
        if let Err(error) = child.wait() {
            let _ = sender.send(format!("err:Could not wait for NiriPad: {error}"));
        }
    }
    button.set_label("Start");
    button.remove_css_class("destructive-action");
    button.add_css_class("suggested-action");
    button.add_css_class("start-action");
    status.set_text("Stopped");
}

fn glib_timeout(args: TimeoutArgs) {
    let TimeoutArgs {
        receiver,
        tray_receiver,
        tray,
        sender,
        app,
        window,
        state,
        status,
        button,
        buffer,
    } = args;
    let mut previous_tray_state = None;
    gtk4::glib::timeout_add_local(Duration::from_millis(100), move || {
        while let Ok(action) = tray_receiver.try_recv() {
            match action {
                TrayAction::ShowWindow => window.present(),
                TrayAction::Quit => {
                    if state.borrow().child.is_some() {
                        stop_runtime(&state, &button, &status, &sender);
                    }
                    app.quit();
                    return gtk4::glib::ControlFlow::Break;
                }
            }
        }
        while let Ok(message) = receiver.try_recv() {
            let (channel, line) = message.split_once(':').unwrap_or(("out", &message));
            if line.contains("Controller mode:") {
                status.set_text("Controller mode");
            } else if line == "Mouse mode" {
                status.set_text("Mouse mode");
            } else if line == "Controller mode" {
                status.set_text("Controller mode");
            } else if channel == "err" && !line.starts_with("warning:") {
                status.set_text(line);
            }
            let mut end = buffer.end_iter();
            buffer.insert(&mut end, &format!("{line}\n"));
        }
        let child_status = {
            let mut state = state.borrow_mut();
            state.child.as_mut().map(Child::try_wait)
        };
        match child_status {
            Some(Ok(Some(status_code))) => {
                let mut state = state.borrow_mut();
                state.child = None;
                state.wait_error_reported = false;
                button.set_label("Start");
                button.remove_css_class("destructive-action");
                button.add_css_class("suggested-action");
                button.add_css_class("start-action");
                status.set_text(&format!("Stopped ({status_code})"));
            }
            Some(Err(error)) => {
                let mut state = state.borrow_mut();
                if !state.wait_error_reported {
                    state.wait_error_reported = true;
                    status.set_text(&format!("Cannot check NiriPad process: {error}"));
                    let mut end = buffer.end_iter();
                    buffer.insert(&mut end, &format!("Process status check failed: {error}\n"));
                }
            }
            _ => {}
        }
        let tray_state = {
            let active = state.borrow().child.is_some();
            (active, status.text().to_string())
        };
        if previous_tray_state.as_ref() != Some(&tray_state) {
            if let Some(tray) = &tray {
                let _ = tray.update(|indicator| {
                    indicator.active = tray_state.0;
                    indicator.status.clone_from(&tray_state.1);
                });
            }
            previous_tray_state = Some(tray_state);
        }
        gtk4::glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icon_has_valid_pixel_buffer_and_distinct_runtime_states() {
        let active = tray_icon(true);
        let inactive = tray_icon(false);

        assert_eq!(active.width, 16);
        assert_eq!(active.height, 16);
        assert_eq!(active.data.len(), 16 * 16 * 4);
        assert_ne!(active.data, inactive.data);
    }
}
