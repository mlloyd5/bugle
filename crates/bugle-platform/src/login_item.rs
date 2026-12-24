//! Open at Login (`SMAppService.mainAppService`), backed by
//! `shim/login_item.m`. Registration only works from `Bugle.app`; an
//! unbundled binary should not offer it (see [`in_app_bundle`]).

use anyhow::{anyhow, Result};
use std::ffi::CStr;
use std::os::raw::{c_char, c_int};
use std::path::Path;

extern "C" {
    fn bugle_running_in_app_bundle() -> c_int;
    fn bugle_other_copy_running() -> c_int;
    fn bugle_login_item_status() -> c_int;
    fn bugle_login_item_set(enabled: c_int, err: *mut *mut c_char) -> c_int;
    fn bugle_login_item_open_settings();
    fn bugle_free(p: *mut std::ffi::c_void);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginItemStatus {
    NotRegistered,
    Enabled,
    /// Registered, but the user has to allow it in System Settings →
    /// General → Login Items.
    RequiresApproval,
    NotFound,
    /// A status value this code does not know.
    Unknown,
}

impl LoginItemStatus {
    fn from_raw(v: c_int) -> Self {
        match v {
            0 => Self::NotRegistered,
            1 => Self::Enabled,
            2 => Self::RequiresApproval,
            3 => Self::NotFound,
            _ => Self::Unknown,
        }
    }

    /// Registered, whether or not the user has approved it yet.
    pub fn is_registered(self) -> bool {
        matches!(self, Self::Enabled | Self::RequiresApproval)
    }

    /// Will actually launch at login.
    pub fn is_enabled(self) -> bool {
        self == Self::Enabled
    }
}

/// Whether this Mac is a virtual machine: `sysctl kern.hv_vmm_present`
/// (1 in a guest of a hypervisor, 0 on a physical Mac); `None` when it
/// cannot be read.
pub fn virtual_machine() -> Option<bool> {
    let mut v: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    // SAFETY: the name is NUL-terminated and `v`/`len` describe a c_int.
    let rc = unsafe {
        libc::sysctlbyname(c"kern.hv_vmm_present".as_ptr(), (&mut v as *mut libc::c_int).cast(), &mut len, std::ptr::null_mut(), 0)
    };
    (rc == 0 && len == std::mem::size_of::<libc::c_int>()).then_some(v == 1)
}

/// Whether this process runs from an app bundle (`Bugle.app`).
pub fn in_app_bundle() -> bool {
    unsafe { bugle_running_in_app_bundle() != 0 }
}

/// Whether another copy of this app (from any location) already runs in this
/// login session. `false` outside an app bundle.
pub fn other_copy_running() -> bool {
    unsafe { bugle_other_copy_running() != 0 }
}

/// Whether the app runs from a place that will not last: a mounted disk
/// image (any volume but the startup one counts), or the random read-only
/// path macOS runs a downloaded app from until it is moved. A login item
/// registered from there would soon point at nothing.
pub fn in_temporary_location() -> bool {
    std::env::current_exe().is_ok_and(|p| is_temporary_location(&p))
}

fn is_temporary_location(exe: &Path) -> bool {
    exe.starts_with("/Volumes") || exe.components().any(|c| c.as_os_str() == "AppTranslocation")
}

pub fn status() -> LoginItemStatus {
    LoginItemStatus::from_raw(unsafe { bugle_login_item_status() })
}

/// Opens System Settings → General → Login Items, where the user approves
/// (or removes) Bugle.
pub fn open_settings() {
    unsafe { bugle_login_item_open_settings() }
}

/// Registers or unregisters the app as a login item; returns the new status.
pub fn set_enabled(enabled: bool) -> Result<LoginItemStatus> {
    let mut err: *mut c_char = std::ptr::null_mut();
    let rc = unsafe { bugle_login_item_set(c_int::from(enabled), &mut err) };
    if rc < 0 {
        let msg = if err.is_null() {
            "login item request failed".to_string()
        } else {
            let s = unsafe { CStr::from_ptr(err) }.to_string_lossy().into_owned();
            unsafe { bugle_free(err.cast()) };
            s
        };
        return Err(anyhow!(msg));
    }
    Ok(LoginItemStatus::from_raw(rc))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_values_map() {
        assert_eq!(LoginItemStatus::from_raw(1), LoginItemStatus::Enabled);
        assert!(LoginItemStatus::from_raw(2).is_registered());
        assert!(!LoginItemStatus::from_raw(2).is_enabled());
        assert!(!LoginItemStatus::from_raw(0).is_registered());
        assert_eq!(LoginItemStatus::from_raw(-1), LoginItemStatus::Unknown);
    }

    #[test]
    fn disk_images_and_translocated_copies_are_temporary() {
        let t = |p: &str| is_temporary_location(Path::new(p));
        assert!(t("/Volumes/Bugle/Bugle.app/Contents/MacOS/bugle-app"));
        assert!(t("/private/var/folders/ab/xyz/T/AppTranslocation/0F1E-22/d/Bugle.app/Contents/MacOS/bugle-app"));
        assert!(!t("/Applications/Bugle.app/Contents/MacOS/bugle-app"));
        assert!(!t("/Users/me/Applications/Volumes/Bugle.app/Contents/MacOS/bugle-app"));
    }

    #[test]
    fn test_binary_is_not_a_bundle() {
        // Read-only queries; registering is never attempted in tests.
        assert!(!in_app_bundle());
        assert!(!other_copy_running());
        let _ = status();
        assert!(virtual_machine().is_some(), "kern.hv_vmm_present should be readable");
    }
}
