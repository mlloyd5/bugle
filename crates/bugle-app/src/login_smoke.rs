//! `--smoke-test` step for *Open at Login*: registers the app as a login
//! item and unregisters it again through the menu item's own code
//! ([`LoginMenu::toggle`], called on the main thread; not through the menu
//! event, so the app's toast for a pending approval and the menu's own flip
//! of the mark are left out), checking after each what macOS reports
//! (`SMAppService.mainAppService.status`) and that the item's check mark and
//! title follow it, both on the item and in the open status menu. With
//! screenshots on ([`smoke_shots`]), a picture of the open menu after each.
//!
//! Registering adds a real login item to the account the app runs in (macOS
//! shows its own notification about it), so the step runs only with
//! `BUGLE_SMOKE_LOGIN_ITEM=1` (which `cargo xtask smoke-vm` sets in its
//! throwaway guest), only on a virtual machine (`kern.hv_vmm_present`; never
//! on a physical Mac, even with the variable set), only from an app bundle,
//! and only when macOS reports this bundle as not registered ([`gate`]).
//!
//! A registration macOS takes may be enabled at once or wait for the user's
//! approval in System Settings (`RequiresApproval`; the toggle then opens
//! System Settings, as a click does); either passes, and the step says
//! which. Unregistering goes through the toggle when the item is enabled
//! (what a click on a checked item does) and straight through
//! [`login_item::set_enabled`] while it waits for approval (a click then only
//! opens System Settings). After a failed check or a panic the step
//! unregisters before it returns, or reports that it could not; if the app
//! quits while the step may have registered (or a request it gave up on runs
//! late), the main loop unregisters on its way out ([`on_exit`]). A process
//! killed outright leaves the item registered.

use crate::login::{self, LoginMenu};
use crate::{saving_smoke, AppEvent, Proxy};
use bugle_platform::login_item::{self, LoginItemStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The opt-in, `1` to run the step.
const OPT_IN: &str = "BUGLE_SMOKE_LOGIN_ITEM";
/// How long a status may take to settle after a request.
const SETTLE: Duration = Duration::from_secs(3);
/// Where a person removes a login item the step left behind.
const REMOVE_HINT: &str = "remove it in System Settings → General → Login Items";

/// Set before the step first asks to register, cleared once macOS reports
/// the app not registered again: while set, [`on_exit`] unregisters.
static MAY_BE_REGISTERED: AtomicBool = AtomicBool::new(false);

/// What the main thread should do with the menu item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Re-read the status and set the item from it ([`LoginMenu::sync`]).
    Sync,
    /// Register: [`LoginMenu::toggle`], only while macOS reports the app
    /// not registered (a toggle on an enabled item unregisters).
    Register,
    /// Unregister an enabled item: [`LoginMenu::toggle`], only while macOS
    /// reports it enabled.
    ToggleOff,
    /// Unregister ([`login_item::set_enabled`]), then sync.
    Unregister,
}

/// A request for the main thread ([`answer`]).
pub struct Request {
    ask: Ask,
    /// Set by the step when it gave up waiting: the request is then dropped.
    cancelled: Arc<AtomicBool>,
    reply: Sender<Option<Seen>>,
}

/// What the main thread saw after doing what was asked.
#[derive(Debug, Clone)]
pub struct Seen {
    /// What the call returned (for every ask but [`Ask::Sync`]).
    pub returned: Option<String>,
    /// What macOS reported in the read the item was set from.
    pub status: LoginItemStatus,
    /// The menu item's check mark and title.
    pub checked: bool,
    pub title: String,
}

/// Not registered, as macOS reports a bundle that never was (`NotFound`) or
/// no longer is (`NotRegistered`).
fn unregistered(s: LoginItemStatus) -> bool {
    matches!(s, LoginItemStatus::NotRegistered | LoginItemStatus::NotFound)
}

/// Whether the step runs: `Ok` to run, else why it is skipped. Needs the
/// opt-in, a virtual machine (`None`: unreadable, which counts as not), an
/// app bundle and a status that says not registered.
fn gate(opt_in: bool, in_bundle: bool, vm: Option<bool>, status: LoginItemStatus) -> Result<(), String> {
    if !opt_in {
        return Err(format!("registers a real login item; set {OPT_IN}=1 to run it in a virtual machine, as `cargo xtask smoke-vm` does"));
    }
    if vm != Some(true) {
        return Err(format!(
            "{OPT_IN}=1, but this is not a virtual machine (kern.hv_vmm_present {}); the step never runs on a physical Mac",
            match vm {
                Some(v) => u8::from(v).to_string(),
                None => "unreadable".into(),
            }
        ));
    }
    if !in_bundle {
        return Err("not running from an app bundle, where Open at Login is not offered".into());
    }
    if !unregistered(status) {
        return Err(format!("macOS reports this bundle as {status:?}, not unregistered; that login item is left as it is"));
    }
    Ok(())
}

/// Main thread: do what `req` asks with the app's *Open at Login* item
/// (`None` when it has none) and reply with what it shows then. A request
/// the step gave up on is dropped.
pub fn answer(menu: Option<&mut LoginMenu>, req: Request) {
    if req.cancelled.load(Ordering::SeqCst) {
        eprintln!("smoke test: open at login: dropped {:?}, which the step gave up waiting for", req.ask);
        return;
    }
    let seen = menu.map(|m| {
        let toggle = |m: &mut LoginMenu| match m.toggle() {
            Ok(None) => "Ok".to_string(),
            Ok(Some(hint)) => format!("Ok, needs approval ({hint:?})"),
            Err(e) => format!("Err({e:#})"),
        };
        let returned = match req.ask {
            Ask::Sync => None,
            Ask::Register => Some(match login_item::status() {
                s if unregistered(s) => toggle(m),
                s => format!("not toggled: macOS reports {s:?}"),
            }),
            Ask::ToggleOff => Some(match login_item::status() {
                LoginItemStatus::Enabled => toggle(m),
                s => format!("not toggled: macOS reports {s:?}"),
            }),
            Ask::Unregister => Some(match login_item::set_enabled(false) {
                Ok(s) => format!("Ok({s:?})"),
                Err(e) => format!("Err({e:#})"),
            }),
        };
        // One read sets the item and is the status reported with it.
        let status = m.sync();
        Seen { returned, status, checked: m.item.is_checked(), title: m.item.text() }
    });
    let _ = req.reply.send(seen);
}

/// Main thread, as the app's event loop ends: unregister if the step may
/// have left the app registered (the app quit during the step, or a request
/// it gave up on registered late).
pub fn on_exit() {
    if !MAY_BE_REGISTERED.load(Ordering::SeqCst) {
        return;
    }
    let status = login_item::status();
    if unregistered(status) {
        return;
    }
    let r = login_item::set_enabled(false);
    eprintln!("smoke test: open at login: on exit: still {status:?}, unregistered → {r:?}; now {:?}", login_item::status());
    if !unregistered(login_item::status()) {
        eprintln!("smoke test: open at login: on exit: still registered; {REMOVE_HINT}");
    }
}

fn ask(proxy: &Proxy, ask: Ask) -> Result<Seen, String> {
    let (reply, rx) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    proxy.send(AppEvent::LoginItem(Request { ask, cancelled: cancelled.clone(), reply }));
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Some(seen)) => Ok(seen),
        Ok(None) => Err("the status menu has no Open at Login item, though the app runs from a bundle".into()),
        Err(_) => {
            cancelled.store(true, Ordering::SeqCst);
            Err(format!("no answer from the main thread to {ask:?}"))
        }
    }
}

fn say(msg: impl AsRef<str>) {
    eprintln!("smoke test: open at login: {}", msg.as_ref());
}

/// Run the step. `Err` carries its failures (each also printed as a detail
/// line above it); a skip is `Ok`. Whenever registering was tried, the app
/// is unregistered before this returns, or a failure says it could not be.
pub fn smoke(proxy: &Proxy) -> Result<(), String> {
    let opt_in = std::env::var_os(OPT_IN).is_some_and(|v| v == "1");
    let vm = login_item::virtual_machine();
    let in_bundle = login_item::in_app_bundle();
    let before = login_item::status();
    say(format!(
        "{OPT_IN}{}, virtual machine (kern.hv_vmm_present) {vm:?}, app bundle {in_bundle}, status {before:?}",
        if opt_in { "=1" } else { " not 1" }
    ));
    if let Err(why) = gate(opt_in, in_bundle, vm, before) {
        say(format!("skipped ({why})"));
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
    MAY_BE_REGISTERED.store(true, Ordering::SeqCst);
    let clicked = match ask(proxy, Ask::Register) {
        Ok(s) => s,
        Err(e) => return failures.push(e),
    };
    say(format!(
        "register (LoginMenu::toggle) → {}; status {:?}",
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
    let how = if registered.status.is_enabled() { Ask::ToggleOff } else { Ask::Unregister };
    let undone = match ask(proxy, how) {
        Ok(s) => s,
        Err(e) => return failures.push(e),
    };
    say(format!(
        "unregister ({}) → {}; status {:?}",
        if how == Ask::ToggleOff { "LoginMenu::toggle" } else { "set_enabled(false)" },
        undone.returned.as_deref().unwrap_or("?"),
        undone.status
    ));
    let (gone, after) = match settle(proxy, undone, |s| unregistered(s.status)) {
        Ok(r) => r,
        Err(e) => return failures.push(e),
    };
    say(format!("unregistered: status {:?} after {:.1}s", gone.status, after.as_secs_f64()));
    if !unregistered(gone.status) {
        failures.push(format!("unregistering left the status at {:?}, not NotRegistered or NotFound", gone.status));
    }
    check_item("unregistered", &gone, failures);
    check_open_menu(proxy, "login-item-unregistered", "unregistered", gone.status, failures);
}

/// Unregister if not reported unregistered (straight through the platform
/// call, so it works even when the main thread does not answer) and check
/// it took.
fn cleanup(proxy: &Proxy, failures: &mut Vec<String>) {
    let status = login_item::status();
    if !unregistered(status) {
        let r = login_item::set_enabled(false);
        say(format!("clean-up: still {status:?}, unregistered → {r:?}"));
        let t = Instant::now();
        while !unregistered(login_item::status()) && t.elapsed() < SETTLE {
            std::thread::sleep(Duration::from_millis(250));
        }
        let _ = ask(proxy, Ask::Sync);
    }
    let now = login_item::status();
    if unregistered(now) {
        MAY_BE_REGISTERED.store(false, Ordering::SeqCst);
    } else {
        failures.push(format!("clean-up: still registered ({now:?}) after unregistering; {REMOVE_HINT}"));
    }
    say(format!("after: status {now:?}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use LoginItemStatus::*;

    #[test]
    fn runs_only_opted_in_in_a_vm_bundle_not_registered() {
        assert_eq!(gate(true, true, Some(true), NotRegistered), Ok(()));
        assert_eq!(gate(true, true, Some(true), NotFound), Ok(()));
        let skip = |opt_in, in_bundle, vm, status| gate(opt_in, in_bundle, vm, status).unwrap_err();
        assert!(skip(false, true, Some(true), NotFound).contains("set BUGLE_SMOKE_LOGIN_ITEM=1"));
        // A physical Mac, or one that cannot tell: never, even opted in.
        assert!(skip(true, true, Some(false), NotFound).contains("kern.hv_vmm_present 0"));
        assert!(skip(true, true, None, NotFound).contains("unreadable"));
        assert!(skip(true, false, Some(true), NotFound).contains("app bundle"));
        for s in [Enabled, RequiresApproval, Unknown] {
            assert!(skip(true, true, Some(true), s).contains("left as it is"), "{s:?}");
        }
    }
}
