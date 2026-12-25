//! One Bugle per login session. A second copy (one left in Downloads next to
//! the one in Applications) would add a second status item and register the
//! same hotkeys, which macOS delivers to both. Opening the running copy again
//! is not this: macOS sends that one a reopen event.

use bugle_platform::login_item;
use std::time::{Duration, Instant};

pub const RUNNING_TITLE: &str = "Bugle is already running";
pub const RUNNING_HINT: &str = "Its icon is in the menu bar, at the top right of the screen. A full menu bar can hide it.";
/// For a second copy: the first may be the one to be rid of (on the disk
/// image, in Downloads).
const OTHER_COPY_HINT: &str = "To use this copy instead, quit the running one from its icon in the menu bar first.";

/// When another copy of the app runs, say so and return `true`: this process
/// should then end. Only for the app bundle, so a binary built from source
/// can run beside it. Main thread, before the event loop exists.
pub fn gave_way() -> bool {
    if !login_item::in_app_bundle() || !login_item::other_copy_running() {
        return false;
    }
    tracing::info!("another copy of Bugle is running; this one ends");
    bugle_platform::app_bootstrap();
    bugle_platform::toast_show(None, RUNNING_TITLE, OTHER_COPY_HINT, None, 4.0);
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(4300) {
        bugle_platform::run_loop_once(Duration::from_millis(100));
    }
    true
}
