//! What the Settings window shows and what its controls do to the config
//! file, as plain data: [`model`] turns the config and the state of the Mac
//! into the JSON the shim draws, [`change`] turns a control's new value into
//! edits for [`crate::config_edit`]. The window itself is driven from
//! `settings_window.rs`.
//!
//! A row that stands for a config key has the key as its id
//! (`general.save_dir`, `hotkeys.record`).

use crate::config_edit::Edit;
use crate::{commands, shortcuts};
use bugle_core::config::{expand_tilde, RecordingBackend};
use bugle_core::spec::ImageFormat;
use bugle_core::Config;
use bugle_platform::login_item::LoginItemStatus;
use bugle_platform::settings::ScreenAccess;
use serde_json::{json, Value};
use std::collections::HashMap;

/// The sections, by id. `WELCOME` is not in the toolbar.
pub const WELCOME: &str = "welcome";
pub const GENERAL: &str = "general";
pub const CAPTURES: &str = "captures";
pub const RECORDING: &str = "recording";
pub const SHORTCUTS: &str = "shortcuts";
pub const SYNC: &str = "sync";
pub const PERMISSIONS: &str = "permissions";

/// Buttons (and the one check box that is not a config key).
pub const LOGIN: &str = "login";
pub const EDIT_CONFIG: &str = "edit_config";
pub const SHOW_LOG: &str = "show_log";
pub const ALLOW_SCREEN: &str = "allow_screen";
pub const ALLOW_ACCESSIBILITY: &str = "allow_accessibility";
pub const ALLOW_MICROPHONE: &str = "allow_microphone";
pub const KEYBOARD_SETTINGS: &str = "keyboard_settings";
pub const USE_ALTERNATIVES: &str = "use_alternatives";
pub const RELAUNCH: &str = "relaunch";
pub const ALL_SETTINGS: &str = "all_settings";
pub const DONE: &str = "done";

/// The menu items whose shortcut the window sets, in its order. The others
/// can be bound in the file.
pub const SHORTCUT_ROWS: &[&str] = &[
    "capture_area",
    "capture_window",
    "capture_screen",
    "scroll_capture",
    "record",
    "record_gif",
    "record_window",
    "stop_recording",
    "annotate_latest",
    "ocr_latest",
    "pin_latest",
];

/// Where *Open at Login* stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Login {
    /// Not running from Bugle.app.
    Unbundled,
    /// Running from a disk image or a quarantine folder.
    Temporary,
    /// macOS has not said yet (the first moments after a launch).
    Unknown,
    Status(LoginItemStatus),
}

/// What brought the welcome view up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Welcome {
    /// The first launch.
    First,
    /// Screen Recording is missing at launch, or a command needs it.
    ScreenRecording,
    /// *Scrolling Capture* without Accessibility.
    Accessibility,
}

/// Everything the window shows apart from the config.
pub struct Facts {
    pub login: Login,
    pub screen: ScreenAccess,
    pub accessibility: bool,
    /// `bugle_platform::microphone_access()`.
    pub microphone: &'static str,
    /// The enabled system shortcuts (`bugle_platform::settings::system_shortcuts`).
    pub system_shortcuts: Vec<(u16, u32)>,
    /// The menu items whose shortcut macOS would not register.
    pub refused_shortcuts: Vec<&'static str>,
    /// ScreenCaptureKit recording (macOS 14 and later).
    pub system_audio_available: bool,
    pub macos: u32,
    pub logging: bool,
    pub welcome: Welcome,
    /// Why the last change to a row was refused: shown on it until the next.
    pub refused: Option<(String, String)>,
    /// The line at the bottom: its text and, if any, its button.
    pub banner: Option<(String, Option<(&'static str, &'static str)>)>,
}

fn section(id: &str, title: &str, symbol: &str, rows: Vec<Value>) -> Value {
    json!({ "id": id, "title": title, "symbol": symbol, "toolbar": id != WELCOME, "rows": rows })
}

fn check(id: &str, label: &str, title: &str, on: bool) -> Value {
    json!({ "id": id, "kind": "check", "label": label, "title": title, "value": on.to_string() })
}

fn popup(id: &str, label: &str, value: &str, options: &[(&str, &str)]) -> Value {
    let options: Vec<Value> = options.iter().map(|(v, t)| json!({ "value": v, "title": t })).collect();
    json!({ "id": id, "kind": "popup", "label": label, "value": value, "options": options })
}

fn note(id: &str, label: &str, text: &str) -> Value {
    json!({ "id": id, "kind": "note", "label": label, "title": text })
}

fn buttons(id: &str, label: &str, buttons: &[(&str, &str)]) -> Value {
    let buttons: Vec<Value> = buttons.iter().map(|(id, t)| json!({ "id": id, "title": t })).collect();
    json!({ "id": id, "kind": "buttons", "label": label, "buttons": buttons })
}

fn line() -> Value {
    json!({ "kind": "line" })
}

/// `row` with one more field, when there is something to say.
fn with(mut row: Value, key: &str, text: impl Into<Option<String>>) -> Value {
    if let Some(t) = text.into() {
        row[key] = t.into();
    }
    row
}

fn enabled(mut row: Value, on: bool) -> Value {
    row["enabled"] = on.into();
    row
}

fn hidden(mut row: Value, on: bool) -> Value {
    row["hidden"] = on.into();
    row
}

/// An enum's spelling in the config file, from its serialised form.
fn enum_text(v: Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// The window's content.
pub fn model(cfg: &Config, facts: &Facts, label: &dyn Fn(u16) -> Option<String>) -> Value {
    let mut sections = vec![
        section(GENERAL, "General", "gearshape", general(cfg, facts)),
        section(CAPTURES, "Captures", "camera", captures(cfg)),
        section(RECORDING, "Recording", "record.circle", recording(cfg, facts)),
        section(SHORTCUTS, "Shortcuts", "keyboard", shortcut_rows(cfg, facts, label)),
        section(SYNC, "Sync", "arrow.triangle.2.circlepath", sync(cfg)),
        section(PERMISSIONS, "Permissions", "hand.raised", permissions(facts)),
        section(WELCOME, "Bugle", "", welcome(cfg, facts, label)),
    ];
    if let Some((id, why)) = &facts.refused {
        for row in sections.iter_mut().flat_map(|s| s["rows"].as_array_mut().into_iter().flatten()) {
            if row["id"] == id.as_str() {
                row["warning"] = why.as_str().into();
            }
        }
    }
    let banner = facts.banner.as_ref().map(|(text, button)| {
        let (id, title) = button.unwrap_or_default();
        json!({ "text": text, "id": id, "button": title })
    });
    json!({ "sections": sections, "banner": banner })
}

fn login_row(facts: &Facts, label: &str) -> Value {
    let (on, usable, detail, warning) = match facts.login {
        Login::Unbundled => (false, false, Some("Available when Bugle runs from Bugle.app."), None),
        Login::Temporary => (false, false, None, Some("Quit Bugle, move it to your Applications folder and open it from there.")),
        Login::Unknown => (false, false, None, None),
        Login::Status(LoginItemStatus::RequiresApproval) => {
            (false, true, None, Some("Allow Bugle in System Settings → General → Login Items."))
        }
        Login::Status(s) => (s.is_enabled(), true, None, None),
    };
    let row = enabled(check(LOGIN, label, "Open Bugle when you log in", on), usable);
    with(with(row, "detail", detail.map(str::to_string)), "warning", warning.map(str::to_string))
}

fn general(cfg: &Config, facts: &Facts) -> Vec<Value> {
    let g = &cfg.general;
    let corners = [
        ("bottom-right", "Bottom Right"),
        ("bottom-left", "Bottom Left"),
        ("top-right", "Top Right"),
        ("top-left", "Top Left"),
    ];
    let files: &[(&str, &str)] = match facts.logging {
        true => &[(EDIT_CONFIG, "Edit Config File…"), (SHOW_LOG, "Show Log")],
        false => &[(EDIT_CONFIG, "Edit Config File…")],
    };
    vec![
        json!({ "id": "general.save_dir", "kind": "folder", "label": "Save to:", "value": g.save_dir }),
        check("general.copy_to_clipboard", "After a capture:", "Copy it to the clipboard", g.copy_to_clipboard),
        check("general.shutter_sound", "", "Play a sound", g.shutter_sound),
        check("quick_access.enabled", "", "Show a panel with actions for it", cfg.quick_access.enabled),
        enabled(popup("quick_access.position", "Panel position:", &enum_text(json!(cfg.quick_access.position)), &corners), cfg.quick_access.enabled),
        login_row(facts, "Startup:"),
        line(),
        with(
            buttons("files", "All settings:", files),
            "detail",
            "The config file holds these settings and many more. Bugle picks up changes when you save it.".to_string(),
        ),
    ]
}

fn captures(cfg: &Config) -> Vec<Value> {
    let s = &cfg.screenshots;
    let jpeg = s.format == ImageFormat::Jpeg;
    vec![
        popup("screenshots.format", "Format:", &enum_text(json!(s.format)), &[("png", "PNG"), ("jpeg", "JPEG"), ("webp", "WebP"), ("tiff", "TIFF")]),
        enabled(
            json!({
                "id": "screenshots.jpeg_quality", "kind": "slider", "label": "JPEG quality:",
                "value": s.jpeg_quality.to_string(), "min": 1, "max": 100,
            }),
            jpeg,
        ),
        check("screenshots.window_shadow", "Windows:", "Include the window's shadow", s.window_shadow),
        with(
            check("screenshots.downscale_retina", "Retina displays:", "Save at standard resolution", s.downscale_retina),
            "detail",
            "Half the width and height in pixels, for smaller files.".to_string(),
        ),
    ]
}

fn recording(cfg: &Config, facts: &Facts) -> Vec<Value> {
    let r = &cfg.recordings;
    let refused = matches!(facts.microphone, "denied" | "restricted");
    let fps = r.video_fps.to_string();
    let mut rates = vec![24, 30, 60];
    if !rates.contains(&r.video_fps) {
        rates.push(r.video_fps);
        rates.sort_unstable();
    }
    let rates: Vec<(String, String)> = rates.iter().map(|f| (f.to_string(), format!("{f} frames per second"))).collect();
    let rates: Vec<(&str, &str)> = rates.iter().map(|(v, t)| (v.as_str(), t.as_str())).collect();
    // As the engine picks the recorder. Only Bugle's own uses the frame rate,
    // and it draws clicks from macOS 15 on.
    let clicks_saved = r.cursor_events || r.hide_cursor;
    let own_recorder = facts.system_audio_available
        && match r.backend {
            RecordingBackend::StreamCapture => true,
            RecordingBackend::SystemRecorder => false,
            RecordingBackend::Auto => r.system_audio || clicks_saved,
        };
    let no_clicks = (own_recorder && facts.macos < 15).then_some(if r.system_audio {
        "Needs macOS 15 when the Mac's own sound is recorded."
    } else if clicks_saved {
        "Needs macOS 15 when clicks are saved or the pointer is left out."
    } else {
        "Needs macOS 15 with recordings.backend = \"stream\" in the config file."
    });
    let no_system_audio = if !facts.system_audio_available {
        Some("Needs macOS 14 or later.")
    } else if r.backend == RecordingBackend::SystemRecorder {
        Some("Not recorded with recordings.backend = \"system\" in the config file.")
    } else {
        None
    };
    let rate = if own_recorder {
        None
    } else if no_system_audio.is_some() {
        Some("Not used: macOS makes the recording and picks the rate.")
    } else {
        Some("Used when the Mac's own sound is recorded or clicks are saved. Otherwise macOS picks the rate.")
    };
    vec![
        with(
            check("recordings.microphone", "Sound:", "Record the microphone", r.microphone),
            "warning",
            (r.microphone && refused).then(|| "macOS does not let Bugle use the microphone. Allow it under Permissions.".to_string()),
        ),
        with(
            enabled(check("recordings.system_audio", "", "Record the Mac's own sound", r.system_audio), no_system_audio.is_none()),
            // Asked for in the file: recordings go on without it.
            if r.system_audio { "warning" } else { "detail" },
            no_system_audio.map(str::to_string),
        ),
        with(popup("recordings.video_fps", "Video:", &fps, &rates), "detail", rate.map(str::to_string)),
        with(
            check("recordings.highlight_clicks", "Pointer:", "Highlight mouse clicks", r.highlight_clicks),
            "detail",
            no_clicks.map(str::to_string),
        ),
        with(
            // Leaving the pointer out saves the clicks too.
            enabled(check("recordings.cursor_events", "", "Save clicks for zooming later", clicks_saved), !r.hide_cursor),
            "detail",
            "The video editor can then zoom in on them. Writes a small file next to each recording.".to_string(),
        ),
    ]
}

fn pairs(cfg: &Config) -> Vec<(String, String)> {
    commands::config_pairs(&cfg.hotkeys).0
}

fn shortcut_rows(cfg: &Config, facts: &Facts, label: &dyn Fn(u16) -> Option<String>) -> Vec<Value> {
    let pairs = pairs(cfg);
    let clashes = shortcuts::clashes(&pairs, &facts.system_shortcuts);
    let bound: HashMap<&str, &str> = pairs.iter().map(|(n, c)| (n.as_str(), c.as_str())).collect();
    let mut rows = vec![note("shortcuts.help", "", "Click a shortcut, then press the new keys. They work in every app.")];
    rows.extend(SHORTCUT_ROWS.iter().map(|name| {
        let title = commands::find(name).map_or(*name, |e| e.label);
        let keys = bound.get(name).map(|c| shortcuts::display(c, label)).unwrap_or_default();
        let row = json!({ "id": format!("hotkeys.{name}"), "kind": "shortcut", "label": format!("{title}:"), "value": keys });
        let refused = || {
            let taken = "macOS did not accept this shortcut: another app may hold it.";
            facts.refused_shortcuts.contains(name).then(|| taken.to_string())
        };
        with(row, "warning", clashes.get(*name).cloned().or_else(refused))
    }));
    rows.push(clash_buttons(cfg, facts, label));
    rows
}

/// *Open Keyboard Settings…* and *Use ⌃⌥4 Instead*, hidden without a clash.
fn clash_buttons(cfg: &Config, facts: &Facts, label: &dyn Fn(u16) -> Option<String>) -> Value {
    let pairs = pairs(cfg);
    let clash = shortcuts::system_clashes(&pairs, &facts.system_shortcuts);
    let new: Vec<String> = alternatives(cfg, facts).iter().map(|(_, c)| shortcuts::display(c, label)).collect();
    // More than one would not fit.
    let new_keys = if let [one] = &new[..] { one } else { "⌃⌥" };
    let row = with(
        buttons("clash", "", &[(KEYBOARD_SETTINGS, "Open Keyboard Settings…"), (USE_ALTERNATIVES, &format!("Use {new_keys} Instead"))]),
        "detail",
        "Turn the macOS ones off there under Screenshots, or give Bugle other keys.".to_string(),
    );
    let mut row = hidden(row, clash.is_empty());
    row["buttons"][1]["enabled"] = (!new.is_empty()).into();
    row
}

/// The bindings that clash with macOS, with free keys in place of theirs.
fn alternatives(cfg: &Config, facts: &Facts) -> Vec<(String, String)> {
    let pairs = pairs(cfg);
    shortcuts::system_clashes(&pairs, &facts.system_shortcuts)
        .into_iter()
        .filter_map(|(n, c)| Some((n, shortcuts::alternative(&c, &pairs, &facts.system_shortcuts)?)))
        .collect()
}

/// The edits [`USE_ALTERNATIVES`] makes.
pub fn alternative_edits(cfg: &Config, facts: &Facts) -> Vec<Edit> {
    alternatives(cfg, facts).into_iter().map(|(n, c)| Edit::set(&["hotkeys", &n], c)).collect()
}

/// "a", "a and b", "a, b and c".
fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn sync(cfg: &Config) -> Vec<Value> {
    let s = &cfg.sync;
    let folder = s.folder.as_deref().map(str::trim).unwrap_or("");
    let bucket = s.s3.as_ref().map(|s3| s3.bucket.clone());
    let folder_row = json!({
        "id": "sync.folder", "kind": "folder", "label": "Folder:", "value": folder, "clear": true,
        "title": if bucket.is_some() { "Set in the config file" } else { "None" }, "enabled": bucket.is_none() || !folder.is_empty(),
    });
    let unusable = match s.destination() {
        Err(e) => Some(format!("{e:#}.")),
        Ok(None) if s.enabled && !s.has_destination() => Some("Choose a folder to start syncing.".to_string()),
        Ok(_) => None,
    };
    let mode = popup("sync.mode", "New captures:", &enum_text(json!(s.mode)), &[("copy", "Copy to the folder"), ("move", "Move to the folder")]);
    vec![
        check("sync.enabled", "Sync:", "Sync new captures automatically", s.enabled),
        with(with(folder_row, "warning", unusable), "detail", bucket.map(|b| format!("Captures go to the bucket “{b}”."))),
        enabled(mode, !folder.is_empty()),
        note(
            "sync.help",
            "",
            "Choose a folder that iCloud Drive, Dropbox or another service keeps in sync. Storage buckets (S3) and \
             a folder per kind of capture can be set in the config file.",
        ),
    ]
}

fn status(id: &str, label: &str, state: &str, title: &str, button: Option<(&str, &str)>, detail: &str) -> Value {
    let (button_id, button) = button.unwrap_or_default();
    json!({
        "id": id, "kind": "status", "label": label, "state": state, "title": title,
        "button": button, "button_id": button_id, "detail": detail,
    })
}

fn screen_row(facts: &Facts) -> Value {
    let detail = "Needed for every capture and recording.";
    match facts.screen {
        ScreenAccess::Granted => status("screen", "Screen Recording:", "ok", "Allowed", None, detail),
        ScreenAccess::AfterRelaunch => {
            status("screen", "Screen Recording:", "bad", "Allowed once Bugle relaunches", Some((RELAUNCH, "Relaunch Bugle")), detail)
        }
        ScreenAccess::Missing => status(
            "screen",
            "Screen Recording:",
            "bad",
            "Not allowed",
            Some((ALLOW_SCREEN, "Allow…")),
            "Needed for every capture and recording. Switch Bugle on in System Settings, then relaunch it.",
        ),
    }
}

fn accessibility_row(facts: &Facts) -> Value {
    let detail = "Only needed for scrolling captures.";
    match facts.accessibility {
        true => status("accessibility", "Accessibility:", "ok", "Allowed", None, detail),
        false => status("accessibility", "Accessibility:", "off", "Not allowed", Some((ALLOW_ACCESSIBILITY, "Allow…")), detail),
    }
}

fn permissions(facts: &Facts) -> Vec<Value> {
    let detail = "Only needed to record your voice.";
    let microphone = match facts.microphone {
        "authorized" => status("microphone", "Microphone:", "ok", "Allowed", None, detail),
        "denied" | "restricted" => {
            status("microphone", "Microphone:", "bad", "Not allowed", Some((ALLOW_MICROPHONE, "Open Settings…")), detail)
        }
        _ => status("microphone", "Microphone:", "off", "Not asked yet", Some((ALLOW_MICROPHONE, "Allow…")), detail),
    };
    vec![
        screen_row(facts),
        accessibility_row(facts),
        microphone,
        line(),
        with(
            buttons("relaunch_row", "", &[(RELAUNCH, "Relaunch Bugle")]),
            "detail",
            "macOS applies a change to Screen Recording only after Bugle restarts.".to_string(),
        ),
    ]
}

fn welcome(cfg: &Config, facts: &Facts, label: &dyn Fn(u16) -> Option<String>) -> Vec<Value> {
    let missing = facts.screen != ScreenAccess::Granted;
    let (title, why) = match facts.welcome {
        Welcome::First => ("Welcome to Bugle", None),
        Welcome::ScreenRecording if missing => {
            ("Bugle needs your permission", Some("macOS has to allow Bugle to see the screen before it can capture or record."))
        }
        Welcome::Accessibility if !facts.accessibility => {
            ("Bugle needs your permission", Some("A scrolling capture scrolls the page for you, which macOS counts as controlling the Mac."))
        }
        _ => ("Bugle is ready", None),
    };
    let place = "Bugle lives in the menu bar: click its icon at the top of the screen to capture, record or change settings.";
    let detail = why.map_or(place.to_string(), |w| format!("{w}\n{place}"));
    let pairs = pairs(cfg);
    let keys = |name: &str| pairs.iter().find(|(n, _)| n == name).map(|(_, c)| shortcuts::display(c, label));
    let uses: Vec<String> = [("capture_area", "captures an area"), ("capture_screen", "captures the screen"), ("record", "starts and stops a recording")]
        .iter()
        .filter_map(|(n, what)| Some(format!("{} {what}", keys(n)?)))
        .collect();
    let clash: Vec<String> =
        shortcuts::system_clashes(&pairs, &facts.system_shortcuts).iter().map(|(_, c)| shortcuts::display(c, label)).collect();
    let keys_row = note(
        "welcome.shortcuts",
        "Shortcuts:",
        &if uses.is_empty() { "None set. Choose some under All Settings.".to_string() } else { format!("{}.", list(&uses)) },
    );
    vec![
        json!({ "id": "header", "kind": "header", "title": title, "detail": detail }),
        line(),
        screen_row(facts),
        accessibility_row(facts),
        with(keys_row, "warning", (!clash.is_empty()).then(|| format!("macOS uses {} too.", list(&clash)))),
        clash_buttons(cfg, facts, label),
        login_row(facts, "Startup:"),
        line(),
        json!({ "id": "welcome.buttons", "kind": "buttons", "buttons": [
            { "id": ALL_SETTINGS, "title": "All Settings…" },
            { "id": RELAUNCH, "title": "Relaunch Bugle" },
            { "id": DONE, "title": "Done", "default": true },
        ] }),
    ]
}

/// The edits that give config row `id` the value `value`, as its control
/// reported it. `Err` with what to say when the value cannot be used.
pub fn change(id: &str, value: &str) -> Result<Vec<Edit>, String> {
    let path: Vec<&str> = id.split('.').collect();
    let flag = || value.parse::<bool>().map_err(|_| format!("{id}: expected true or false"));
    let set = |v: toml_edit::Value| Ok(vec![Edit::set(&path, v)]);
    if let ["hotkeys", _] = path[..] {
        // An empty string unbinds; a missing key would mean the default.
        return set(if value.is_empty() { String::new() } else { shortcuts::from_press(value)? }.into());
    }
    match id {
        "general.copy_to_clipboard" | "general.shutter_sound" | "quick_access.enabled" | "screenshots.window_shadow"
        | "screenshots.downscale_retina" | "recordings.microphone" | "recordings.system_audio" | "recordings.highlight_clicks"
        | "recordings.cursor_events" | "sync.enabled" => set(flag()?.into()),
        "quick_access.position" | "screenshots.format" | "sync.mode" => set(value.into()),
        "screenshots.jpeg_quality" | "recordings.video_fps" => {
            set(value.parse::<i64>().map_err(|_| format!("{id}: expected a number"))?.into())
        }
        "general.save_dir" if value.is_empty() => Err("Choose a folder.".into()),
        "general.save_dir" => set(short_path(value).into()),
        // Clear leaves an empty one, which means none: removing the key would
        // take the comment above it along.
        "sync.folder" => set(short_path(value).into()),
        _ => Err(format!("unknown setting {id}")),
    }
}

/// `path` with the home folder as `~`, as the example config writes it.
fn short_path(path: &str) -> String {
    let home = expand_tilde("~");
    match std::path::Path::new(path).strip_prefix(&home) {
        Ok(rest) if home.is_absolute() && !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_edit::{self, Access};
    use bugle_core::config::{PanelCorner, SyncMode};
    use bugle_platform::settings::{CARBON_CMD, CARBON_SHIFT};

    fn facts() -> Facts {
        Facts {
            login: Login::Status(LoginItemStatus::NotRegistered),
            screen: ScreenAccess::Granted,
            accessibility: true,
            microphone: "authorized",
            system_shortcuts: vec![],
            refused_shortcuts: vec![],
            system_audio_available: true,
            macos: 26,
            logging: true,
            welcome: Welcome::First,
            refused: None,
            banner: None,
        }
    }

    fn row(cfg: &Config, facts: &Facts, section: &str, id: &str) -> Value {
        let m = model(cfg, facts, &|_| None);
        let s = m["sections"].as_array().unwrap().iter().find(|s| s["id"] == section).unwrap().clone();
        s["rows"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("no row {id} in {section}")).clone()
    }

    /// Every control's value reaches the file, and the window then shows it.
    #[test]
    fn changes_round_trip_through_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        for (section, id, value, shown) in [
            (GENERAL, "general.save_dir", "/tmp/Shots", "/tmp/Shots"),
            (GENERAL, "general.copy_to_clipboard", "true", "true"),
            (GENERAL, "general.shutter_sound", "true", "true"),
            (GENERAL, "quick_access.enabled", "false", "false"),
            (GENERAL, "quick_access.position", "top-left", "top-left"),
            (CAPTURES, "screenshots.format", "jpeg", "jpeg"),
            (CAPTURES, "screenshots.jpeg_quality", "72", "72"),
            (CAPTURES, "screenshots.window_shadow", "false", "false"),
            (CAPTURES, "screenshots.downscale_retina", "true", "true"),
            (RECORDING, "recordings.microphone", "true", "true"),
            (RECORDING, "recordings.system_audio", "true", "true"),
            (RECORDING, "recordings.video_fps", "60", "60"),
            (RECORDING, "recordings.highlight_clicks", "true", "true"),
            (RECORDING, "recordings.cursor_events", "true", "true"),
            (SHORTCUTS, "hotkeys.capture_window", "13:12", "⌃⌥W"),
            (SHORTCUTS, "hotkeys.record_window", "15:12", "⌃⌥R"),
            (SHORTCUTS, "hotkeys.capture_area", "", ""),
            (SYNC, "sync.folder", "/tmp/Cloud", "/tmp/Cloud"),
            (SYNC, "sync.enabled", "true", "true"),
            (SYNC, "sync.mode", "move", "move"),
        ] {
            let edits = change(id, value).unwrap();
            let written = config_edit::set(&path, &edits, Access::Keep).unwrap_or_else(|e| panic!("{id}: {e:#}"));
            let loaded = Config::load_from(&path).unwrap();
            for cfg in [written, loaded] {
                assert_eq!(row(&cfg, &facts(), section, id)["value"], shown, "{id}");
            }
        }
        let cfg = Config::load_from(&path).unwrap();
        assert_eq!(cfg.screenshots.format, ImageFormat::Jpeg);
        assert_eq!(cfg.sync.mode, SyncMode::Move);
        assert_eq!(cfg.quick_access.position, PanelCorner::TopLeft);
        assert_eq!(cfg.hotkeys.capture_window.as_deref(), Some("ctrl+alt+w"));
        config_edit::set(&path, &change("sync.folder", "").unwrap(), Access::Keep).unwrap();
        assert!(Config::load_from(&path).unwrap().sync.destination().unwrap().is_none(), "Clear leaves no destination");
    }

    #[test]
    fn every_config_row_and_popup_value_can_be_written() {
        let cfg = Config::default();
        let m = model(&cfg, &facts(), &|_| None);
        let mut seen = std::collections::HashSet::new();
        for s in m["sections"].as_array().unwrap().iter().filter(|s| s["toolbar"] == true) {
            for r in s["rows"].as_array().unwrap() {
                let Some(id) = r["id"].as_str() else { continue };
                assert!(seen.insert(id.to_string()), "{id} twice");
                let Some(options) = r["options"].as_array() else { continue };
                assert!(options.iter().any(|o| o["value"] == r["value"]), "{id}: {} is not offered", r["value"]);
                for o in options {
                    let edits = change(id, o["value"].as_str().unwrap()).unwrap();
                    let tmp = tempfile::tempdir().unwrap();
                    config_edit::set(&tmp.path().join("c.toml"), &edits, Access::Keep).unwrap();
                }
            }
        }
        assert!(change("general.nonsense", "1").is_err());
        assert!(change("general.shutter_sound", "maybe").is_err());
        assert!(change("hotkeys.record", "0:0").unwrap_err().contains("Command"));
    }

    #[test]
    fn folders_in_the_home_folder_are_written_with_a_tilde() {
        let home = expand_tilde("~");
        assert_eq!(short_path(&home.join("Pictures/Shots").display().to_string()), "~/Pictures/Shots");
        assert_eq!(short_path("/Volumes/Disk"), "/Volumes/Disk");
        assert_eq!(short_path(&home.display().to_string()), home.display().to_string());
    }

    #[test]
    fn clashes_and_refusals_show_on_their_rows() {
        let cfg: Config = toml::from_str("[hotkeys]\ncapture_area = \"cmd+shift+4\"\nrecord = \"cmd+shift+4\"\nocr_latest = \"\"\n").unwrap();
        let mut f = facts();
        assert!(row(&cfg, &f, SHORTCUTS, "hotkeys.record")["warning"].as_str().unwrap().contains("Capture Area"));
        assert_eq!(row(&cfg, &f, SHORTCUTS, "clash")["hidden"], true);
        f.system_shortcuts = vec![(0x15, CARBON_CMD | CARBON_SHIFT)];
        let cfg: Config = toml::from_str("[hotkeys]\ncapture_area = \"cmd+shift+4\"\n").unwrap();
        assert!(row(&cfg, &f, SHORTCUTS, "hotkeys.capture_area")["warning"].as_str().unwrap().contains("macOS"));
        let clash = row(&cfg, &f, WELCOME, "clash");
        assert_eq!((clash["hidden"].as_bool(), clash["buttons"][1]["title"].as_str()), (Some(false), Some("Use ⌃⌥4 Instead")));
        assert_eq!(row(&cfg, &f, WELCOME, "welcome.shortcuts")["warning"], "macOS uses ⇧⌘4 too.");
        // Taking the offer clears the clash.
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        std::fs::write(&path, "[hotkeys]\ncapture_area = \"cmd+shift+4\"\n").unwrap();
        let cfg = config_edit::set(&path, &alternative_edits(&cfg, &f), Access::Keep).unwrap();
        assert_eq!(cfg.hotkeys.capture_area.as_deref(), Some("ctrl+alt+4"));
        assert_eq!(row(&cfg, &f, SHORTCUTS, "clash")["hidden"], true);

        f.refused_shortcuts = vec!["record"];
        assert!(row(&cfg, &f, SHORTCUTS, "hotkeys.record")["warning"].as_str().unwrap().contains("another app"));
        f.refused = Some(("hotkeys.record".into(), "no".into()));
        assert_eq!(row(&cfg, &f, SHORTCUTS, "hotkeys.record")["warning"], "no");
    }

    #[test]
    fn permissions_say_what_is_missing_and_offer_the_way_there() {
        let cfg = Config::default();
        let mut f = Facts { screen: ScreenAccess::Missing, accessibility: false, microphone: "denied", ..facts() };
        let r = row(&cfg, &f, PERMISSIONS, "screen");
        assert_eq!((r["state"].as_str(), r["button_id"].as_str()), (Some("bad"), Some(ALLOW_SCREEN)));
        assert_eq!(row(&cfg, &f, PERMISSIONS, "microphone")["button"], "Open Settings…");
        assert_eq!(row(&cfg, &f, WELCOME, "header")["title"], "Welcome to Bugle");
        f.welcome = Welcome::ScreenRecording;
        assert_eq!(row(&cfg, &f, WELCOME, "header")["title"], "Bugle needs your permission");
        f.screen = ScreenAccess::AfterRelaunch;
        assert_eq!(row(&cfg, &f, WELCOME, "screen")["button_id"], RELAUNCH);
        f.screen = ScreenAccess::Granted;
        assert_eq!(row(&cfg, &f, WELCOME, "header")["title"], "Bugle is ready");
        assert_eq!(row(&cfg, &f, PERMISSIONS, "screen")["button"], "");
    }

    #[test]
    fn recording_rows_say_what_the_recorder_in_use_cannot_do() {
        let says = |toml: &str, f: &Facts, id: &str, key: &str| {
            let cfg: Config = toml::from_str(&format!("[recordings]\n{toml}\n")).unwrap();
            row(&cfg, f, RECORDING, &format!("recordings.{id}"))[key].as_str().unwrap_or_default().to_string()
        };
        let rate = |toml: &str, f: &Facts| says(toml, f, "video_fps", "detail");
        let new = facts();
        assert!(rate("", &new).contains("Otherwise macOS picks the rate"));
        for own in ["system_audio = true", "cursor_events = true", "hide_cursor = true", "backend = \"stream\""] {
            assert_eq!(rate(own, &new), "", "{own}");
        }
        let system = "backend = \"system\"\nsystem_audio = true";
        assert!(rate(system, &new).starts_with("Not used"));
        assert!(says(system, &new, "system_audio", "warning").contains("backend = \"system\""));
        assert_eq!(says("", &new, "system_audio", "warning"), "");

        let on_14 = Facts { macos: 14, ..facts() };
        let clicks = |toml: &str, f: &Facts| says(toml, f, "highlight_clicks", "detail");
        assert_eq!(clicks("", &on_14), "", "the recorder of macOS draws them");
        assert!(clicks("system_audio = true", &on_14).contains("own sound"));
        assert!(clicks("cursor_events = true", &on_14).contains("clicks are saved"));
        assert!(clicks("hide_cursor = true", &on_14).contains("pointer is left out"));
        assert!(clicks("backend = \"stream\"", &on_14).contains("stream"));
        assert_eq!(clicks("system_audio = true", &new), "");
        // Without Bugle's own recorder nothing chooses it.
        let on_13 = Facts { macos: 13, system_audio_available: false, ..facts() };
        assert_eq!(clicks("cursor_events = true", &on_13), "");
        assert!(rate("cursor_events = true", &on_13).starts_with("Not used"));
    }

    #[test]
    fn login_and_sync_explain_why_they_cannot_be_used() {
        let mut f = Facts { login: Login::Temporary, ..facts() };
        let r = row(&Config::default(), &f, GENERAL, LOGIN);
        assert_eq!(r["enabled"], false);
        assert!(r["warning"].as_str().unwrap().contains("Applications"));
        f.login = Login::Unknown;
        assert_eq!(login_row(&f, "")["enabled"], json!(false), "a click would toggle a state nobody saw");
        f.login = Login::Status(LoginItemStatus::Enabled);
        assert_eq!(row(&Config::default(), &f, GENERAL, LOGIN)["value"], "true");

        let cfg: Config = toml::from_str("[sync]\nenabled = true\n").unwrap();
        assert!(row(&cfg, &f, SYNC, "sync.folder")["warning"].as_str().unwrap().contains("Choose a folder"));
        let cfg: Config = toml::from_str("[sync]\nenabled = true\n[sync.s3]\nbucket = \"b\"\n").unwrap();
        let r = row(&cfg, &f, SYNC, "sync.folder");
        assert_eq!((r["enabled"].as_bool(), r["warning"].as_str()), (Some(false), None));
        assert!(r["detail"].as_str().unwrap().contains("“b”"));
    }
}
