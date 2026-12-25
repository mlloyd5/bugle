//! `--smoke-test` step for the Settings window, the welcome view and the
//! About panel, run with the other input steps ([`crate::smoke_input`]).
//!
//! The app is pointed at a config file of the step's own (made from the
//! example config, in a temporary folder), then the window's real controls
//! are used: each change must reach the file, the window and the config in
//! effect. What macOS says about permissions and shortcuts is made up, so
//! every state can be shown; no permission is asked for, nothing in System
//! Settings is opened or changed and no hotkey is registered. Every section
//! is checked for text that does not fit and photographed, light and dark.

use crate::config_edit::{self, Access, Edit};
use crate::settings::{self, Welcome};
use crate::settings_window::{SmokeAsk, SmokeRequest, SmokeSeen, System};
use crate::smoke_input::{poll, Checks};
use crate::{smoke_shots, AppEvent, Proxy};
use bugle_core::Config;
use bugle_platform::settings::{self as platform, ScreenAccess, CARBON_CMD, CARBON_SHIFT};
use bugle_platform::smoke_input::{self as input, Key, Mods, Target};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;
use tray_icon::menu::MenuId;

const T: Target = Target::Settings;
const SOON: Duration = Duration::from_secs(3);

fn ask(proxy: &Proxy, ask: SmokeAsk) -> Option<SmokeSeen> {
    let (reply, rx) = mpsc::channel();
    proxy.send(AppEvent::SettingsSmoke(SmokeRequest { ask, reply }));
    rx.recv_timeout(Duration::from_secs(10)).ok()
}

fn read() -> Option<Value> {
    input::on_main(platform::smoke_read).and_then(|s| serde_json::from_str(&s).ok())
}

/// Wait until the window shows `section`, and give it time to resize.
fn showing(section: &str) -> Option<Value> {
    poll(SOON, || read().filter(|w| w["section"] == section))?;
    std::thread::sleep(Duration::from_millis(450));
    read()
}

fn at(v: &Value) -> Option<(f64, f64)> {
    Some((v["x"].as_f64()?, v["y"].as_f64()?))
}

fn row(id: &str) -> Value {
    read().map(|w| w["rows"][id].clone()).unwrap_or_default()
}

/// Photograph the window light and dark, and check that everything fits.
fn look(c: &mut Checks, name: &str, section: &str) -> Value {
    let Some(w) = showing(section) else {
        c.skipped(name, format!("the window did not show {section}"));
        return Value::Null;
    };
    c.check(&format!("{name}: nothing is cut off"), w["clipped"].as_array().is_some_and(Vec::is_empty), format!("{} {}", w["frame"], w["clipped"]));
    if smoke_shots::enabled() {
        for (dark, suffix) in [(false, ""), (true, "-dark")] {
            input::on_main(move || platform::smoke_appearance(Some(dark)));
            std::thread::sleep(Duration::from_millis(250));
            smoke_shots::shoot(&format!("{name}{suffix}"));
        }
        input::on_main(|| platform::smoke_appearance(None));
    }
    w
}

pub(crate) fn settings(proxy: &Proxy, c: &mut Checks) {
    let dir = std::env::temp_dir().join(format!("bugle-smoke-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("config.toml");
    let text = |p: PathBuf| p.display().to_string();
    let edits = [
        Edit::set(&["general", "save_dir"], text(dir.join("captures"))),
        Edit::set(&["general", "history_path"], text(dir.join("history.jsonl"))),
        Edit::set(&["api", "bind"], "127.0.0.1:0"),
        // The keys macOS uses for the same.
        Edit::set(&["hotkeys", "capture_area"], "cmd+shift+4"),
        Edit::set(&["hotkeys", "capture_screen"], "cmd+shift+3"),
        Edit::set(&["hotkeys", "record"], "cmd+shift+5"),
    ];
    if let Err(e) = config_edit::set(&path, &edits, Access::Keep) {
        return c.skipped("settings", format!("{e:#}"));
    }
    eprintln!("smoke test: input: settings: this Mac has {} system shortcuts on", platform::system_shortcuts().len());
    let missing = System {
        screen: ScreenAccess::Missing,
        accessibility: false,
        microphone: "not_determined",
        shortcuts: [0x14, 0x15, 0x17].map(|key| (key, CARBON_CMD | CARBON_SHIFT)).to_vec(),
    };
    let before = ask(proxy, SmokeAsk::Look).map(|s| (s.config.save_dir(), s.keys));
    let seen = ask(proxy, SmokeAsk::Begin(path.clone(), missing.clone()));
    c.check(
        "the app takes up a changed config file",
        seen.as_ref().is_some_and(|s| s.config.save_dir() == dir.join("captures")),
        format!("save_dir {:?}", seen.map(|s| s.config.save_dir())),
    );

    welcome(proxy, c, &path, &missing);
    controls(proxy, c, &path);
    about(proxy, c);
    api(proxy, c, &path);

    let after = ask(proxy, SmokeAsk::End).map(|s| (s.config.save_dir(), s.keys));
    c.check("the run's own config and menu keys are back", after.is_some() && after == before, format!("{after:?}"));
    let _ = std::fs::remove_dir_all(&dir);
}

fn welcome(proxy: &Proxy, c: &mut Checks, path: &Path, missing: &System) {
    ask(proxy, SmokeAsk::Welcome(Welcome::First));
    let w = look(c, "welcome", settings::WELCOME);
    c.check(
        "welcome offers what is missing",
        ["allow_screen", "allow_accessibility", "use_alternatives", "keyboard_settings", "done"].iter().all(|b| w["buttons"][*b]["enabled"] == true),
        &w["buttons"],
    );
    if let Some(p) = at(&w["buttons"]["use_alternatives"]) {
        input::click(T, p);
    }
    let cfg = saved(path, |cfg| {
        let h = &cfg.hotkeys;
        [&h.capture_area, &h.capture_screen, &h.record].map(|k| k.as_deref()) == [Some("ctrl+alt+4"), Some("ctrl+alt+3"), Some("ctrl+alt+5")]
    });
    c.check("Use ⌃⌥ Instead rebinds the clashing shortcuts", cfg.is_ok(), format!("{cfg:?}"));

    ask(proxy, SmokeAsk::Pretend(System { screen: ScreenAccess::AfterRelaunch, ..missing.clone() }));
    ask(proxy, SmokeAsk::Welcome(Welcome::ScreenRecording));
    look(c, "welcome-relaunch", settings::WELCOME);
    ask(proxy, SmokeAsk::Pretend(System { screen: ScreenAccess::Granted, ..missing.clone() }));
    ask(proxy, SmokeAsk::Welcome(Welcome::Accessibility));
    let w = look(c, "welcome-accessibility", settings::WELCOME);
    c.check("Screen Recording reads as allowed", w["rows"]["screen"]["value"] == "Allowed", &w["rows"]["screen"]);
    if let Some(p) = at(&w["buttons"]["done"]) {
        input::click(T, p);
    }
    let closed = poll(SOON, || (!input::on_main(platform::is_open)).then_some(()));
    c.check("Done closes the welcome view", closed.is_some(), format!("{closed:?}"));
}

/// The file's config once `ok` holds for it, else as it is.
fn saved(path: &Path, ok: impl Fn(&Config) -> bool) -> Result<(), String> {
    let load = || Config::load_from(path);
    match poll(SOON, || load().ok().filter(&ok)) {
        Some(_) => Ok(()),
        None => Err(match load() {
            Ok(cfg) => format!("the file has {:?} {:?}", cfg.general, cfg.hotkeys),
            Err(e) => format!("{e:#}"),
        }),
    }
}

/// Use a control and check that its row then reads `want` in the window,
/// `ok` holds for the file, and for the config in effect.
fn change(proxy: &Proxy, c: &mut Checks, path: &Path, id: &str, act: impl Fn((f64, f64)), want: &str, ok: fn(&Config) -> bool) {
    let Some(p) = at(&row(id)) else { return c.skipped(id, "no such row") };
    act(p);
    let file = saved(path, ok);
    let shown = poll(SOON, || Some(row(id)).filter(|r| r["value"] == want));
    let used = ask(proxy, SmokeAsk::Look).is_some_and(|s| ok(&s.config));
    c.check(
        &format!("{id} becomes {want:?}"),
        file.is_ok() && shown.is_some() && used,
        format!("file {file:?}, window {}, in effect {used}", row(id)),
    );
}

fn click(p: (f64, f64)) {
    input::click(T, p);
}

fn pick(index: usize) -> impl Fn((f64, f64)) {
    move |p| {
        input::pick_popup(T, p, index);
    }
}

fn press(key: Key, mods: Mods) -> impl Fn((f64, f64)) {
    move |p| {
        input::click(T, p);
        input::key(T, key, mods);
    }
}

fn controls(proxy: &Proxy, c: &mut Checks, path: &Path) {
    let show = |c: &mut Checks, section: &'static str| {
        ask(proxy, SmokeAsk::Show(section));
        look(c, &format!("settings-{section}"), section)
    };
    show(c, settings::GENERAL);
    let on = |id: &str| row(id)["value"] == "true";
    let clipboard = !on("general.copy_to_clipboard");
    let (want, ok): (&str, fn(&Config) -> bool) =
        if clipboard { ("true", |g| g.general.copy_to_clipboard) } else { ("false", |g| !g.general.copy_to_clipboard) };
    change(proxy, c, path, "general.copy_to_clipboard", click, want, ok);
    change(proxy, c, path, "quick_access.position", pick(3), "top-left", |g| {
        g.quick_access.position == bugle_core::config::PanelCorner::TopLeft
    });

    show(c, settings::CAPTURES);
    c.check("JPEG quality is off for PNG", row("screenshots.jpeg_quality")["enabled"] == false, row("screenshots.jpeg_quality"));
    change(proxy, c, path, "screenshots.format", pick(1), "jpeg", |g| g.screenshots.format == bugle_core::spec::ImageFormat::Jpeg);
    c.check("JPEG quality is on for JPEG", row("screenshots.jpeg_quality")["enabled"] == true, row("screenshots.jpeg_quality"));

    show(c, settings::RECORDING);
    change(proxy, c, path, "recordings.video_fps", pick(0), "24", |g| g.recordings.video_fps == 24);
    if !on("recordings.highlight_clicks") {
        change(proxy, c, path, "recordings.highlight_clicks", click, "true", |g| g.recordings.highlight_clicks);
    }
    if !on("recordings.cursor_events") {
        change(proxy, c, path, "recordings.cursor_events", click, "true", |g| g.recordings.cursor_events);
    }

    // One taken by macOS, one twice: both warnings on show.
    let twice = [Edit::set(&["hotkeys", "capture_area"], "cmd+shift+4"), Edit::set(&["hotkeys", "stop_recording"], "ctrl+alt+9"), Edit::set(&["hotkeys", "annotate_latest"], "ctrl+alt+9")];
    let written = config_edit::set(path, &twice, Access::Keep);
    // The app reads it once two of its 1 s ticks saw the same file.
    let up = poll(2 * SOON, || ask(proxy, SmokeAsk::Look).filter(|s| s.config.hotkeys.capture_area.as_deref() == Some("cmd+shift+4")));
    c.check("an edit made outside the window takes effect", written.is_ok() && up.is_some(), format!("{:?}", written.err()));
    show(c, settings::SHORTCUTS);
    let warned = |id: &str, what: &str| row(id)["warning"].as_str().is_some_and(|w| w.contains(what));
    c.check("a shortcut macOS uses is marked", warned("hotkeys.capture_area", "macOS"), row("hotkeys.capture_area"));
    c.check("a shortcut used twice is marked", warned("hotkeys.annotate_latest", "Stop Recording"), row("hotkeys.annotate_latest"));
    let ctrl_alt = Mods::CONTROL.with(Mods::OPTION);
    change(proxy, c, path, "hotkeys.record_window", press(Key::Char('w'), ctrl_alt), "⌃⌥W", |g| {
        g.hotkeys.extra.get("record_window").and_then(|v| v.as_str()) == Some("ctrl+alt+w")
    });
    change(proxy, c, path, "hotkeys.record_window", press(Key::Escape, Mods::NONE), "⌃⌥W", |_| true);
    change(proxy, c, path, "hotkeys.record_window", press(Key::Char('k'), Mods::NONE), "⌃⌥W", |g| {
        g.hotkeys.extra.get("record_window").and_then(|v| v.as_str()) == Some("ctrl+alt+w")
    });
    c.check("a letter alone is refused with a reason", warned("hotkeys.record_window", "Command"), row("hotkeys.record_window"));
    let keys = || ask(proxy, SmokeAsk::Look).map_or(0, |s| s.keys);
    let with = keys();
    change(proxy, c, path, "hotkeys.record_window", press(Key::Delete, Mods::NONE), "", |g| {
        g.hotkeys.extra.get("record_window").and_then(|v| v.as_str()) == Some("")
    });
    c.check("a removed shortcut leaves the menu", keys() + 1 == with, format!("{with} keys before, {} after", keys()));

    show(c, settings::SYNC);
    change(proxy, c, path, "sync.enabled", click, "true", |g| g.sync.enabled);
    c.check("sync without a folder says so", warned("sync.folder", "Choose a folder"), row("sync.folder"));
    show(c, settings::PERMISSIONS);

    let route = input::key(T, Key::Char('w'), Mods::COMMAND);
    let closed = poll(SOON, || (!input::on_main(platform::is_open)).then_some(()));
    c.check("⌘W closes the window", closed.is_some(), format!("{route:?}"));
}

fn about(proxy: &Proxy, c: &mut Checks) {
    proxy.send(AppEvent::Menu(MenuId::new("about")));
    let up = poll(SOON, || input::on_main(|| platform::about_smoke(false)).then_some(()));
    c.check("About Bugle opens", up.is_some(), format!("{up:?}"));
    std::thread::sleep(Duration::from_millis(400));
    smoke_shots::shoot("about");
    input::on_main(|| platform::about_smoke(true));
    let gone = poll(SOON, || (!input::on_main(|| platform::about_smoke(false))).then_some(()));
    c.check("the About panel closes", gone.is_some(), format!("{gone:?}"));
}

/// Start and stop the Agent API from the menu, without a token configured.
fn api(proxy: &Proxy, c: &mut Checks, path: &Path) {
    let copy_item = || ask(proxy, SmokeAsk::Look).is_some_and(|s| s.menu.iter().any(|(id, _)| id == crate::api_token::COPY_ID));
    let toggle = || proxy.send(AppEvent::Menu(MenuId::new("toggle_api")));
    toggle();
    let token = saved(path, |g| g.api.token.as_deref().is_some_and(|t| t.len() == 64));
    c.check("starting the Agent API without a token makes and saves one", token.is_ok(), if token.is_ok() { "saved" } else { "none in the file" });
    c.check("the menu offers the token while it runs", copy_item(), "");
    // Its toast says where the token is; waited out below, later steps want
    // none.
    // It comes once the server listens; let it fade in.
    poll(SOON, || (!smoke_shots::toast_ids().is_empty()).then_some(()));
    std::thread::sleep(Duration::from_millis(300));
    let toast: Vec<u32> = smoke_shots::toast_ids().into_iter().collect();
    smoke_shots::shoot_notices("api-started", &toast);
    // It serves with the settings it started with, so a change waits.
    ask(proxy, SmokeAsk::Show(settings::GENERAL));
    showing(settings::GENERAL);
    let sound = row("general.shutter_sound")["value"] == "true";
    if let Some(p) = at(&row("general.shutter_sound")) {
        click(p);
    }
    let in_effect = || ask(proxy, SmokeAsk::Look).map(|s| s.config.general.shutter_sound);
    let waits = poll(SOON, || read().filter(|w| w["banner"].as_str().is_some_and(|b| b.contains("Agent API"))));
    c.check("a change made while it runs is saved but waits", waits.is_some() && in_effect() == Some(sound), format!("in effect {:?}", in_effect()));
    std::thread::sleep(Duration::from_millis(5200));
    look(c, "settings-waiting", settings::GENERAL);
    toggle();
    let applied = poll(SOON, || in_effect().filter(|s| *s != sound));
    c.check("and takes effect once it stopped", applied.is_some(), format!("{applied:?}"));
    input::on_main(platform::close);
    c.check("the token is gone from the menu after it stopped", poll(SOON, || (!copy_item()).then_some(())).is_some(), "");
}
