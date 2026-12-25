//! The app's side of the Settings window and the welcome view (one of its
//! sections): opening it, acting on its controls, and putting a changed
//! config into effect.
//!
//! The config file is the only store. A control's change is written there
//! ([`crate::config_edit`]) and the file is what the window then shows; an
//! edit made by hand is picked up the same way, on the next housekeeping
//! tick. The new config takes effect at once by building a new engine from
//! it and handing that to the app ([`App::adopt`]). That has to wait while
//! the engine in use holds something (a recording, a save, the Agent API's
//! callers); the window then says what it waits for.

use crate::commands;
use crate::config_edit::{self, Access, Edit};
use crate::settings::{self, Facts, Login, Welcome};
use crate::{applog, audio_menu, notifications, relaunch, video_editor_window};
use crate::{Action, App, AppEvent, AppUiHost, Command};
use bugle_core::{Config, RecordingState};
use bugle_engine::Engine;
use bugle_platform::settings::{self as platform, ScreenAccess};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tao::event_loop::ControlFlow;
use tray_icon::menu::{accelerator::Accelerator, ContextMenu, MenuItem, MenuItemKind};

const PROJECT_URL: &str = "https://github.com/mlloyd5/bugle";
const RELEASES_URL: &str = "https://github.com/mlloyd5/bugle/releases/latest";
const SCREEN_PANE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";
const ACCESSIBILITY_PANE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
const MICROPHONE_PANE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";
const KEYBOARD_PANE: &str = "x-apple.systempreferences:com.apple.Keyboard-Settings.extension?Shortcuts";

/// How this run was started, for a relaunch.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    pub config: Option<PathBuf>,
    pub serve: bool,
}

/// What macOS says, replaced by the smoke test to show other states.
#[derive(Debug, Clone)]
pub struct System {
    pub screen: ScreenAccess,
    pub accessibility: bool,
    pub microphone: &'static str,
    pub shortcuts: Vec<(u16, u32)>,
}

pub struct SettingsState {
    /// The config as the file has it.
    saved: Config,
    /// Notices writes to the file other than Bugle's.
    watch: Watch,
    /// `saved` is not in effect yet.
    pending: bool,
    launch: Launch,
    logging: bool,
    welcome: Welcome,
    /// The section on show, and where *Settings…* opens the next time.
    section: String,
    refused: Option<(String, String)>,
    /// A relaunch was asked for while this was in the way.
    relaunch_waits: Option<Holding>,
    /// The JSON the window was last given.
    shown: String,
    /// `--smoke-test`: never reads or writes the config the run was given.
    smoke: bool,
    pretend: Option<System>,
    /// macOS was seen to allow Screen Recording after a relaunch. The sign
    /// ([`ScreenAccess::AfterRelaunch`]) is gone when no other app has a
    /// window open.
    after_relaunch: std::cell::Cell<bool>,
}

/// Enough to see that a file changed: when and how long.
type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Which state of the file the app has, and the one it saw last.
#[derive(Default)]
struct Watch {
    known: Option<Stamp>,
    seen: Option<Stamp>,
}

impl Watch {
    /// The app has read or written the file as it is `now`.
    fn know(&mut self, now: Option<Stamp>) {
        (self.known, self.seen) = (now, now);
    }

    /// Whether to read the file, asked on each tick: when it changed and has
    /// been left alone since the last one. An editor may empty or remove it
    /// for a moment while it saves, and that would read as all defaults.
    fn settled(&mut self, now: Option<Stamp>) -> bool {
        let settled = now != self.known && now == self.seen;
        self.seen = now;
        settled
    }
}

/// Whether two configs hold the same settings.
fn same(a: &Config, b: &Config) -> bool {
    match (serde_json::to_value(a), serde_json::to_value(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

impl SettingsState {
    /// The user stopped the Agent API: a relaunch does not start it again,
    /// whatever this run was started with.
    pub(crate) fn api_switched_off(&mut self) {
        self.launch.serve = false;
    }

    pub fn new(config: Config, path: &Path, launch: Launch, smoke: bool) -> Self {
        let mut watch = Watch::default();
        watch.know(stamp(path));
        Self {
            saved: config,
            watch,
            pending: false,
            launch,
            logging: applog::to_file(smoke),
            welcome: Welcome::First,
            section: settings::GENERAL.into(),
            refused: None,
            relaunch_waits: None,
            shown: String::new(),
            smoke,
            pretend: None,
            after_relaunch: Default::default(),
        }
    }
}

/// The marker that the welcome view was shown: next to the history, which
/// is Bugle's own folder.
fn welcome_marker(cfg: &Config) -> PathBuf {
    cfg.history_path().with_file_name("welcome-shown")
}

/// Whether nothing of an earlier run is there. Before the engine is built,
/// which may create the history's folder.
pub fn first_launch(cfg: &Config, config_path: &Path) -> bool {
    !config_path.exists() && !cfg.history_path().exists() && !welcome_marker(cfg).exists()
}

/// What to tell the user about the config file just read: a `[sync]` nothing
/// can sync with, then the sections and keys Bugle does not know (`unknown`),
/// which otherwise just seem not to work.
pub fn config_problems(cfg: &Config, unknown: Vec<String>) -> Vec<String> {
    let sync = cfg.sync.validate().err().map(|e| format!("{e:#}. Nothing syncs there until this is corrected"));
    sync.into_iter().chain(unknown).collect()
}

/// The permission `action` cannot do without and macOS has not given.
fn missing_permission(action: Action, screen: bool, accessibility: bool) -> Option<Welcome> {
    match action {
        Action::CaptureArea | Action::CaptureWindow | Action::CaptureScreen | Action::ScrollCapture
        | Action::RecordVideo | Action::RecordGif | Action::RecordWindow
            if !screen =>
        {
            Some(Welcome::ScreenRecording)
        }
        Action::ScrollCapture if !accessibility => Some(Welcome::Accessibility),
        _ => None,
    }
}

/// Why the config cannot be put into effect or the app relaunched now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holding {
    Recording,
    Saving,
    Capture,
    Api,
    Export,
    Unsaved,
    VideoEditor,
}

impl Holding {
    /// What to do before a relaunch.
    fn before_relaunch(self) -> &'static str {
        match self {
            Holding::Recording => "Stop the recording first, then relaunch Bugle.",
            Holding::Saving => "A recording is being saved. Relaunch Bugle once it is done.",
            Holding::Capture => "Finish the capture first, then relaunch Bugle.",
            Holding::Export => "A video export is running. Relaunch Bugle once it is done.",
            Holding::Unsaved => "An editor has unsaved changes. Save or close it, then relaunch Bugle.",
            Holding::VideoEditor => "The video editor has changes that are not exported. Export or close it, then relaunch Bugle.",
            // Its callers reconnect.
            Holding::Api => "",
        }
    }

    /// The line in the window while a saved change waits.
    fn waiting(self) -> &'static str {
        match self {
            Holding::Recording => "Saved. The change takes effect when the recording ends.",
            Holding::Api => "Saved. The Agent API runs with the earlier settings: stop it, or relaunch Bugle, to apply the change.",
            _ => "Saved. The change takes effect in a moment.",
        }
    }
}

impl App {
    // --- opening -----------------------------------------------------------

    /// *Settings…*: the window, on the section it was last on.
    pub(crate) fn show_settings(&mut self) {
        if !platform::is_open() && self.settings.section == settings::WELCOME {
            self.settings.section = settings::GENERAL.into();
        }
        let section = self.settings.section.clone();
        self.show_section(&section);
    }

    /// The welcome view, with `why` as its headline.
    pub(crate) fn show_welcome(&mut self, why: Welcome) {
        self.settings.welcome = why;
        self.show_section(settings::WELCOME);
    }

    fn show_section(&mut self, section: &str) {
        self.settings.section = section.to_string();
        let model = self.settings_model();
        let proxy = self.proxy.clone();
        platform::show(&model, section, move |id, value| proxy.send(AppEvent::Settings(id.into(), value.into())));
        self.settings.shown = model;
    }

    /// At launch, once the menu is up: the welcome view on a first launch
    /// and while Screen Recording is missing, and once more after a relaunch
    /// from it (`relaunched`), where it says that Bugle is ready. Nothing is
    /// asked of macOS here; its buttons do that.
    pub(crate) fn welcome_at_launch(&mut self, first: bool, relaunched: bool) {
        if first {
            // Not a failure worth a word: the view then shows once more.
            let marker = welcome_marker(&self.engine.config);
            let _ = marker.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&marker, ""));
            self.show_welcome(Welcome::First);
        } else if !bugle_platform::screen_access_preflight() {
            tracing::warn!("Screen Recording permission not granted");
            self.show_welcome(Welcome::ScreenRecording);
        } else if relaunched {
            self.show_welcome(Welcome::ScreenRecording);
        }
    }

    /// Whether `action` may go ahead; otherwise says what is missing in the
    /// welcome view, before the user has picked anything.
    pub(crate) fn permitted(&mut self, action: Action) -> bool {
        let (screen, accessibility) = match &self.settings.pretend {
            Some(p) => (p.screen == ScreenAccess::Granted, p.accessibility),
            None => (
                bugle_platform::screen_access_preflight(),
                action != Action::ScrollCapture || bugle_platform::accessibility_trusted(false),
            ),
        };
        let Some(why) = missing_permission(action, screen, accessibility) else { return true };
        tracing::info!("{action:?}: {why:?} permission missing");
        self.show_welcome(why);
        false
    }

    // --- what it shows -----------------------------------------------------

    fn screen_access(&self) -> ScreenAccess {
        match platform::screen_access() {
            ScreenAccess::Missing if self.settings.after_relaunch.get() => ScreenAccess::AfterRelaunch,
            access => {
                self.settings.after_relaunch.set(access == ScreenAccess::AfterRelaunch);
                access
            }
        }
    }

    fn facts(&self) -> Facts {
        let system = self.settings.pretend.clone().unwrap_or_else(|| System {
            screen: self.screen_access(),
            accessibility: bugle_platform::accessibility_trusted(false),
            microphone: bugle_platform::microphone_access(),
            shortcuts: platform::system_shortcuts(),
        });
        let login = match &self.items.login {
            None => Login::Unbundled,
            Some(_) if platform::temporary_location() => Login::Temporary,
            Some(l) => l.status().map_or(Login::Unknown, Login::Status),
        };
        let waiting = |h: Holding| {
            (h.waiting().to_string(), (h == Holding::Api).then_some((settings::RELAUNCH, "Relaunch Bugle")))
        };
        let banner = match self.settings.relaunch_waits {
            Some(h) => Some((h.before_relaunch().to_string(), None)),
            None => self.settings.pending.then(|| self.holding_config()).flatten().map(waiting),
        };
        Facts {
            login,
            screen: system.screen,
            accessibility: system.accessibility,
            microphone: system.microphone,
            system_shortcuts: system.shortcuts,
            refused_shortcuts: self.hotkeys.refused.clone(),
            system_audio_available: bugle_platform::sck_record_available(),
            macos: platform::macos_major(),
            logging: self.settings.logging,
            welcome: self.settings.welcome,
            refused: self.settings.refused.clone(),
            banner,
        }
    }

    fn settings_model(&self) -> String {
        settings::model(&self.settings.saved, &self.facts(), &platform::key_label).to_string()
    }

    fn refresh_settings(&mut self) {
        if !platform::is_open() {
            return;
        }
        let model = self.settings_model();
        if model != self.settings.shown {
            platform::update(&model);
            self.settings.shown = model;
        }
    }

    // --- what it does ------------------------------------------------------

    /// A control of the window was used.
    pub(crate) fn on_settings(&mut self, id: &str, value: &str, control_flow: &mut ControlFlow) {
        match id {
            "section" => self.settings.section = value.to_string(),
            "closed" => {
                self.hotkeys.resume();
                self.settings.refused = None;
                self.settings.relaunch_waits = None;
                return;
            }
            "shortcut:begin" => self.hotkeys.suspend(),
            "shortcut:end" => self.hotkeys.resume(),
            settings::LOGIN => self.toggle_login(),
            settings::EDIT_CONFIG => self.edit_config_file(),
            settings::SHOW_LOG => {
                if let Err(e) = bugle_platform::reveal_path(&applog::path()) {
                    self.toast_error(&format!("Show Log: {e:#}"));
                }
            }
            settings::ALLOW_SCREEN => {
                // Puts Bugle in the pane's list; macOS shows its own prompt
                // only the first time, so open the pane as well.
                bugle_platform::screen_access_request();
                self.open_url(SCREEN_PANE);
            }
            settings::ALLOW_ACCESSIBILITY => {
                bugle_platform::accessibility_trusted(true);
                self.open_url(ACCESSIBILITY_PANE);
            }
            settings::ALLOW_MICROPHONE => match bugle_platform::microphone_access() {
                "not_determined" => platform::microphone_request(),
                _ => self.open_url(MICROPHONE_PANE),
            },
            settings::KEYBOARD_SETTINGS => self.open_url(KEYBOARD_PANE),
            settings::USE_ALTERNATIVES => {
                let edits = settings::alternative_edits(&self.settings.saved, &self.facts());
                self.write_settings("clash", &edits);
            }
            settings::RELAUNCH => self.relaunch(control_flow),
            settings::ALL_SETTINGS => return self.show_section(settings::GENERAL),
            settings::DONE => return platform::close(),
            _ => match settings::change(id, value) {
                Ok(edits) => {
                    self.write_settings(id, &edits);
                    if (id, value) == ("recordings.microphone", "true") {
                        platform::microphone_request();
                    }
                }
                Err(why) => self.settings.refused = Some((id.to_string(), why)),
            },
        }
        self.show_as_saved(id);
    }

    /// Redraw the window from the file, also when nothing in the model
    /// changed: a control keeps what the user did to it otherwise.
    fn show_as_saved(&mut self, id: &str) {
        if id != "section" && !id.starts_with("shortcut:") {
            self.settings.shown.clear();
        }
        self.refresh_settings();
    }

    fn write_settings(&mut self, row: &str, edits: &[Edit]) {
        self.settings.refused = None;
        match config_edit::set(&self.config_path, edits, Access::Keep) {
            Ok(cfg) => {
                tracing::info!("settings: {row} changed");
                self.note_own_write();
                self.config_changed(cfg);
            }
            Err(e) => {
                tracing::warn!("settings: {row} not saved: {}", config_edit::for_log(&e));
                self.settings.refused = Some((row.to_string(), format!("Not saved. {}", config_edit::explain(&e))));
            }
        }
    }

    /// The file now holds `cfg`: use it as soon as nothing is in the way.
    fn config_changed(&mut self, cfg: Config) {
        let mut before = self.settings.saved.clone();
        // Hotkeys do not depend on the engine: they never wait.
        if commands::config_pairs(&cfg.hotkeys) != commands::config_pairs(&before.hotkeys) {
            let warnings = self.load_hotkeys(&cfg);
            // The open window has them next to the shortcuts.
            if !platform::is_open() {
                self.hotkeys_skipped(&warnings);
            }
        }
        before.hotkeys = cfg.hotkeys.clone();
        self.settings.pending |= !same(&cfg, &before);
        self.settings.saved = cfg;
        self.apply_pending();
    }

    /// Tell the user about bindings that do not work.
    pub(crate) fn hotkeys_skipped(&self, warnings: &[String]) {
        if let Some(first) = warnings.first() {
            let n = warnings.len();
            self.toast_error(&format!("{n} hotkey binding{} skipped: {first}", if n == 1 { "" } else { "s" }));
        }
    }

    /// Tell the user about what in the config file does not work
    /// ([`config_problems`]).
    pub(crate) fn config_ignored(&self, warnings: &[String]) {
        for w in warnings {
            tracing::warn!("{}: {w}", self.config_path.display());
        }
        if let Some(first) = warnings.first() {
            let more = match warnings.len() - 1 {
                0 => String::new(),
                n => format!(" ({n} more in the log)"),
            };
            self.show_error(&format!("Config file: {first}{more}"));
        }
    }

    /// `toast_error`, without its copy of the config line going to the log.
    pub(crate) fn config_error(&self, what: &str, error: &anyhow::Error) {
        let (shown, logged) = config_edit::report(what, error);
        tracing::warn!("{logged}");
        self.show_error(&shown);
    }

    /// The file was just written by Bugle itself.
    fn note_own_write(&mut self) {
        self.settings.watch.know(stamp(&self.config_path));
    }

    /// Keep `cfg`, just saved with a change that is in effect already: a level
    /// from the *Audio Levels* menu or the Agent API's token. An edit made by
    /// hand and not picked up yet came along with it and still has to be.
    pub(crate) fn saved_config(&mut self, cfg: Config) {
        self.note_own_write();
        let mut expected = self.settings.saved.clone();
        expected.recordings.mix = cfg.recordings.mix;
        expected.api.token = cfg.api.token.clone();
        if same(&cfg, &expected) {
            self.settings.saved = cfg;
        } else {
            self.config_changed(cfg);
        }
        self.refresh_settings();
    }

    fn load_hotkeys(&mut self, cfg: &Config) -> Vec<String> {
        let warnings = self.hotkeys.load(&cfg.hotkeys);
        // SAFETY: the app's own menu, on the main thread.
        unsafe { platform::menu_keys(self.items.menu.ns_menu(), true) };
        for item in self.items.menu.items() {
            let MenuItemKind::MenuItem(item) = item else { continue };
            let Some(entry) = commands::find(&item.id().0) else { continue };
            let key = self.hotkeys.menu_keys.get(entry.name).map(String::as_str).or(entry.menu_key);
            let Some(key) = key.and_then(|k| k.parse::<Accelerator>().ok()) else { continue };
            if let Err(e) = item.set_accelerator(Some(key)) {
                tracing::warn!("menu key of {}: {e}", entry.name);
            }
        }
        warnings
    }

    /// What the engine in use holds that a new one would not know about.
    fn holding_config(&self) -> Option<Holding> {
        if self.engine.record_status().state != RecordingState::Idle {
            Some(Holding::Recording)
        } else if self.saving_recording() || self.reaping.load(std::sync::atomic::Ordering::SeqCst) {
            Some(Holding::Saving)
        } else if self.busy || bugle_platform::select_rect_active() || bugle_platform::window_pick_active() {
            Some(Holding::Capture)
        } else if self.api.is_some() {
            Some(Holding::Api)
        } else {
            None
        }
    }

    pub(crate) fn apply_pending(&mut self) {
        if !self.settings.pending || self.holding_config().is_some() {
            return;
        }
        self.settings.pending = false;
        match Engine::new(self.settings.saved.clone(), false) {
            Ok(mut engine) => {
                engine.ui_host = Some(Arc::new(AppUiHost { proxy: self.proxy.clone() }));
                engine.config_path = self.engine.config_path.clone();
                self.adopt(Arc::new(engine));
                tracing::info!("settings: in effect");
            }
            Err(e) => self.toast_error(&format!("Settings: still using the earlier ones: {e:#}")),
        }
    }

    /// Use `engine` from now on, with everything the app took from its config
    /// at launch. Open editors and running exports keep the one they have.
    fn adopt(&mut self, engine: Arc<Engine>) {
        let (cfg, old) = (&engine.config, &self.engine.config);
        if cfg.general.system_notifications != old.general.system_notifications {
            notifications::reload(cfg.general.system_notifications, self.settings.smoke);
        }
        self.quick.config = cfg.quick_access.clone();
        self.marker_dir = bugle_engine::record::marker::marker_dir(cfg);
        let hint = audio_menu::requirement(&cfg.recordings, bugle_platform::sck_record_available());
        if let Err(e) = self.items.audio.reload(cfg.recordings.mix, hint) {
            tracing::warn!("audio menu: {e:#}");
        }
        if let Some(item) = self.menu_item("sync_latest") {
            item.set_enabled(cfg.sync.has_destination());
        }
        if self.api.is_none() {
            self.items.api.set_text(crate::start_api_label(&cfg.api.bind));
        }
        self.engine = engine;
        self.history_mtime = None;
        self.refresh_recent();
    }

    fn menu_item(&self, id: &str) -> Option<MenuItem> {
        self.items.menu.items().into_iter().find_map(|i| match i {
            MenuItemKind::MenuItem(i) if i.id().0 == id => Some(i),
            _ => None,
        })
    }

    /// From the periodic tick: pick up a config edited outside the app, put
    /// a waiting one into effect, and keep the open window's status current.
    pub(crate) fn settings_tick(&mut self) {
        if self.settings.watch.settled(stamp(&self.config_path)) {
            self.take_outside_edits();
        }
        self.apply_pending();
        if self.settings.relaunch_waits.is_some() {
            self.settings.relaunch_waits = self.holding_relaunch();
        }
        self.refresh_settings();
    }

    /// Read the file again if something other than Bugle wrote it.
    fn take_outside_edits(&mut self) {
        // Before reading: a write after that is then noticed as well.
        let now = stamp(&self.config_path);
        if now == self.settings.watch.known || self.settings.smoke_original() {
            return;
        }
        self.settings.watch.know(now);
        match Config::load_with_warnings(&self.config_path) {
            Ok((cfg, warnings)) => {
                tracing::info!("the config file changed");
                let problems = config_problems(&cfg, warnings);
                self.config_changed(cfg);
                self.config_ignored(&problems);
            }
            Err(e) => self.config_error("The config file has a mistake; Bugle keeps the settings it has.", &e),
        }
    }

    fn open_url(&self, url: &str) {
        if let Err(e) = platform::open_url(url) {
            self.toast_error(&format!("{e:#}"));
        }
    }

    fn edit_config_file(&self) {
        if let Err(e) = config_edit::ensure_exists(&self.config_path) {
            return self.toast_error(&format!("Could not create the config file: {e:#}"));
        }
        let (path, proxy) = (self.config_path.clone(), self.proxy.clone());
        // Waits for the other app, so not on the main thread.
        std::thread::spawn(move || {
            if let Err(e) = platform::open_text_file(&path) {
                proxy.send(AppEvent::Problem(format!("Could not open {}: {e:#}", path.display())));
            }
        });
    }

    fn holding_relaunch(&self) -> Option<Holding> {
        if video_editor_window::export_running() {
            Some(Holding::Export)
        } else if video_editor_window::unsaved() {
            Some(Holding::VideoEditor)
        } else if platform::unsaved_window() {
            Some(Holding::Unsaved)
        } else {
            self.holding_config().filter(|h| *h != Holding::Api)
        }
    }

    fn relaunch(&mut self, control_flow: &mut ControlFlow) {
        // Said in the window, not in an alert: a modal one would stop the
        // event loop that is calling this.
        self.settings.relaunch_waits = self.holding_relaunch();
        if self.settings.relaunch_waits.is_some() {
            return;
        }
        let launch = self.settings.launch.clone();
        let from_welcome = self.settings.section == settings::WELCOME;
        match relaunch::spawn(launch.config.as_deref(), launch.serve || self.api.is_some(), from_welcome) {
            Ok(()) => {
                tracing::info!("relaunching");
                self.quit(control_flow);
            }
            Err(e) => self.toast_error(&format!("Relaunch: {e:#}")),
        }
    }

    // --- About and the Agent API -------------------------------------------

    /// *About Bugle* and *Check for Updates…*.
    pub(crate) fn run_info(&self, command: Command) {
        match command {
            Command::About => platform::about(env!("CARGO_PKG_VERSION"), PROJECT_URL),
            _ => self.open_url(RELEASES_URL),
        }
    }

    /// The token to start the Agent API with ([`api_token`]), and a word on
    /// it for the user.
    pub(crate) fn api_token(&mut self) -> anyhow::Result<(String, &'static str)> {
        // A token just added by hand is the one to use, not to replace.
        self.take_outside_edits();
        let chosen = self.api_token.choose(&self.settings.saved, &self.config_path)?;
        if let Some(cfg) = chosen.saved {
            self.saved_config(cfg);
        }
        let note = match chosen.unsaved {
            None => "Agents need its token: choose Copy Agent API Token in the menu.",
            Some(e) => {
                tracing::warn!("Agent API: the new token was not saved: {e}");
                "Its token could not be saved and changes when Bugle quits: choose Copy Agent API Token in the menu."
            }
        };
        Ok((chosen.token, note))
    }

    pub(crate) fn api_started(&mut self) {
        self.api_token.show_item(&self.items.menu, "toggle_api");
    }

    pub(crate) fn api_ended(&mut self) {
        self.api_token.hide_item(&self.items.menu);
    }

    pub(crate) fn copy_api_token(&self) {
        match self.api_token.copy() {
            Ok(()) => bugle_platform::toast_show(None, "Agent API token copied", "Send it as \"Authorization: Bearer <token>\".", None, 3.0),
            Err(e) => self.toast_error(&format!("Copy Agent API Token: {e:#}")),
        }
    }
}

impl SettingsState {
    /// `--smoke-test` outside its settings step, where the config file is
    /// the one the run was given.
    fn smoke_original(&self) -> bool {
        self.smoke && self.pretend.is_none()
    }
}

/// The alert for a config the app cannot read, before the event loop runs.
/// `true` to go on with the default settings; otherwise the app should end.
pub fn use_defaults(error: &anyhow::Error, config_path: &Path) -> bool {
    let text = format!(
        "{}\n\nCorrect {} and open Bugle again. Using the defaults this time leaves the file as it is.",
        config_edit::explain(error),
        config_path.display()
    );
    match platform::alert("Bugle can't read its config file", &text, &["Open Config File", "Quit", "Use Defaults This Time"]) {
        0 => {
            if let Err(e) = platform::open_text_file(config_path) {
                platform::alert("The config file could not be opened", &format!("{e:#}\n\nIt is at {}.", config_path.display()), &["Quit"]);
            }
            false
        }
        2 => true,
        _ => false,
    }
}

/// The alert for anything else that keeps the app from starting.
pub fn cannot_start(error: &anyhow::Error) {
    platform::alert("Bugle can't start", &format!("{error:#}"), &["Quit"]);
}

// ---------------------------------------------------------------------------
// --smoke-test
// ---------------------------------------------------------------------------

/// What the smoke step asks of the main thread.
pub enum SmokeAsk {
    /// Use the config file at this path, as if it had been there at launch,
    /// and pretend macOS says this.
    Begin(PathBuf, System),
    /// Pretend macOS says something else from now on.
    Pretend(System),
    Show(&'static str),
    Welcome(Welcome),
    /// Nothing: only answer.
    Look,
    /// Put back what [`SmokeAsk::Begin`] replaced.
    End,
}

pub struct SmokeRequest {
    pub ask: SmokeAsk,
    pub reply: std::sync::mpsc::Sender<SmokeSeen>,
}

/// The app after a [`SmokeRequest`].
pub struct SmokeSeen {
    /// The config in effect.
    pub config: Config,
    /// The status menu: each plain item's id and title.
    pub menu: Vec<(String, String)>,
    /// How many of its items show a key.
    pub keys: usize,
}

/// What the smoke step put aside.
type Original = (Arc<Engine>, PathBuf, Config);

thread_local! {
    static ORIGINAL: std::cell::RefCell<Option<Original>> = const { std::cell::RefCell::new(None) };
}

impl App {
    pub(crate) fn on_settings_smoke(&mut self, req: SmokeRequest) {
        match req.ask {
            SmokeAsk::Begin(path, system) => {
                let original = (self.engine.clone(), self.config_path.clone(), self.settings.saved.clone());
                ORIGINAL.with(|o| *o.borrow_mut() = Some(original));
                self.settings.pretend = Some(system);
                self.hotkeys.suspend();
                self.hotkeys.pretend = true;
                self.config_path = path;
                self.settings.watch = Watch::default();
                self.take_outside_edits();
            }
            SmokeAsk::Pretend(system) => {
                self.settings.pretend = Some(system);
                self.refresh_settings();
            }
            SmokeAsk::Show(section) => self.show_section(section),
            SmokeAsk::Welcome(why) => self.show_welcome(why),
            SmokeAsk::Look => {}
            SmokeAsk::End => {
                platform::close();
                if let Some((engine, path, saved)) = ORIGINAL.with(|o| o.borrow_mut().take()) {
                    self.config_path = path;
                    self.settings.pretend = None;
                    self.hotkeys.suspend();
                    self.hotkeys.pretend = false;
                    self.settings.pending = false;
                    self.note_own_write();
                    self.load_hotkeys(&saved);
                    self.settings.saved = saved;
                    self.adopt(engine);
                }
            }
        }
        // SAFETY: the app's own menu, on the main thread.
        let keys = unsafe { platform::menu_keys(self.items.menu.ns_menu(), false) };
        let menu = self.items.menu.items().iter().filter_map(|i| i.as_menuitem().map(|m| (m.id().0.clone(), m.text()))).collect();
        // Hotkeys take effect without the engine.
        let config = Config { hotkeys: self.settings.saved.hotkeys.clone(), ..self.engine.config.clone() };
        let _ = req.reply.send(SmokeSeen { config, menu, keys });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_are_checked_for_what_needs_them() {
        use Action::*;
        for a in [CaptureArea, CaptureWindow, CaptureScreen, ScrollCapture, RecordVideo, RecordGif, RecordWindow] {
            assert_eq!(missing_permission(a, false, true), Some(Welcome::ScreenRecording), "{a:?}");
            assert_eq!(missing_permission(a, true, true), None, "{a:?}");
        }
        // A recording must stop whatever macOS says meanwhile.
        for a in [StopRecording, OcrLatest, PinLatest, SyncLatest] {
            assert_eq!(missing_permission(a, false, false), None, "{a:?}");
        }
        assert_eq!(missing_permission(ScrollCapture, true, false), Some(Welcome::Accessibility));
        assert_eq!(missing_permission(CaptureArea, true, false), None);
    }

    #[test]
    fn a_config_file_is_read_once_it_is_left_alone() {
        let at = |len| Some((SystemTime::UNIX_EPOCH, len));
        let mut w = Watch::default();
        w.know(at(5));
        assert!(!w.settled(at(5)), "unchanged");
        // Removed and written in two steps, a tick seeing each.
        for now in [None, at(0), at(7)] {
            assert!(!w.settled(now), "{now:?}");
        }
        assert!(w.settled(at(7)));
        w.know(at(7));
        assert!(!w.settled(at(7)));
        // Deleted for good: the defaults apply.
        assert!(!w.settled(None));
        assert!(w.settled(None));
    }

    #[test]
    fn a_sync_that_cannot_work_is_a_problem_of_the_file() {
        let unknown = vec!["unknown key".to_string()];
        assert_eq!(config_problems(&Config::default(), unknown.clone()), unknown);
        let both = "[sync]\nfolder = \"/tmp/x\"\n[sync.s3]\nbucket = \"b\"\nendpoint = \"https://s3.example.com\"\n";
        let problems = config_problems(&toml::from_str(both).unwrap(), unknown);
        assert_eq!(problems.len(), 2);
        assert!(problems[0].starts_with("[sync] sets both `folder` and `s3`"), "the toast shows the first: {problems:?}");
    }

    #[test]
    fn a_first_launch_has_neither_config_history_nor_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config.toml");
        let mut cfg = Config::default();
        cfg.general.history_path = Some(tmp.path().join("data/history.jsonl").display().to_string());
        assert!(first_launch(&cfg, &config));
        std::fs::create_dir(tmp.path().join("data")).unwrap();
        assert!(first_launch(&cfg, &config), "an empty folder is no earlier run");
        std::fs::write(welcome_marker(&cfg), "").unwrap();
        assert!(!first_launch(&cfg, &config));
        std::fs::remove_file(welcome_marker(&cfg)).unwrap();
        std::fs::write(&config, "").unwrap();
        assert!(!first_launch(&cfg, &config));
    }
}
