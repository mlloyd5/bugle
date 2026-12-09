//! `--smoke-test` step for *Open at Login*: registers the app as a login
//! item and unregisters it again, through the menu item's own code
//! ([`LoginMenu::toggle`] on the main thread, as a click runs it), checking
//! after each what macOS reports (`SMAppService.mainAppService.status`) and
//! that the item's check mark and title follow it, both on the item and in
//! the open status menu. With screenshots on ([`smoke_shots`]), a picture of
//! the open menu after each.
//!
//! Registering adds a real login item to the account the app runs in, so
//! the step runs only with `BUGLE_SMOKE_LOGIN_ITEM=1` (which `cargo xtask
//! smoke-vm` sets in its throwaway guest, and a host run never sets by
//! itself) and only from an app bundle, and is skipped when the app is
//! already registered (that item is the user's, and is left as it is).
//!
//! A registration macOS takes may be enabled at once or wait for the user's
//! approval in System Settings (`RequiresApproval`; the toggle then opens
//! System Settings, as a click does); either passes, and the step says
//! which. Unregistering goes through the toggle when the item is enabled
//! (what a click on a checked item does) and straight through
//! [`login_item::set_enabled`] while it waits for approval (a click then only
//! opens System Settings). Whatever happens, a failed check or a panic
//! included, the app is unregistered before the step returns.

use crate::login::{self, LoginMenu};
use crate::{saving_smoke, AppEvent, Proxy};
use bugle_platform::login_item::{self, LoginItemStatus};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

/// The opt-in, `1` to run the step.
const OPT_IN: &str = "BUGLE_SMOKE_LOGIN_ITEM";
/// How long a status may take to settle after a request.
const SETTLE: Duration = Duration::from_secs(3);

/// What the main thread should do with the menu item.
#[derive(Debug, Clone, Copy)]
pub enum Ask {
    /// Re-read the status and set the item from it ([`LoginMenu::sync`]).
    Sync,
    /// What a click on the item runs ([`LoginMenu::toggle`]).
    Toggle,
    /// Unregister ([`login_item::set_enabled`]), then sync.
    Unregister,
}

/// A request for the main thread ([`answer`]).
pub struct Request {
    ask: Ask,
    reply: Sender<Option<Seen>>,
}

/// What the main thread saw after doing what was asked.
#[derive(Debug, Clone)]
pub struct Seen {
    /// What the call returned (for [`Ask::Toggle`] and [`Ask::Unregister`]).
    pub returned: Option<String>,
    /// What macOS reports now.
    pub status: LoginItemStatus,
    /// The menu item's check mark and title.
    pub checked: bool,
    pub title: String,
}

/// Main thread: do what `req` asks with the app's *Open at Login* item
/// (`None` when it has none) and reply with what it shows then.
pub fn answer(menu: Option<&mut LoginMenu>, req: Request) {
    let seen = menu.map(|m| {
        let returned = match req.ask {
            Ask::Sync => {
                m.sync();
                None
            }
            Ask::Toggle => Some(match m.toggle() {
                Ok(None) => "Ok".to_string(),
                Ok(Some(hint)) => format!("Ok, needs approval ({hint:?})"),
                Err(e) => format!("Err({e:#})"),
            }),
            Ask::Unregister => {
                let r = login_item::set_enabled(false);
                m.sync();
                Some(match r {
                    Ok(s) => format!("Ok({s:?})"),
                    Err(e) => format!("Err({e:#})"),
                })
            }
        };
        Seen { returned, status: login_item::status(), checked: m.item.is_checked(), title: m.item.text() }
    });
    let _ = req.reply.send(seen);
}

fn ask(proxy: &Proxy, ask: Ask) -> Result<Seen, String> {
    let (reply, rx) = mpsc::channel();
    proxy.send(AppEvent::LoginItem(Request { ask, reply }));
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Some(seen)) => Ok(seen),
        Ok(None) => Err("the status menu has no Open at Login item, though the app runs from a bundle".into()),
        Err(_) => Err(format!("no answer from the main thread to {ask:?}")),
    }
}

fn say(msg: impl AsRef<str>) {
    eprintln!("smoke test: open at login: {}", msg.as_ref());
}

/// Run the step. `Err` carries its failures (each also printed as a detail
/// line above it); a skip is `Ok`. Whenever registering was tried, the app
/// is unregistered before this returns.
pub fn smoke(proxy: &Proxy) -> Result<(), String> {
    if !std::env::var_os(OPT_IN).is_some_and(|v| v == "1") {
        say(format!("skipped (registers a real login item; set {OPT_IN}=1 to run it, as `cargo xtask smoke-vm` does in its VM)"));
        return Ok(());
    }
    if !login_item::in_app_bundle() {
        say("skipped (not running from an app bundle, where Open at Login is not offered)");
        return Ok(());
    }
    let before = login_item::status();
    if before.is_registered() {
        say(format!("skipped (already registered: {before:?}; that login item is left as it is)"));
        return Ok(());
    }
    let mut failures = Vec::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(proxy, &mut failures)));
    if result.is_err() {
        failures.push("the step panicked".into());
    }
    cleanup(proxy, &mut failures);
    if failures.is_empty() {
        return Ok(());
    }
    for f in &failures {
        say(format!("FAIL detail: {f}"));
    }
    Err(failures.join("; "))
}

/// Ask for a sync until `done` holds for what it shows or [`SETTLE`] passes;
/// the last answer and how long it took.
fn settle(proxy: &Proxy, first: Seen, done: impl Fn(&Seen) -> bool) -> Result<(Seen, Duration), String> {
    let t = Instant::now();
    let mut seen = first;
    while !done(&seen) && t.elapsed() < SETTLE {
        std::thread::sleep(Duration::from_millis(250));
        seen = ask(proxy, Ask::Sync)?;
    }
    Ok((seen, t.elapsed()))
}

/// Check that the item shows `seen.status` (checked only when enabled, the
/// approval title while it waits for approval).
fn check_item(state: &str, seen: &Seen, failures: &mut Vec<String>) {
    let (want_checked, want_title) = (seen.status.is_enabled(), login::title(seen.status));
    say(format!(
        "{state}: menu item checked {} (want {want_checked}), title {:?} (want {want_title:?})",
        seen.checked, seen.title
    ));
    if seen.checked != want_checked || seen.title != want_title {
        failures.push(format!(
            "{state}: the item reads checked {} {:?} for status {:?}, not checked {want_checked} {want_title:?}",
            seen.checked, seen.title, seen.status
        ));
    }
}

/// Open the status menu (shot `shot`) and check its *Open at Login* entry
/// against `status`.
fn check_open_menu(proxy: &Proxy, shot: &'static str, state: &str, status: LoginItemStatus, failures: &mut Vec<String>) {
    let sample = match saving_smoke::read_open_menu(proxy, shot, "open at login") {
        Ok(s) => s,
        Err(e) => return failures.push(format!("{state}: reading the open menu: {e:#}")),
    };
    let items = sample["items"].as_array().cloned().unwrap_or_default();
    let at = items.iter().position(|i| i.as_str().is_some_and(|t| t.starts_with(login::TITLE)));
    let title = at.and_then(|i| items[i].as_str());
    let checked = at.and_then(|i| sample["checked"][i].as_bool());
    let (want_checked, want_title) = (status.is_enabled(), login::title(status));
    say(format!(
        "{state}: open menu entry {title:?} checked {checked:?} (want {want_title:?} checked Some({want_checked}))"
    ));
    if title != Some(want_title) || checked != Some(want_checked) {
        failures.push(format!(
            "{state}: the open menu shows {title:?} checked {checked:?}, not {want_title:?} checked {want_checked}"
        ));
    }
}

fn run(proxy: &Proxy, failures: &mut Vec<String>) {
    let before = match ask(proxy, Ask::Sync) {
        Ok(s) => s,
        Err(e) => return failures.push(e),
    };
    say(format!("before: status {:?}", before.status));
    check_item("before", &before, failures);

    // Register: what a click on the unchecked item runs.
    let clicked = match ask(proxy, Ask::Toggle) {
        Ok(s) => s,
        Err(e) => return failures.push(e),
    };
    say(format!(
        "register (the item's toggle) → {}; status {:?}",
        clicked.returned.as_deref().unwrap_or("?"),
        clicked.status
    ));
    // RequiresApproval may still become Enabled: give it a moment.
    let (registered, after) = match settle(proxy, clicked, |s| s.status == LoginItemStatus::Enabled) {
        Ok(r) => r,
        Err(e) => return failures.push(e),
    };
    say(format!(
        "registered: status {:?} after {:.1}s ({})",
        registered.status,
        after.as_secs_f64(),
        match registered.status {
            LoginItemStatus::Enabled => "enabled: will open at login",
            LoginItemStatus::RequiresApproval => "registered, waiting for approval in System Settings",
            _ => "not registered",
        }
    ));
    if !registered.status.is_registered() {
        failures.push(format!("registering left the status at {:?}, not Enabled or RequiresApproval", registered.status));
    }
    check_item("registered", &registered, failures);
    check_open_menu(proxy, "login-item-registered", "registered", registered.status, failures);

    // Unregister: a click on the checked item when enabled; while it waits
    // for approval a click only opens System Settings, so directly.
    let how = if registered.status.is_enabled() { Ask::Toggle } else { Ask::Unregister };
    let undone = match ask(proxy, how) {
        Ok(s) => s,
        Err(e) => return failures.push(e),
    };
    say(format!(
        "unregister ({}) → {}; status {:?}",
        if matches!(how, Ask::Toggle) { "the item's toggle" } else { "set_enabled(false)" },
        undone.returned.as_deref().unwrap_or("?"),
        undone.status
    ));
    let (unregistered, after) = match settle(proxy, undone, |s| !s.status.is_registered()) {
        Ok(r) => r,
        Err(e) => return failures.push(e),
    };
    say(format!("unregistered: status {:?} after {:.1}s", unregistered.status, after.as_secs_f64()));
    if unregistered.status.is_registered() {
        failures.push(format!("unregistering left the status at {:?}", unregistered.status));
    }
    check_item("unregistered", &unregistered, failures);
    check_open_menu(proxy, "login-item-unregistered", "unregistered", unregistered.status, failures);
}

/// Unregister if still registered (straight through the platform call, so
/// it works even when the main thread does not answer) and check it took.
fn cleanup(proxy: &Proxy, failures: &mut Vec<String>) {
    let status = login_item::status();
    if status.is_registered() {
        let r = login_item::set_enabled(false);
        say(format!("clean-up: still {status:?}, unregistered → {r:?}"));
        let t = Instant::now();
        while login_item::status().is_registered() && t.elapsed() < SETTLE {
            std::thread::sleep(Duration::from_millis(250));
        }
        let now = login_item::status();
        if now.is_registered() {
            failures.push(format!("clean-up: still registered ({now:?}) after unregistering"));
        }
        let _ = ask(proxy, Ask::Sync);
    }
    say(format!("after: status {:?}", login_item::status()));
}
