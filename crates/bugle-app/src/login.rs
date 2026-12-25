//! The *Open at Login* menu item. Offered only when running from Bugle.app,
//! since `SMAppService` registers the bundle, not a bare executable.
//!
//! The check mark follows what macOS reports (re-read every few seconds, so
//! changes made in System Settings show up): checked only when the item will
//! actually launch, with a "needs approval" title while the user still has to
//! allow it.

use anyhow::Result;
use bugle_platform::login_item::{self, LoginItemStatus};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use tray_icon::menu::CheckMenuItem;

pub const MENU_ID: &str = "login_item";
/// The item's title, and its title while the user still has to approve it.
pub const TITLE: &str = "Open at Login";
pub const TITLE_NEEDS_APPROVAL: &str = "Open at Login (needs approval)";
const APPROVAL_HINT: &str = "Allow Bugle in System Settings → General → Login Items";
const TEMPORARY_HINT: &str = "Open at Login: quit Bugle, move it to your Applications folder and open it from there first";
const REFRESH_EVERY: Duration = Duration::from_secs(5);

pub struct LoginMenu {
    pub item: CheckMenuItem,
    /// What macOS last said; `None` until it first answered, when the item is
    /// greyed out (a click toggles, so it needs a state the user can see).
    status: Option<LoginItemStatus>,
    last_refresh: Instant,
    /// A read under way on a thread of its own: macOS can take seconds to
    /// answer on a busy Mac, and the menu must not wait for that.
    reading: Option<Receiver<LoginItemStatus>>,
}

impl LoginMenu {
    /// The check item, or `None` outside an app bundle.
    pub fn new() -> Option<Self> {
        if !login_item::in_app_bundle() {
            return None;
        }
        let item = CheckMenuItem::with_id(MENU_ID, TITLE, false, false, None);
        let mut menu = Self { item, status: None, last_refresh: Instant::now(), reading: None };
        menu.read();
        Some(menu)
    }

    /// Re-reads the status every few seconds, without waiting for the answer;
    /// call from the periodic tick.
    pub fn refresh(&mut self) {
        match self.reading.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => {}
            Some(Ok(status)) => {
                self.reading = None;
                if self.status != Some(status) {
                    tracing::debug!("open at login: {status:?}");
                }
                self.show(status);
            }
            _ if self.last_refresh.elapsed() >= REFRESH_EVERY => self.read(),
            _ => {}
        }
    }

    fn read(&mut self) {
        self.last_refresh = Instant::now();
        let (tx, rx) = mpsc::channel();
        let started = std::thread::Builder::new().name("bugle-login-item".into()).spawn(move || {
            let _ = tx.send(login_item::status());
        });
        self.reading = started.is_ok().then_some(rx);
    }

    /// The status as of the last read, usually a few seconds old at most;
    /// `None` before the first answer.
    pub fn status(&self) -> Option<LoginItemStatus> {
        self.status
    }

    /// Acts on a click: unregister when enabled, send the user to System
    /// Settings when approval is pending, register otherwise. Returns a hint
    /// to show when the user still has to approve the item, or to move the
    /// app before it can be registered.
    pub fn toggle(&mut self) -> Result<Option<String>> {
        let result = match login_item::status() {
            LoginItemStatus::Enabled => login_item::set_enabled(false).map(|_| None),
            LoginItemStatus::RequiresApproval => Ok(Some(())),
            // macOS would remember a place that is gone after the next eject
            // or restart.
            _ if bugle_platform::settings::temporary_location() => {
                self.sync();
                return Ok(Some(TEMPORARY_HINT.to_string()));
            }
            _ => match login_item::set_enabled(true) {
                Ok(LoginItemStatus::RequiresApproval) => Ok(Some(())),
                Ok(_) => Ok(None),
                // Registering an item the user disallowed fails ("operation
                // not permitted") while the status becomes RequiresApproval.
                Err(_) if login_item::status() == LoginItemStatus::RequiresApproval => Ok(Some(())),
                Err(e) => Err(e),
            },
        };
        // The menu flips the mark on click; show what macOS actually has.
        let status = self.sync();
        tracing::info!("open at login: {status:?}");
        match result? {
            Some(()) => {
                login_item::open_settings();
                Ok(Some(APPROVAL_HINT.to_string()))
            }
            None => Ok(None),
        }
    }

    /// Reads the status now and sets the check mark and title from it.
    pub fn sync(&mut self) -> LoginItemStatus {
        self.last_refresh = Instant::now();
        // An answer still on its way may be from before a change.
        self.reading = None;
        let status = login_item::status();
        self.show(status);
        status
    }

    fn show(&mut self, status: LoginItemStatus) {
        self.item.set_checked(status.is_enabled());
        self.item.set_text(title(status));
        self.item.set_enabled(true);
        self.status = Some(status);
    }
}

/// The item's title for `status`.
pub fn title(status: LoginItemStatus) -> &'static str {
    if status == LoginItemStatus::RequiresApproval {
        TITLE_NEEDS_APPROVAL
    } else {
        TITLE
    }
}
