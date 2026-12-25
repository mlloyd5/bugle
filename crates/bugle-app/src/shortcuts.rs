//! The `[hotkeys]` as keys: registering them (and letting go of them while
//! the Settings window records a new one), writing a recorded key press as a
//! binding, showing a binding the way macOS does, and finding the ones that
//! clash with another of Bugle's or with an enabled system shortcut.
//!
//! A binding names a key by its place on a US keyboard, which is also how it
//! is registered; what is shown is what the key types on the current layout.

use crate::commands::{self, Command};
use anyhow::Result;
use bugle_core::config::HotkeyConfig;
use bugle_platform::settings as platform;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::GlobalHotKeyManager;
use std::collections::HashMap;

/// Modifier bits as the Settings window reports a recorded press.
const CMD: u32 = 1;
const SHIFT: u32 = 2;
const ALT: u32 = 4;
const CTRL: u32 = 8;

/// `(key, macOS virtual key code, name in a binding, how it is shown)`. The
/// shown form is a fallback for keys that type something.
#[rustfmt::skip]
const KEYS: &[(Code, u16, &str, &str)] = &[
    (Code::KeyA, 0x00, "a", "A"), (Code::KeyS, 0x01, "s", "S"), (Code::KeyD, 0x02, "d", "D"), (Code::KeyF, 0x03, "f", "F"),
    (Code::KeyH, 0x04, "h", "H"), (Code::KeyG, 0x05, "g", "G"), (Code::KeyZ, 0x06, "z", "Z"), (Code::KeyX, 0x07, "x", "X"),
    (Code::KeyC, 0x08, "c", "C"), (Code::KeyV, 0x09, "v", "V"), (Code::IntlBackslash, 0x0a, "IntlBackslash", "§"),
    (Code::KeyB, 0x0b, "b", "B"), (Code::KeyQ, 0x0c, "q", "Q"), (Code::KeyW, 0x0d, "w", "W"), (Code::KeyE, 0x0e, "e", "E"),
    (Code::KeyR, 0x0f, "r", "R"), (Code::KeyY, 0x10, "y", "Y"), (Code::KeyT, 0x11, "t", "T"),
    (Code::Digit1, 0x12, "1", "1"), (Code::Digit2, 0x13, "2", "2"), (Code::Digit3, 0x14, "3", "3"), (Code::Digit4, 0x15, "4", "4"),
    (Code::Digit6, 0x16, "6", "6"), (Code::Digit5, 0x17, "5", "5"), (Code::Equal, 0x18, "=", "="), (Code::Digit9, 0x19, "9", "9"),
    (Code::Digit7, 0x1a, "7", "7"), (Code::Minus, 0x1b, "-", "-"), (Code::Digit8, 0x1c, "8", "8"), (Code::Digit0, 0x1d, "0", "0"),
    (Code::BracketRight, 0x1e, "]", "]"), (Code::KeyO, 0x1f, "o", "O"), (Code::KeyU, 0x20, "u", "U"),
    (Code::BracketLeft, 0x21, "[", "["), (Code::KeyI, 0x22, "i", "I"), (Code::KeyP, 0x23, "p", "P"),
    (Code::Enter, 0x24, "enter", "↩"), (Code::KeyL, 0x25, "l", "L"), (Code::KeyJ, 0x26, "j", "J"), (Code::Quote, 0x27, "'", "'"),
    (Code::KeyK, 0x28, "k", "K"), (Code::Semicolon, 0x29, ";", ";"), (Code::Backslash, 0x2a, "\\", "\\"),
    (Code::Comma, 0x2b, ",", ","), (Code::Slash, 0x2c, "/", "/"), (Code::KeyN, 0x2d, "n", "N"), (Code::KeyM, 0x2e, "m", "M"),
    (Code::Period, 0x2f, ".", "."), (Code::Tab, 0x30, "tab", "⇥"), (Code::Space, 0x31, "space", "Space"),
    (Code::Backquote, 0x32, "`", "`"), (Code::Backspace, 0x33, "backspace", "⌫"), (Code::Escape, 0x35, "escape", "⎋"),
    (Code::F17, 0x40, "F17", "F17"), (Code::NumpadDecimal, 0x41, "NumDecimal", "Num ."), (Code::NumpadMultiply, 0x43, "NumMultiply", "Num *"),
    (Code::NumpadAdd, 0x45, "NumAdd", "Num +"), (Code::NumpadDivide, 0x4b, "NumDivide", "Num /"),
    (Code::NumpadEnter, 0x4c, "NumEnter", "Num ↩"), (Code::NumpadSubtract, 0x4e, "NumSubtract", "Num -"),
    (Code::F18, 0x4f, "F18", "F18"), (Code::F19, 0x50, "F19", "F19"), (Code::NumpadEqual, 0x51, "NumEqual", "Num ="),
    (Code::Numpad0, 0x52, "Num0", "Num 0"), (Code::Numpad1, 0x53, "Num1", "Num 1"), (Code::Numpad2, 0x54, "Num2", "Num 2"),
    (Code::Numpad3, 0x55, "Num3", "Num 3"), (Code::Numpad4, 0x56, "Num4", "Num 4"), (Code::Numpad5, 0x57, "Num5", "Num 5"),
    (Code::Numpad6, 0x58, "Num6", "Num 6"), (Code::Numpad7, 0x59, "Num7", "Num 7"), (Code::F20, 0x5a, "F20", "F20"),
    (Code::Numpad8, 0x5b, "Num8", "Num 8"), (Code::Numpad9, 0x5c, "Num9", "Num 9"),
    (Code::F5, 0x60, "F5", "F5"), (Code::F6, 0x61, "F6", "F6"), (Code::F7, 0x62, "F7", "F7"), (Code::F3, 0x63, "F3", "F3"),
    (Code::F8, 0x64, "F8", "F8"), (Code::F9, 0x65, "F9", "F9"), (Code::F11, 0x67, "F11", "F11"), (Code::F13, 0x69, "F13", "F13"),
    (Code::F16, 0x6a, "F16", "F16"), (Code::F14, 0x6b, "F14", "F14"), (Code::F10, 0x6d, "F10", "F10"), (Code::F12, 0x6f, "F12", "F12"),
    (Code::F15, 0x71, "F15", "F15"), (Code::Home, 0x73, "home", "↖"), (Code::PageUp, 0x74, "pageup", "⇞"),
    (Code::Delete, 0x75, "delete", "⌦"), (Code::F4, 0x76, "F4", "F4"), (Code::End, 0x77, "end", "↘"), (Code::F2, 0x78, "F2", "F2"),
    (Code::PageDown, 0x79, "pagedown", "⇟"), (Code::F1, 0x7a, "F1", "F1"), (Code::ArrowLeft, 0x7b, "left", "←"),
    (Code::ArrowRight, 0x7c, "right", "→"), (Code::ArrowDown, 0x7d, "down", "↓"), (Code::ArrowUp, 0x7e, "up", "↑"),
];

fn is_function_key(name: &str) -> bool {
    name.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok())
}

/// The key press the Settings window recorded (`"<key code>:<modifiers>"`)
/// as a binding, or what is wrong with it.
pub fn from_press(press: &str) -> Result<String, String> {
    let (code, mods) = press.split_once(':').ok_or("no key")?;
    let (code, mods): (u16, u32) = (code.parse().map_err(|_| "no key")?, mods.parse().map_err(|_| "no key")?);
    let Some((_, _, name, _)) = KEYS.iter().find(|k| k.1 == code) else {
        return Err("That key can't be used in a shortcut.".into());
    };
    // Registered system-wide, a plain or shifted letter could not be typed
    // anywhere any more.
    if mods & (CMD | ALT | CTRL) == 0 && !is_function_key(name) {
        return Err("Use Command, Option or Control together with the key.".into());
    }
    let mut out = String::new();
    for (bit, m) in [(CTRL, "ctrl"), (ALT, "alt"), (CMD, "cmd"), (SHIFT, "shift")] {
        if mods & bit != 0 {
            out.push_str(m);
            out.push('+');
        }
    }
    out.push_str(name);
    out.parse::<HotKey>().map_err(|e| e.to_string())?;
    Ok(out)
}

/// A parsed binding as `(virtual key code, Carbon modifiers)`, the form the
/// system shortcuts are listed in.
fn carbon(combo: &str) -> Option<(u16, u32)> {
    let hk: HotKey = combo.parse().ok()?;
    let code = KEYS.iter().find(|k| k.0 == hk.key)?.1;
    #[allow(deprecated)]
    let cmd = hk.mods.intersects(Modifiers::SUPER | Modifiers::META);
    let bits = [
        (cmd, platform::CARBON_CMD),
        (hk.mods.contains(Modifiers::SHIFT), platform::CARBON_SHIFT),
        (hk.mods.contains(Modifiers::ALT), platform::CARBON_OPTION),
        (hk.mods.contains(Modifiers::CONTROL), platform::CARBON_CONTROL),
    ];
    Some((code, bits.iter().filter(|(on, _)| *on).map(|(_, b)| b).sum()))
}

/// The binding as macOS writes shortcuts (`⌃⌥⇧⌘4`); one that does not parse
/// as it is in the file. `label` says what a key types on the current layout
/// ([`platform::key_label`]).
pub fn display(combo: &str, label: &dyn Fn(u16) -> Option<String>) -> String {
    let Some((code, mods)) = carbon(combo) else { return combo.to_string() };
    let mut out = String::new();
    for (bit, sign) in [
        (platform::CARBON_CONTROL, '⌃'),
        (platform::CARBON_OPTION, '⌥'),
        (platform::CARBON_SHIFT, '⇧'),
        (platform::CARBON_CMD, '⌘'),
    ] {
        if mods & bit != 0 {
            out.push(sign);
        }
    }
    let (_, _, name, shown) = KEYS.iter().find(|k| k.1 == code).expect("carbon() took it from the table");
    let types = name.chars().count() == 1;
    out.push_str(&types.then(|| label(code)).flatten().unwrap_or_else(|| shown.to_string()));
    out
}

/// Why each of these bindings (`(name, binding)`, menu order) may not work.
pub fn clashes(pairs: &[(String, String)], system: &[(u16, u32)]) -> HashMap<String, String> {
    let keys: Vec<Option<(u16, u32)>> = pairs.iter().map(|(_, c)| carbon(c)).collect();
    let mut out = HashMap::new();
    for (i, (name, combo)) in pairs.iter().enumerate() {
        let twin = pairs.iter().enumerate().find(|(j, _)| *j != i && keys[i].is_some() && keys[*j] == keys[i]);
        let why = if combo.parse::<HotKey>().is_err() {
            format!("\"{combo}\" in the config file is not a key combination.")
        } else if let Some((_, (other, _))) = twin {
            let label = commands::find(other).map_or(other.as_str(), |e| e.label);
            format!("Also set for {label}. Only one of them works.")
        } else if keys[i].is_some_and(|k| system.contains(&k)) {
            "macOS uses this shortcut too.".to_string()
        } else {
            continue;
        };
        out.insert(name.clone(), why);
    }
    out
}

/// The bindings an enabled system shortcut also uses.
pub fn system_clashes(pairs: &[(String, String)], system: &[(u16, u32)]) -> Vec<(String, String)> {
    pairs.iter().filter(|(_, c)| carbon(c).is_some_and(|k| system.contains(&k))).cloned().collect()
}

/// `⌃⌥` in place of the modifiers of a clashing binding (`cmd+shift+4` →
/// `ctrl+alt+4`), unless that is taken as well.
pub fn alternative(combo: &str, pairs: &[(String, String)], system: &[(u16, u32)]) -> Option<String> {
    let (code, _) = carbon(combo)?;
    let new = from_press(&format!("{code}:{}", CTRL | ALT)).ok()?;
    let key = carbon(&new)?;
    let taken = system.contains(&key) || pairs.iter().any(|(_, c)| carbon(c) == Some(key));
    (!taken).then_some(new)
}

/// The global hotkeys this app holds.
pub struct Hotkeys {
    manager: GlobalHotKeyManager,
    /// The planned bindings; registered unless suspended or refused.
    plan: Vec<commands::Binding>,
    commands: HashMap<u32, Command>,
    /// Entry name → binding, for those that registered (the menu shows them).
    pub menu_keys: HashMap<&'static str, String>,
    /// The entries whose key macOS would not register.
    pub refused: Vec<&'static str>,
    suspended: bool,
    /// Act as if every key registered, without taking any from the Mac the
    /// smoke test runs on.
    pub pretend: bool,
}

impl Hotkeys {
    /// Main thread, once the event loop exists. Holds nothing yet.
    pub fn new() -> Result<Self> {
        let manager = GlobalHotKeyManager::new()?;
        Ok(Self { manager, plan: Vec::new(), commands: HashMap::new(), menu_keys: HashMap::new(), refused: Vec::new(), suspended: false, pretend: false })
    }

    /// Replace what is registered with `config`'s bindings. Bad ones are
    /// skipped and returned as warnings, never fatal.
    pub fn load(&mut self, config: &HotkeyConfig) -> Vec<String> {
        self.release();
        let (pairs, mut warnings) = commands::config_pairs(config);
        let (plan, plan_warnings) = commands::plan(&pairs);
        warnings.extend(plan_warnings);
        self.plan = plan;
        warnings.extend(self.hold());
        for w in &warnings {
            tracing::warn!("{w}");
        }
        warnings
    }

    fn hold(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        self.refused.clear();
        for b in &self.plan {
            let taken = if self.pretend { Ok(()) } else { self.manager.register(b.hotkey) };
            match taken {
                Ok(()) => {
                    tracing::info!("hotkey {} → {}", b.combo, b.entry.name);
                    self.commands.insert(b.hotkey.id(), b.entry.command);
                    self.menu_keys.insert(b.entry.name, b.combo.clone());
                }
                Err(e) => {
                    self.refused.push(b.entry.name);
                    warnings.push(format!("[hotkeys] could not register {} for {}: {e}", b.combo, b.entry.name));
                }
            }
        }
        warnings
    }

    fn release(&mut self) {
        for b in &self.plan {
            if !self.pretend && self.commands.contains_key(&b.hotkey.id()) {
                if let Err(e) = self.manager.unregister(b.hotkey) {
                    tracing::warn!("letting go of hotkey {}: {e}", b.combo);
                }
            }
        }
        self.commands.clear();
        self.menu_keys.clear();
        self.suspended = false;
    }

    /// Let go of every hotkey, so the next press reaches Bugle's window.
    pub fn suspend(&mut self) {
        if !self.suspended {
            self.release();
            self.suspended = true;
        }
    }

    /// Take them back.
    pub fn resume(&mut self) {
        if self.suspended {
            self.suspended = false;
            self.hold();
        }
    }

    pub fn command(&self, id: u32) -> Option<Command> {
        self.commands.get(&id).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    const NONE: &dyn Fn(u16) -> Option<String> = &|_| None;

    #[test]
    fn every_recorded_key_makes_a_binding_that_reads_back_as_itself() {
        for (code, vk, name, _) in KEYS {
            let combo = from_press(&format!("{vk}:{}", CMD | SHIFT)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let hk: HotKey = combo.parse().unwrap();
            assert_eq!(hk.key, *code, "{combo}");
            assert_eq!(carbon(&combo), Some((*vk, platform::CARBON_CMD | platform::CARBON_SHIFT)), "{combo}");
        }
        assert_eq!(from_press("21:3").as_deref(), Ok("cmd+shift+4"));
        assert_eq!(from_press("21:12").as_deref(), Ok("ctrl+alt+4"));
        assert_eq!(from_press("105:0").as_deref(), Ok("F13"), "a function key needs no modifier");
    }

    #[test]
    fn presses_that_would_block_typing_are_refused() {
        for p in ["0:0", "0:2", "49:0"] {
            assert!(from_press(p).unwrap_err().contains("Command"), "{p}");
        }
        assert!(from_press("200:1").unwrap_err().contains("can't be used"));
        assert!(from_press("nonsense").is_err());
    }

    #[test]
    fn bindings_show_as_macos_writes_them() {
        assert_eq!(display("cmd+shift+4", NONE), "⇧⌘4");
        assert_eq!(display("ctrl+alt+shift+cmd+space", NONE), "⌃⌥⇧⌘Space");
        assert_eq!(display("option+F5", NONE), "⌥F5");
        // The key next to Tab types A on a French keyboard.
        let azerty = |code| (code == 0x0c).then(|| "A".to_string());
        assert_eq!(display("cmd+q", &azerty), "⌘A");
        assert_eq!(display("cmd+shift+nope", NONE), "cmd+shift+nope");
    }

    #[test]
    fn clashes_name_the_other_user_of_the_keys() {
        let p = pairs(&[
            ("capture_area", "cmd+shift+4"),
            ("capture_screen", "shift+cmd+4"),
            ("record", "cmd+shift+5"),
            ("ocr_latest", "cmd+shift+2"),
            ("pin_latest", "cmd+hyphen"),
        ]);
        let cmd_shift = platform::CARBON_CMD | platform::CARBON_SHIFT;
        // As macOS ships: 3, 4 and 5 with command-shift; and 2 with other modifiers.
        let system = [(0x14, cmd_shift), (0x15, cmd_shift), (0x17, cmd_shift), (0x13, platform::CARBON_CMD)];
        let c = clashes(&p, &system);
        assert!(c["capture_area"].contains("Capture Screen"), "{c:?}");
        assert!(c["capture_screen"].contains("Capture Area"), "{c:?}");
        assert!(c["record"].contains("macOS"), "{c:?}");
        assert!(c["pin_latest"].contains("not a key combination"), "{c:?}");
        assert!(!c.contains_key("ocr_latest"), "{c:?}");
        let names: Vec<String> = system_clashes(&p, &system).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["capture_area", "capture_screen", "record"]);
        assert!(clashes(&pairs(&[("record", "cmd+shift+5")]), &[]).is_empty());
    }

    #[test]
    fn the_alternative_keeps_the_key_and_is_free() {
        let p = pairs(&[("capture_area", "cmd+shift+4")]);
        assert_eq!(alternative("cmd+shift+4", &p, &[]).as_deref(), Some("ctrl+alt+4"));
        let taken = pairs(&[("capture_area", "cmd+shift+4"), ("record", "alt+ctrl+4")]);
        assert_eq!(alternative("cmd+shift+4", &taken, &[]), None);
        let system = [(0x15, platform::CARBON_CONTROL | platform::CARBON_OPTION)];
        assert_eq!(alternative("cmd+shift+4", &p, &system), None);
    }
}
