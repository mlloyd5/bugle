//! The Settings window (`shim/settings.m`) and the system calls around it:
//! the alert for a config that does not load, the About panel, the enabled
//! system shortcuts, and opening files, web pages and System Settings.
//!
//! The window is driven by data: [`show`] and [`update`] take a JSON
//! description of the sections and rows (its format is at the top of the
//! shim file), and every user action comes back as an `(id, value)` pair.
//! The bundle's own settings logic lives in `bugle-app`.

use crate::{cstr, open_with, screen_access_preflight};
use anyhow::{anyhow, bail, Context, Result};
use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};
use std::path::Path;
use std::rc::Rc;

type RawCallback = unsafe extern "C" fn(id: *const c_char, value: *const c_char);

extern "C" {
    fn bugle_settings_show(json: *const c_char, section: *const c_char, cb: RawCallback);
    fn bugle_settings_update(json: *const c_char);
    fn bugle_settings_open() -> i32;
    fn bugle_settings_close();
    fn bugle_settings_smoke_read() -> *mut c_char;
    fn bugle_settings_smoke_appearance(which: i32);
    fn bugle_unsaved_window() -> i32;
    fn bugle_alert(title: *const c_char, message: *const c_char, buttons: *const c_char) -> i32;
    fn bugle_about_show(version: *const c_char, link: *const c_char);
    fn bugle_about_smoke(close: i32) -> i32;
    fn bugle_open_url(url: *const c_char) -> i32;
    fn bugle_clipboard_write_secret(text: *const c_char) -> i32;
    fn bugle_microphone_request();
    fn bugle_other_window_titles_visible() -> i32;
    fn bugle_system_shortcuts(out: *mut u32, cap: i32) -> i32;
    fn bugle_key_label(code: u16, out: *mut c_char, cap: usize) -> i32;
    fn bugle_menu_keys(menu: *mut c_void, clear: i32) -> i32;
    fn bugle_temporary_location() -> i32;
    fn bugle_free(p: *mut std::ffi::c_void);
}

type Handler = Rc<dyn Fn(&str, &str)>;

thread_local! {
    /// The open window's handler (main thread: the only one that calls it).
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

unsafe extern "C" fn call(id: *const c_char, value: *const c_char) {
    // Cloned out, so a handler that opens or closes the window finds the
    // cell free.
    let Some(f) = HANDLER.with(|h| h.borrow().clone()) else { return };
    // SAFETY: the shim passes NUL-terminated strings that outlive the call.
    let (id, value) = unsafe { (CStr::from_ptr(id).to_string_lossy(), CStr::from_ptr(value).to_string_lossy()) };
    f(&id, &value);
}

fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// Open the window with `model` on `section`, or bring it to the front.
/// `handler` gets every user action as `(row or button id, value)`, plus
/// `section` (the one now showing), `shortcut:begin` / `shortcut:end` around
/// a shortcut recording and `closed`. Main thread only; the handler may run
/// before this returns.
pub fn show(model: &str, section: &str, handler: impl Fn(&str, &str) + 'static) {
    HANDLER.with(|h| *h.borrow_mut() = Some(Rc::new(handler)));
    let (model, section) = (c(model), c(section));
    unsafe { bugle_settings_show(model.as_ptr(), section.as_ptr(), call) }
}

/// Show `model` in the open window; nothing when it is closed.
pub fn update(model: &str) {
    let model = c(model);
    unsafe { bugle_settings_update(model.as_ptr()) }
}

pub fn is_open() -> bool {
    unsafe { bugle_settings_open() == 1 }
}

pub fn close() {
    unsafe { bugle_settings_close() }
}

/// `--smoke-test`: what the open window shows, as JSON (see the shim).
pub fn smoke_read() -> Option<String> {
    let p = unsafe { bugle_settings_smoke_read() };
    if p.is_null() {
        return None;
    }
    // SAFETY: a malloc'd, NUL-terminated string that is ours to free.
    let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    unsafe { bugle_free(p.cast()) };
    Some(s)
}

/// `--smoke-test`: show the window dark (`Some(true)`), light, or as the
/// system is set (`None`).
pub fn smoke_appearance(dark: Option<bool>) {
    unsafe { bugle_settings_smoke_appearance(dark.map_or(0, |d| 1 + i32::from(d))) }
}

/// Whether one of the app's windows holds unsaved changes. Main thread only.
pub fn unsaved_window() -> bool {
    unsafe { bugle_unsaved_window() == 1 }
}

/// A modal alert; the index of the button pressed (the first is the default).
/// Also works before the event loop runs. Main thread only.
pub fn alert(title: &str, message: &str, buttons: &[&str]) -> usize {
    let (title, message, buttons) = (c(title), c(message), c(&buttons.join("\n")));
    usize::try_from(unsafe { bugle_alert(title.as_ptr(), message.as_ptr(), buttons.as_ptr()) }).unwrap_or(0)
}

/// The standard About panel with `version` and a link.
pub fn about(version: &str, link: &str) {
    let (version, link) = (c(version), c(link));
    unsafe { bugle_about_show(version.as_ptr(), link.as_ptr()) }
}

/// `--smoke-test`: whether the About panel is up; closes it with `close`.
pub fn about_smoke(close: bool) -> bool {
    unsafe { bugle_about_smoke(i32::from(close)) == 1 }
}

/// Open a web page or a System Settings pane.
pub fn open_url(url: &str) -> Result<()> {
    let u = cstr(url)?;
    if unsafe { bugle_open_url(u.as_ptr()) } != 1 {
        bail!("nothing could open {url}");
    }
    Ok(())
}

/// Open a text file with its default app, or with TextEdit when it has none
/// (macOS knows no app for `.toml`). Blocks until the app took the file, so
/// call it off the main thread once the event loop runs.
pub fn open_text_file(path: &Path) -> Result<()> {
    open_with(path, None)
        .or_else(|_| open_with(path, Some("com.apple.TextEdit")))
        .map(|_| ())
        .with_context(|| "opening the file in TextEdit".to_string())
}

/// Copy a secret, marked so clipboard managers keep it out of their history.
pub fn clipboard_write_secret(text: &str) -> Result<()> {
    let t = cstr(text)?;
    if unsafe { bugle_clipboard_write_secret(t.as_ptr()) } != 1 {
        return Err(anyhow!("could not write to the clipboard"));
    }
    Ok(())
}

/// Let macOS ask for the microphone (once per app). Nothing outside the
/// bundle: macOS kills a process that asks without a usage string.
pub fn microphone_request() {
    if crate::login_item::in_app_bundle() {
        unsafe { bugle_microphone_request() }
    }
}

/// Screen Recording as far as this process can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenAccess {
    Granted,
    /// Allowed in System Settings, but macOS still refuses this process:
    /// the app has to be relaunched.
    AfterRelaunch,
    Missing,
}

pub fn screen_access() -> ScreenAccess {
    if screen_access_preflight() {
        ScreenAccess::Granted
    } else if unsafe { bugle_other_window_titles_visible() } == 1 {
        ScreenAccess::AfterRelaunch
    } else {
        ScreenAccess::Missing
    }
}

/// Command, shift, option and control as Carbon's modifier bits, the form
/// [`system_shortcuts`] reports.
pub const CARBON_CMD: u32 = 1 << 8;
pub const CARBON_SHIFT: u32 = 1 << 9;
pub const CARBON_OPTION: u32 = 1 << 11;
pub const CARBON_CONTROL: u32 = 1 << 12;

/// The enabled system-wide shortcuts as `(key code, Carbon modifiers)`.
/// Only reads them.
pub fn system_shortcuts() -> Vec<(u16, u32)> {
    const MODS: u32 = CARBON_CMD | CARBON_SHIFT | CARBON_OPTION | CARBON_CONTROL;
    let mut raw = vec![0u32; 2 * 512];
    // SAFETY: room for 512 pairs, which is what is passed as the capacity.
    let n = unsafe { bugle_system_shortcuts(raw.as_mut_ptr(), 512) };
    let n = usize::try_from(n).unwrap_or(0).min(512);
    (0..n).map(|i| (raw[2 * i] as u16, raw[2 * i + 1] & MODS)).collect()
}

/// What the key with virtual key code `code` types on the current keyboard
/// layout, in upper case. `None` for keys that print nothing, and off the
/// main thread.
pub fn key_label(code: u16) -> Option<String> {
    let mut buf = [0u8; 32];
    if unsafe { bugle_key_label(code, buf.as_mut_ptr().cast(), buf.len()) } != 1 {
        return None;
    }
    Some(CStr::from_bytes_until_nul(&buf).ok()?.to_string_lossy().into_owned())
}

/// How many items of a menu show a key equivalent; with `clear` they lose it.
///
/// # Safety
/// `menu` is a live `NSMenu`, on the main thread.
pub unsafe fn menu_keys(menu: *mut c_void, clear: bool) -> usize {
    usize::try_from(unsafe { bugle_menu_keys(menu, i32::from(clear)) }).unwrap_or(0)
}

/// Whether the bundle runs from a mounted disk image or from the temporary
/// folder macOS runs quarantined downloads in, so a login item would point
/// at a place that goes away.
pub fn temporary_location() -> bool {
    unsafe { bugle_temporary_location() == 1 }
}

/// The running macOS's major version (0 when it cannot be read).
pub fn macos_major() -> u32 {
    let mut buf = [0u8; 32];
    let mut len = buf.len();
    // SAFETY: the name is NUL-terminated and `len` is the buffer's size.
    let rc = unsafe {
        libc::sysctlbyname(c"kern.osproductversion".as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0)
    };
    let text = CStr::from_bytes_until_nul(&buf).ok().filter(|_| rc == 0).map(CStr::to_string_lossy).unwrap_or_default();
    text.split('.').next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_queries_answer() {
        // Which shortcuts are on is this Mac's business; they must be
        // well-formed key codes.
        assert!(system_shortcuts().iter().all(|(code, _)| *code < 0x80));
        assert!(!temporary_location(), "a test binary is not on a disk image");
        assert!(macos_major() >= 13, "{}", macos_major());
        assert!(!is_open());
        assert_eq!(smoke_read(), None);
    }

    #[test]
    fn opening_a_missing_file_is_an_error() {
        let e = open_text_file(Path::new("/nonexistent/bugle/config.toml")).unwrap_err();
        assert!(format!("{e:#}").contains("no longer exists"), "{e:#}");
    }
}
