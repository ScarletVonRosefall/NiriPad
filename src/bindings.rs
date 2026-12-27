use evdev::KeyCode;
use std::collections::HashSet;
use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Shortcut {
    modifiers: Vec<KeyCode>,
    key: KeyCode,
}

impl Shortcut {
    pub fn parse(value: &str) -> Result<Self, String> {
        let parts: Vec<_> = value.split('+').map(str::trim).collect();
        if parts.is_empty() || parts.iter().any(|part| part.is_empty()) {
            return Err(format!("invalid shortcut: {value}"));
        }
        let mut modifiers = Vec::new();
        for part in &parts[..parts.len() - 1] {
            let modifier = match part.to_ascii_lowercase().as_str() {
                "super" | "meta" => KeyCode::KEY_LEFTMETA,
                "ctrl" | "control" => KeyCode::KEY_LEFTCTRL,
                "shift" => KeyCode::KEY_LEFTSHIFT,
                "alt" => KeyCode::KEY_LEFTALT,
                _ => return Err(format!("unsupported shortcut modifier: {part}")),
            };
            if modifiers.contains(&modifier) {
                return Err(format!("duplicate shortcut modifier: {part}"));
            }
            modifiers.push(modifier);
        }
        let key = parse_key(parts[parts.len() - 1])
            .ok_or_else(|| format!("unsupported shortcut key: {}", parts[parts.len() - 1]))?;
        if modifiers.contains(&key) {
            return Err("shortcut key cannot repeat a modifier".to_string());
        }
        Ok(Self { modifiers, key })
    }

    pub fn events(&self) -> Vec<(KeyCode, i32)> {
        let mut events = Vec::with_capacity(self.modifiers.len() * 2 + 2);
        events.extend(self.modifiers.iter().copied().map(|key| (key, 1)));
        events.push((self.key, 1));
        events.push((self.key, 0));
        events.extend(self.modifiers.iter().rev().copied().map(|key| (key, 0)));
        events
    }

    pub fn key_codes(&self) -> impl Iterator<Item = KeyCode> + '_ {
        self.modifiers
            .iter()
            .copied()
            .chain(std::iter::once(self.key))
    }

    pub fn as_text(&self) -> String {
        let mut parts: Vec<String> = self
            .modifiers
            .iter()
            .map(|modifier| match *modifier {
                KeyCode::KEY_LEFTMETA => "Super".to_string(),
                KeyCode::KEY_LEFTCTRL => "Ctrl".to_string(),
                KeyCode::KEY_LEFTSHIFT => "Shift".to_string(),
                KeyCode::KEY_LEFTALT => "Alt".to_string(),
                _ => unreachable!(),
            })
            .collect();
        parts.push(key_name(self.key).to_string());
        parts.join("+")
    }
}

#[derive(Clone, Debug)]
pub struct Bindings {
    pub guide_tap: Shortcut,
    pub guide_double_tap: Shortcut,
    pub lb: Shortcut,
    pub rb: Shortcut,
    pub lt: Shortcut,
    pub rt: Shortcut,
    pub dpad_up: Shortcut,
    pub dpad_down: Shortcut,
    pub dpad_left: Shortcut,
    pub dpad_right: Shortcut,
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            guide_tap: Shortcut::parse("Super+Tab").expect("built-in binding"),
            guide_double_tap: Shortcut::parse("Print").expect("built-in binding"),
            lb: Shortcut::parse("Super+S").expect("built-in binding"),
            rb: Shortcut::parse("Super+A").expect("built-in binding"),
            lt: Shortcut::parse("Super+R").expect("built-in binding"),
            rt: Shortcut::parse("Super+F").expect("built-in binding"),
            dpad_up: Shortcut::parse("Super+Up").expect("built-in binding"),
            dpad_down: Shortcut::parse("Super+Down").expect("built-in binding"),
            dpad_left: Shortcut::parse("Super+Left").expect("built-in binding"),
            dpad_right: Shortcut::parse("Super+Right").expect("built-in binding"),
        }
    }
}

impl Bindings {
    pub fn load() -> io::Result<Self> {
        let path = bindings_path()?;
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        Self::parse_config(&content)
    }

    fn parse_config(content: &str) -> io::Result<Self> {
        let mut bindings = Self::default();
        let mut seen = HashSet::new();
        for (line_number, line) in content.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (name, value) = line.split_once('=').ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid bindings.conf line {}", line_number + 1),
                )
            })?;
            let name = name.trim();
            if !seen.insert(name) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("duplicate binding on line {}", line_number + 1),
                ));
            }
            let shortcut = Shortcut::parse(value.trim()).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("bindings.conf line {}: {error}", line_number + 1),
                )
            })?;
            *bindings.binding_mut(name).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unknown binding on line {}", line_number + 1),
                )
            })? = shortcut;
        }
        Ok(bindings)
    }

    pub fn save(&self) -> io::Result<()> {
        let path = bindings_path()?;
        let parent = path.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "invalid bindings config path")
        })?;
        fs::create_dir_all(parent)?;
        let mut content = String::from("# NiriPad keyboard shortcuts\n");
        for (name, shortcut) in self.entries() {
            content.push_str(name);
            content.push('=');
            content.push_str(&shortcut.as_text());
            content.push('\n');
        }
        fs::write(path, content)
    }

    pub fn binding(&self, name: &str) -> Option<&Shortcut> {
        match name {
            "guide_tap" => Some(&self.guide_tap),
            "guide_double_tap" => Some(&self.guide_double_tap),
            "lb" => Some(&self.lb),
            "rb" => Some(&self.rb),
            "lt" => Some(&self.lt),
            "rt" => Some(&self.rt),
            "dpad_up" => Some(&self.dpad_up),
            "dpad_down" => Some(&self.dpad_down),
            "dpad_left" => Some(&self.dpad_left),
            "dpad_right" => Some(&self.dpad_right),
            _ => None,
        }
    }

    pub fn binding_mut(&mut self, name: &str) -> Option<&mut Shortcut> {
        match name {
            "guide_tap" => Some(&mut self.guide_tap),
            "guide_double_tap" => Some(&mut self.guide_double_tap),
            "lb" => Some(&mut self.lb),
            "rb" => Some(&mut self.rb),
            "lt" => Some(&mut self.lt),
            "rt" => Some(&mut self.rt),
            "dpad_up" => Some(&mut self.dpad_up),
            "dpad_down" => Some(&mut self.dpad_down),
            "dpad_left" => Some(&mut self.dpad_left),
            "dpad_right" => Some(&mut self.dpad_right),
            _ => None,
        }
    }

    pub fn all_key_codes(&self) -> impl Iterator<Item = KeyCode> + '_ {
        self.entries()
            .into_iter()
            .flat_map(|(_, shortcut)| shortcut.key_codes())
    }

    fn entries(&self) -> [(&'static str, &Shortcut); 10] {
        [
            ("guide_tap", &self.guide_tap),
            ("guide_double_tap", &self.guide_double_tap),
            ("lb", &self.lb),
            ("rb", &self.rb),
            ("lt", &self.lt),
            ("rt", &self.rt),
            ("dpad_up", &self.dpad_up),
            ("dpad_down", &self.dpad_down),
            ("dpad_left", &self.dpad_left),
            ("dpad_right", &self.dpad_right),
        ]
    }
}

fn bindings_path() -> io::Result<PathBuf> {
    if let Some(config_home) = env::var_os("XDG_CONFIG_HOME") {
        return Ok(PathBuf::from(config_home).join("niripad/bindings.conf"));
    }
    let home = env::var_os("HOME")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    Ok(PathBuf::from(home).join(".config/niripad/bindings.conf"))
}

fn parse_key(name: &str) -> Option<KeyCode> {
    let normalized = name.to_ascii_lowercase();
    match normalized.as_str() {
        "tab" => Some(KeyCode::KEY_TAB),
        "print" | "printscreen" | "sysrq" => Some(KeyCode::KEY_SYSRQ),
        "up" | "arrowup" => Some(KeyCode::KEY_UP),
        "down" | "arrowdown" => Some(KeyCode::KEY_DOWN),
        "left" | "arrowleft" => Some(KeyCode::KEY_LEFT),
        "right" | "arrowright" => Some(KeyCode::KEY_RIGHT),
        "home" => Some(KeyCode::KEY_HOME),
        "end" => Some(KeyCode::KEY_END),
        "pageup" => Some(KeyCode::KEY_PAGEUP),
        "pagedown" => Some(KeyCode::KEY_PAGEDOWN),
        "enter" | "return" => Some(KeyCode::KEY_ENTER),
        "escape" | "esc" => Some(KeyCode::KEY_ESC),
        "space" => Some(KeyCode::KEY_SPACE),
        "backspace" => Some(KeyCode::KEY_BACKSPACE),
        _ if normalized.len() == 1 => match normalized.as_bytes()[0] as char {
            'a' => Some(KeyCode::KEY_A),
            'b' => Some(KeyCode::KEY_B),
            'c' => Some(KeyCode::KEY_C),
            'd' => Some(KeyCode::KEY_D),
            'e' => Some(KeyCode::KEY_E),
            'f' => Some(KeyCode::KEY_F),
            'g' => Some(KeyCode::KEY_G),
            'h' => Some(KeyCode::KEY_H),
            'i' => Some(KeyCode::KEY_I),
            'j' => Some(KeyCode::KEY_J),
            'k' => Some(KeyCode::KEY_K),
            'l' => Some(KeyCode::KEY_L),
            'm' => Some(KeyCode::KEY_M),
            'n' => Some(KeyCode::KEY_N),
            'o' => Some(KeyCode::KEY_O),
            'p' => Some(KeyCode::KEY_P),
            'q' => Some(KeyCode::KEY_Q),
            'r' => Some(KeyCode::KEY_R),
            's' => Some(KeyCode::KEY_S),
            't' => Some(KeyCode::KEY_T),
            'u' => Some(KeyCode::KEY_U),
            'v' => Some(KeyCode::KEY_V),
            'w' => Some(KeyCode::KEY_W),
            'x' => Some(KeyCode::KEY_X),
            'y' => Some(KeyCode::KEY_Y),
            'z' => Some(KeyCode::KEY_Z),
            _ => None,
        },
        _ => None,
    }
}

fn key_name(key: KeyCode) -> &'static str {
    match key {
        KeyCode::KEY_TAB => "Tab",
        KeyCode::KEY_SYSRQ => "Print",
        KeyCode::KEY_UP => "Up",
        KeyCode::KEY_DOWN => "Down",
        KeyCode::KEY_LEFT => "Left",
        KeyCode::KEY_RIGHT => "Right",
        KeyCode::KEY_HOME => "Home",
        KeyCode::KEY_END => "End",
        KeyCode::KEY_PAGEUP => "PageUp",
        KeyCode::KEY_PAGEDOWN => "PageDown",
        KeyCode::KEY_ENTER => "Enter",
        KeyCode::KEY_ESC => "Escape",
        KeyCode::KEY_SPACE => "Space",
        KeyCode::KEY_BACKSPACE => "Backspace",
        KeyCode::KEY_A => "A",
        KeyCode::KEY_B => "B",
        KeyCode::KEY_C => "C",
        KeyCode::KEY_D => "D",
        KeyCode::KEY_E => "E",
        KeyCode::KEY_F => "F",
        KeyCode::KEY_G => "G",
        KeyCode::KEY_H => "H",
        KeyCode::KEY_I => "I",
        KeyCode::KEY_J => "J",
        KeyCode::KEY_K => "K",
        KeyCode::KEY_L => "L",
        KeyCode::KEY_M => "M",
        KeyCode::KEY_N => "N",
        KeyCode::KEY_O => "O",
        KeyCode::KEY_P => "P",
        KeyCode::KEY_Q => "Q",
        KeyCode::KEY_R => "R",
        KeyCode::KEY_S => "S",
        KeyCode::KEY_T => "T",
        KeyCode::KEY_U => "U",
        KeyCode::KEY_V => "V",
        KeyCode::KEY_W => "W",
        KeyCode::KEY_X => "X",
        KeyCode::KEY_Y => "Y",
        KeyCode::KEY_Z => "Z",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_shortcuts() {
        let shortcut = Shortcut::parse("Super+Shift+Tab").unwrap();
        assert_eq!(shortcut.as_text(), "Super+Shift+Tab");
        assert_eq!(
            shortcut.events(),
            vec![
                (KeyCode::KEY_LEFTMETA, 1),
                (KeyCode::KEY_LEFTSHIFT, 1),
                (KeyCode::KEY_TAB, 1),
                (KeyCode::KEY_TAB, 0),
                (KeyCode::KEY_LEFTSHIFT, 0),
                (KeyCode::KEY_LEFTMETA, 0),
            ]
        );
    }

    #[test]
    fn rejects_unknown_or_duplicate_shortcut_modifiers() {
        assert!(Shortcut::parse("Hyper+Tab").is_err());
        assert!(Shortcut::parse("Ctrl+Ctrl+Tab").is_err());
        assert!(Shortcut::parse("Super+Super").is_err());
    }

    #[test]
    fn loads_custom_shortcuts_and_rejects_duplicate_config_keys() {
        let bindings = Bindings::parse_config("guide_tap=Ctrl+Tab\nlb=Alt+P\n").unwrap();
        assert_eq!(bindings.guide_tap.as_text(), "Ctrl+Tab");
        assert_eq!(bindings.lb.as_text(), "Alt+P");
        assert!(Bindings::parse_config("lb=Alt+P\nlb=Super+A\n").is_err());
    }
}
