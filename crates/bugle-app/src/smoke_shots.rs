//! Screenshots of the menu-bar UI for a person to look at, taken at chosen
//! `--smoke-test` steps when `BUGLE_SMOKE_SCREENSHOTS` names a folder
//! (`cargo xtask smoke-vm` sets it in the guest and copies the folder back).
//! The steps check the same states by reading them; these pictures show
//! what they look like: the recording timer, the menu and the toast while
//! another process records, the live level meter, the *Saving…* states, the
//! notices for a recording that stopped by itself.
//!
//! Each shot is the main display (`NN-<name>.png`), the rightmost
//! [`BAR_WIDTH`] points of the menu bar (`NN-<name>-bar.png`, the same strip
//! of the display every time, so the timer's width can be compared between
//! shots) and, while a menu, toast or quick-access panel of this app is up, a
//! crop around it and the status item (`NN-<name>-crop.png`). They are
//! captured through ScreenCaptureKit from a worker thread, so the main thread
//! keeps running (an open menu keeps tracking). Toasts and quick-access
//! panels are kept out of screen captures by design; while shots are on they
//! are let in ([`init`]). A shot that fails is reported on a `smoke test:
//! screenshot` line and does not fail the run: the pictures are for review,
//! the checks are elsewhere. One thing is checked here: a shot shows only
//! the notices its step is about ([`shoot`] none, [`shoot_notices`] the ones
//! named), so a toast or panel left up (by an earlier step, or a stray one of
//! this step) fails the run rather than sitting unnoticed in a picture about
//! something else. Notices are told by the window numbers the shim noted
//! when it showed them ([`bugle_platform::notice_window_ids`]).

use bugle_core::{Rect, WindowInfo};
use image::RgbaImage;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The folder named by `BUGLE_SMOKE_SCREENSHOTS`, if any.
fn folder() -> Option<PathBuf> {
    std::env::var_os("BUGLE_SMOKE_SCREENSHOTS").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Whether shots are taken at all.
pub fn enabled() -> bool {
    folder().is_some()
}

/// Numbers the shots in the order they were taken.
static NEXT: AtomicU32 = AtomicU32::new(1);
/// The app's `NSStatusItem`, set once on the main thread ([`set_status_item`]).
static STATUS_ITEM: AtomicUsize = AtomicUsize::new(0);

/// The window level of an open menu (`NSPopUpMenuWindowLevel`).
const MENU_LEVEL: i32 = 101;
/// Points kept around the status item, menu and toast in the crop.
const MARGIN: f64 = 24.0;
/// How much of the menu bar, from the display's right edge, the bar strip
/// shows.
const BAR_WIDTH: f64 = 400.0;

fn say(msg: impl AsRef<str>) {
    eprintln!("smoke test: screenshot {}", msg.as_ref());
}

/// When shots are on: let toasts and quick-access panels into screen
/// captures.
pub fn init() {
    if enabled() {
        bugle_platform::toast_set_capturable(true);
    }
}

/// Main thread, once: remember the status item, so a shot can find it on
/// screen (on recent macOS its window is not this process's in the window
/// list).
pub fn set_status_item(tray: &tray_icon::TrayIcon) {
    if let Some(item) = tray.ns_status_item() {
        // The tray icon keeps the item alive as long as the app runs.
        STATUS_ITEM.store(&*item as *const _ as usize, Ordering::SeqCst);
    }
}

/// The status item's frame found by the last shot that could ask for it.
static LAST_FRAME: std::sync::Mutex<Option<Rect>> = std::sync::Mutex::new(None);

/// The status item's frame on screen (global points, top-left origin), and
/// whether it is the one the last shot found. While a menu of this app is
/// open it is not asked: the frame comes from the main thread, which then
/// runs the menu's tracking loop and does not serve the main queue (the
/// request would wait out its second), and a request posted to it must not
/// add a wake-up of the main run loop to the level-meter step's count.
fn status_item_frame(menu_open: bool) -> Option<(Rect, bool)> {
    let item = STATUS_ITEM.load(Ordering::SeqCst);
    let mut last = LAST_FRAME.lock().unwrap_or_else(|e| e.into_inner());
    let ask = item != 0 && !menu_open;
    // SAFETY: set from the tray icon, which lives as long as the app.
    match ask.then(|| unsafe { bugle_platform::status_item_frame(item as *mut std::ffi::c_void) }).flatten() {
        Some(r) => {
            *last = Some(r);
            Some((r, false))
        }
        None => last.map(|r| (r, true)),
    }
}

/// A window of this process's on screen: an open menu, or a notice (a
/// toast or a quick-access panel).
#[derive(Debug)]
enum Shown {
    Menu(WindowInfo),
    Notice(WindowInfo),
}

impl Shown {
    fn window(&self) -> &WindowInfo {
        match self {
            Shown::Menu(w) | Shown::Notice(w) => w,
        }
    }
}

/// The menus and notices of process `pid` among `ws` (the on-screen window
/// list). A notice is told by its window number, which the shim noted when
/// it showed it (`notices`, [`bugle_platform::notice_window_ids`]), not by
/// its level or size: other windows of the app share the status level (on
/// macOS 15 and earlier the status item's own window), and a panel with
/// many buttons is wider than a toast. A menu is told by its level. Windows
/// that are fully transparent or empty are not shown.
fn classify(ws: Vec<WindowInfo>, pid: i32, notices: &[u32]) -> Vec<Shown> {
    ws.into_iter()
        .filter(|w| w.pid == pid && w.alpha > 0.0 && w.frame.w > 0.0 && w.frame.h > 0.0)
        .filter_map(|w| {
            if notices.contains(&w.id) {
                Some(Shown::Notice(w))
            } else if w.layer == MENU_LEVEL {
                Some(Shown::Menu(w))
            } else {
                None
            }
        })
        .collect()
}

/// This process's on-screen menus and notices.
fn menus_and_notices() -> Vec<Shown> {
    let notices = bugle_platform::notice_window_ids();
    classify(bugle_platform::windows(true).unwrap_or_default(), std::process::id() as i32, &notices)
}

/// The window ids of this app's notices (toasts and quick-access panels) on
/// screen, a fading one included. A new toast is a new window (one shown
/// over another replaces it), so a toast appeared when an id not seen
/// before is listed.
pub fn toast_ids() -> std::collections::HashSet<u32> {
    menus_and_notices()
        .iter()
        .filter_map(|s| match s {
            Shown::Notice(w) => Some(w.id),
            Shown::Menu(_) => None,
        })
        .collect()
}

/// Whether one of this process's menus is open on screen.
pub fn menu_open() -> bool {
    menus_and_notices().iter().any(|s| matches!(s, Shown::Menu(_)))
}

/// The notices among `shown` that are not in `about`, each as "window <id>
/// at <x>,<y> <w>×<h>" (points).
fn extra_notices(shown: &[Shown], about: &[u32]) -> Vec<String> {
    shown
        .iter()
        .filter_map(|s| match s {
            Shown::Notice(w) if !about.contains(&w.id) => {
                let f = w.frame;
                Some(format!("window {} at {:.0},{:.0} {:.0}×{:.0}", w.id, f.x, f.y, f.w, f.h))
            }
            _ => None,
        })
        .collect()
}

/// Set once a shot showed a notice it is not about: the run fails once.
static EXTRA_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Take shot `name` now, of something that is not a notice: no toast or
/// quick-access panel of this app may be on screen. Returns at once when
/// shots are off.
pub fn shoot(name: &str) {
    shoot_notices(name, &[]);
}

/// Take shot `name` now, of the toasts or quick-access panels with window
/// ids `notices` ([`toast_ids`]). Any other toast or panel of this app on
/// screen as the shot is taken is printed on a line of its own (`… not what
/// the shot is about: …`), and the first such shot fails the run. Returns at
/// once when shots are off.
pub fn shoot_notices(name: &str, notices: &[u32]) {
    let Some(dir) = folder() else { return };
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let stem = format!("{n:02}-{name}");
    match take(&dir, &stem) {
        Ok(shown) => {
            let extra = extra_notices(&shown, notices);
            if !extra.is_empty() {
                say(format!("{stem}: on screen and not what the shot is about: {}", extra.join("; ")));
                if !EXTRA_FAILED.swap(true, Ordering::SeqCst) {
                    crate::smoke_fail("screenshots", format!("{stem} shows a toast or quick-access panel it is not about"));
                }
            }
        }
        Err(e) => say(format!("{stem} FAILED ({e:#}); not a smoke-test failure")),
    }
}

/// Wait (at most `limit`) for one of this process's menus to open, give it
/// `settle` to draw, take shot `name` and say whether the menu was still
/// open afterwards (a menu that closed during the capture may be missing
/// from it).
pub fn shoot_open_menu(name: &str, settle: Duration, limit: Duration) {
    if !enabled() {
        return;
    }
    let t = Instant::now();
    while !menu_open() {
        if t.elapsed() > limit {
            say(format!("{name}: no menu of this app opened within {:.1}s; shot taken anyway", limit.as_secs_f64()));
            return shoot(name);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    std::thread::sleep(settle);
    shoot(name);
    if !menu_open() {
        say(format!("{name}: the menu closed before the capture finished, so it may be missing from the picture"));
    }
}

/// [`shoot_open_menu`] on a thread of its own, so the caller can open the
/// menu (and wait for it to close) meanwhile. `None` when shots are off.
pub fn shoot_open_menu_soon(name: &'static str) -> Option<std::thread::JoinHandle<()>> {
    enabled().then(|| std::thread::spawn(move || shoot_open_menu(name, Duration::from_millis(350), Duration::from_secs(4))))
}

/// Capture the shot; the menus and notices on screen as it was taken.
fn take(dir: &std::path::Path, stem: &str) -> anyhow::Result<Vec<Shown>> {
    std::fs::create_dir_all(dir)?;
    let display = bugle_platform::main_display()?;
    let shown = menus_and_notices();
    let menu_open = shown.iter().any(|s| matches!(s, Shown::Menu(_)));
    let img = bugle_platform::capture_display(Some(display.id), false)?;
    img.save(dir.join(format!("{stem}.png")))?;
    let scale = img.width() as f64 / display.frame.w;
    let mut notes = vec![format!("{}×{} px", img.width(), img.height())];
    let item = match status_item_frame(menu_open) {
        Some((r, stale)) => {
            let when = if stale { ", as the last shot found it" } else { "" };
            notes.push(format!("status item x {:.0}..{:.0} ({:.0}×{:.0} pt{when})", r.x, r.x + r.w, r.w, r.h));
            let right = display.frame.x + display.frame.w;
            let bar = Rect::new(right - BAR_WIDTH, display.frame.y, BAR_WIDTH, r.y + r.h - display.frame.y);
            if let Some(bar) = clamp(&bar, &display.frame) {
                crop(&img, &bar, &display.frame, scale).save(dir.join(format!("{stem}-bar.png")))?;
            }
            Some(r)
        }
        None => {
            notes.push("status item not found".into());
            None
        }
    };
    if !shown.is_empty() {
        let frames: Vec<Rect> = shown.iter().map(|s| s.window().frame).chain(item).collect();
        if let Some(r) = union(&frames).and_then(|u| clamp(&grow(&u, MARGIN), &display.frame)) {
            crop(&img, &r, &display.frame, scale).save(dir.join(format!("{stem}-crop.png")))?;
        }
        let menus = shown.iter().filter(|s| matches!(s, Shown::Menu(_))).count();
        notes.push(format!("{menus} menu(s), {} toast(s) of this app", shown.len() - menus));
    }
    say(format!("{stem}: {}", notes.join(", ")));
    Ok(shown)
}

/// The smallest rect holding all of `rs`.
fn union(rs: &[Rect]) -> Option<Rect> {
    let first = rs.first()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x + first.w, first.y + first.h);
    for r in &rs[1..] {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.w);
        y1 = y1.max(r.y + r.h);
    }
    Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

fn grow(r: &Rect, by: f64) -> Rect {
    Rect::new(r.x - by, r.y - by, r.w + 2.0 * by, r.h + 2.0 * by)
}

/// `r` cut to `within`; `None` if nothing is left.
fn clamp(r: &Rect, within: &Rect) -> Option<Rect> {
    let x0 = r.x.max(within.x);
    let y0 = r.y.max(within.y);
    let x1 = (r.x + r.w).min(within.x + within.w);
    let y1 = (r.y + r.h).min(within.y + within.h);
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// `r` (global points) cut out of `img`, a capture of `display` at `scale`
/// pixels per point.
fn crop(img: &RgbaImage, r: &Rect, display: &Rect, scale: f64) -> RgbaImage {
    let px = |v: f64, max: u32| ((v * scale).round().max(0.0) as u32).min(max);
    let (x, y) = (px(r.x - display.x, img.width()), px(r.y - display.y, img.height()));
    let (w, h) = (px(r.w, img.width() - x), px(r.h, img.height() - y));
    image::imageops::crop_imm(img, x, y, w.max(1), h.max(1)).to_image()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_stay_within_the_display() {
        let display = Rect::new(0.0, 0.0, 1024.0, 768.0);
        let item = Rect::new(900.0, 0.0, 60.0, 24.0);
        let menu = Rect::new(880.0, 24.0, 300.0, 200.0);
        let u = union(&[item, menu]).unwrap();
        assert_eq!(u, Rect::new(880.0, 0.0, 300.0, 224.0));
        assert_eq!(clamp(&grow(&u, MARGIN), &display), Some(Rect::new(856.0, 0.0, 168.0, 248.0)));
        assert_eq!(union(&[]), None);
        assert_eq!(clamp(&Rect::new(2000.0, 0.0, 10.0, 10.0), &display), None);

        let img = RgbaImage::new(2048, 1536);
        let c = crop(&img, &Rect::new(856.0, 0.0, 168.0, 248.0), &display, 2.0);
        assert_eq!((c.width(), c.height()), (336, 496));
        // Never past the image, whatever the rect says.
        let c = crop(&img, &Rect::new(1000.0, 700.0, 500.0, 500.0), &display, 2.0);
        assert_eq!((c.width(), c.height()), (48, 136));
    }

    fn window(id: u32, pid: i32, layer: i32, frame: Rect, alpha: f64) -> WindowInfo {
        WindowInfo { id, pid, owner: "Bugle".into(), title: String::new(), frame, layer, on_screen: true, alpha }
    }

    #[test]
    fn notices_are_told_by_window_number() {
        const PID: i32 = 42;
        let toast = window(10, PID, 25, Rect::new(688.0, 46.0, 320.0, 76.0), 1.0);
        let panel = window(11, PID, 25, Rect::new(648.0, 588.0, 360.0, 104.0), 1.0);
        let wide_panel = window(12, PID, 25, Rect::new(488.0, 476.0, 520.0, 104.0), 1.0);
        let fading = window(13, PID, 25, Rect::new(648.0, 476.0, 360.0, 104.0), 0.4);
        let faded = window(14, PID, 25, Rect::new(648.0, 364.0, 360.0, 104.0), 0.0);
        // The status item's window on macOS 15 and earlier: the app's own, at the status level.
        let status_item = window(20, PID, 25, Rect::new(756.0, 0.0, 38.0, 24.0), 1.0);
        let overlay = window(21, PID, 25, Rect::new(0.0, 0.0, 1024.0, 768.0), 1.0);
        let menu = window(22, PID, MENU_LEVEL, Rect::new(746.0, 32.0, 270.0, 530.0), 1.0);
        let other_app = window(10, PID + 1, 25, Rect::new(688.0, 46.0, 320.0, 76.0), 1.0);
        let notices = [10, 11, 12, 13, 14, 99];
        let ws = vec![toast, panel, wide_panel, fading, faded, status_item, overlay, menu, other_app];
        let shown = classify(ws, PID, &notices);
        let kinds: Vec<(bool, u32)> = shown.iter().map(|s| (matches!(s, Shown::Notice(_)), s.window().id)).collect();
        assert_eq!(kinds, [(true, 10), (true, 11), (true, 12), (true, 13), (false, 22)]);
        // A shot about the toast: the panels, the fading one included, are extra; the menu is not a notice.
        let extra = extra_notices(&shown, &[10]);
        assert_eq!(extra, ["window 11 at 648,588 360×104", "window 12 at 488,476 520×104", "window 13 at 648,476 360×104"]);
        assert_eq!(extra_notices(&shown, &[10, 11, 12, 13]), Vec::<String>::new());
        // Nothing of this app on screen: nothing extra, whatever the shot is about.
        assert!(extra_notices(&classify(Vec::new(), PID, &notices), &[]).is_empty());
    }
}
