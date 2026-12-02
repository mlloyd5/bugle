//! Leftover staging folders.
//!
//! Every shim writer writes into a new hidden folder next to its output,
//! `.bugle-export.XXXXXX` (`mkdtemp`), and renames the finished file out of
//! it (see "Staged output" in `shim/shim.m`). A process killed mid-write
//! leaves that folder behind; [`sweep`] removes such leftovers.
//!
//! The shim holds an exclusive `flock(2)` on each folder, on a descriptor of
//! its own, from just after creating it until it is removed. The kernel drops
//! the lock when the process exits, however it exits, and a flock belongs to
//! the open file description, so a folder being written by another export,
//! in this process or any other Bugle process on this Mac, cannot be locked
//! here. A folder is removed only when all of these hold:
//!
//! - its name is exactly the pattern (`.bugle-export.` and six ASCII letters
//!   or digits) and it sits directly in the folder being swept;
//! - it is a directory itself, not a symlink to one (it is opened with
//!   `O_NOFOLLOW`, and removal never follows a symlink inside it);
//! - it is at least [`PROBE_AFTER`] old by its own modification time, checked
//!   before its lock is even tried, so a sweep can never take the lock of a
//!   folder whose writer has run `mkdtemp` but not yet `flock`;
//! - its lock can be taken (and is held while it is removed);
//! - the path still names the folder that was opened and locked (device and
//!   inode), checked before its contents are read and again just before it
//!   is removed;
//! - neither it nor anything directly in it was modified for the idle floor:
//!   [`STALE_AFTER`] on a local volume with working locks, which also covers
//!   a writer from an older build that does not lock (for such a writer the
//!   idle rule is the only protection).
//!
//! A flock only reaches processes on the same Mac, so on a volume that is
//! not local (`MNT_LOCAL` unset: a file share, which another Mac may also
//! write) or that does not support locks, nothing can be proved live, and
//! the floor is [`REMOTE_STALE_AFTER`] instead. A lock call that fails any
//! other way (`ENOLCK`, ...) keeps the folder, as does any other error.
//! Sweeping never fails: what it could not do is logged at debug level.
//!
//! # Edit leftovers
//!
//! The video editor (`bugle_engine::edit`) works in plain temporary files
//! next to its output, named by `tempfile` as [`EDIT_PREFIX`], six ASCII
//! letters or digits, then `.gif`, `.mp4` or `.mov`, or `.video.mp4` or
//! `.video.mov` (the silent render before its audio is muxed). Neither
//! exists while its writer works (writers stage in a `.bugle-export.`
//! folder and rename the finished file over the name). They are files,
//! never folders, and are removed or renamed when the edit ends, unless the
//! process is killed; [`sweep_edits`] removes such leftovers.
//!
//! A file cannot carry the lock itself (writers replace it by renaming a
//! new file over it), so the lock is on the folder: every edit holds a
//! shared `flock` on the output's folder ([`lock_for_edit`]) from before it
//! creates its first temporary file until it has removed or renamed its
//! last. A sweep takes the exclusive lock on that folder without waiting,
//! and holds it while it removes anything, so while any edit on this Mac
//! that got the lock works in the folder nothing there is removed, and no
//! edit can start creating files halfway through a sweep. An edit that
//! cannot get the lock within 2 s (a sweep that holds on, or another
//! program's exclusive lock on the folder) goes ahead without it, protected
//! by the idle floor alone; another program's shared lock on the folder
//! keeps sweeps from removing anything there. A file is removed only when:
//!
//! - its name is exactly the pattern above and it sits directly in the
//!   folder being swept;
//! - it is a regular file with one link (a folder, a symlink or a hard link
//!   with that name is not ours), looked at and removed relative to the
//!   locked folder's descriptor (`fstatat`/`unlinkat`, never following a
//!   symlink), and it is still the same file (device and inode), still
//!   with one link and still stale just before it is removed;
//! - the folder's exclusive lock was taken (or the volume has no locks);
//! - it was not modified for [`EDIT_STALE_AFTER`] on a local volume with
//!   working locks (which also covers an edit by an older build that does
//!   not lock), or [`REMOTE_STALE_AFTER`] on a volume that is not local or
//!   has no locks, where another Mac's edit cannot be seen. "Local" is the
//!   volume, not where the folder is mirrored: a folder a sync service
//!   mirrors to other Macs is local, and an edit on another Mac is seen
//!   there only through the files' times (as for the export sweep).

use std::collections::HashMap;
use std::ffi::{CString, OsStr, OsString};
use std::fs::{File, OpenOptions, TryLockError};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// Start of a staging folder's name; `mkdtemp` adds six letters or digits.
pub const PREFIX: &str = ".bugle-export.";
const RANDOM_LEN: usize = 6;

/// How old (by its own modification time) a staging folder must be before
/// its lock is even tried.
pub const PROBE_AFTER: Duration = Duration::from_secs(60);

/// How long an unlocked staging folder on a local volume must have been
/// untouched before it is removed.
pub const STALE_AFTER: Duration = Duration::from_secs(15 * 60);

/// The same, on a volume that is not local or does not support locks.
pub const REMOTE_STALE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// The age floors a sweep applies (the constants above; tests lower them).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Floors {
    pub probe_after: Duration,
    pub stale_after: Duration,
    pub remote_stale_after: Duration,
}

const FLOORS: Floors = Floors { probe_after: PROBE_AFTER, stale_after: STALE_AFTER, remote_stale_after: REMOTE_STALE_AFTER };

#[cfg(test)]
impl Floors {
    pub(crate) const ZERO: Floors = Floors { probe_after: Duration::ZERO, stale_after: Duration::ZERO, remote_stale_after: Duration::ZERO };
}

/// What the lock probe found on a folder that is not live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock {
    /// Taken: no process on this Mac holds it.
    Taken,
    /// The volume does not support locks.
    Unsupported,
}

/// How long a folder must be untouched, given its lock and its volume: only
/// a lock taken on a local volume says no writer anywhere holds it.
fn idle_floor(lock: Lock, local: bool, floors: &Floors) -> Duration {
    match (lock, local) {
        (Lock::Taken, true) => floors.stale_after,
        _ => floors.remote_stale_after,
    }
}

/// [`sweep_beside`] looks at a folder at most this often per process: a
/// folder only becomes stale after [`STALE_AFTER`] anyway.
const RESWEEP_AFTER: Duration = Duration::from_secs(10 * 60);

/// Whether `name` is a staging folder's name, exactly.
pub fn is_staging_name(name: &OsStr) -> bool {
    let b = name.as_bytes();
    b.len() == PREFIX.len() + RANDOM_LEN && b.starts_with(PREFIX.as_bytes()) && b[PREFIX.len()..].iter().all(u8::is_ascii_alphanumeric)
}

/// Remove the stale staging folders directly in `dir` (see the module
/// docs). Returns how many were removed.
pub fn sweep(dir: &Path) -> usize {
    sweep_with(dir, &FLOORS)
}

/// [`sweep`] and [`sweep_edits`] the folder `output` would be staged in,
/// unless this process swept it in the last few minutes. Called before
/// every staged write and every edit.
pub fn sweep_beside(output: &Path) {
    let dir = match output.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    sweep_throttled(dir);
}

/// [`sweep`] and [`sweep_edits`] each of `dirs` on a thread of its own (for
/// a long-lived process at start-up), so start-up never waits on a slow
/// volume.
pub fn sweep_in_background(dirs: Vec<PathBuf>) {
    let spawned = std::thread::Builder::new().name("bugle-staging-sweep".into()).spawn(move || {
        for d in &dirs {
            sweep_throttled(d);
        }
    });
    if let Err(e) = spawned {
        tracing::debug!("not sweeping staging folders: {e}");
    }
}

fn sweep_throttled(dir: &Path) {
    static LAST: Mutex<Option<HashMap<PathBuf, Instant>>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let last = last.get_or_insert_with(HashMap::new);
        let now = Instant::now();
        if last.get(dir).is_some_and(|t| now.duration_since(*t) < RESWEEP_AFTER) {
            return;
        }
        last.insert(dir.to_path_buf(), now);
    }
    sweep(dir);
    sweep_edits(dir);
}

pub(crate) fn sweep_with(dir: &Path, floors: &Floors) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        if !is_staging_name(&entry.file_name()) {
            continue;
        }
        let path = entry.path();
        match remove_if_stale(&path, floors) {
            Ok(true) => {
                tracing::info!("removed the leftover staging folder {}", path.display());
                removed += 1;
            }
            Ok(false) => {}
            Err(e) => tracing::debug!("keeping the staging folder {}: {e}", path.display()),
        }
    }
    removed
}

/// Remove the staging folder at `path` if it is stale. `Ok(false)` when it
/// is live, recent, not a directory, or no longer the folder first seen.
fn remove_if_stale(path: &Path, floors: &Floors) -> std::io::Result<bool> {
    let seen = std::fs::symlink_metadata(path)?;
    // A symlink (or a file) with the name is not ours.
    if !seen.file_type().is_dir() {
        return Ok(false);
    }
    // A new folder's writer may not have locked it yet: taking the lock now
    // would leave that export unlocked for good. Not even tried.
    if !older_than(seen.modified()?, floors.probe_after) {
        return Ok(false);
    }
    // O_NOFOLLOW: should it have become a symlink since, the open fails.
    let folder = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)?;
    if !same_inode(&folder.metadata()?, &seen) {
        return Ok(false);
    }
    let local = on_local_volume(&folder)?;
    let lock = match folder.try_lock() {
        Ok(()) => Lock::Taken,
        Err(TryLockError::WouldBlock) => return Ok(false),
        Err(TryLockError::Error(e)) if matches!(e.raw_os_error(), Some(libc::ENOTSUP | libc::EOPNOTSUPP)) => Lock::Unsupported,
        // ENOLCK and the like: liveness unknown, so kept.
        Err(TryLockError::Error(e)) => return Err(e),
    };
    if !untouched_for(&folder, path, idle_floor(lock, local, floors))? {
        return Ok(false);
    }
    // Removal goes by path: make sure it still names the locked folder.
    if !still_at(&folder, path)? {
        return Ok(false);
    }
    // Does not follow symlinks, at the top or inside. The lock is held
    // (`folder` is open) until the folder is gone.
    std::fs::remove_dir_all(path)?;
    Ok(true)
}

/// Whether `t` is at least `age` ago (a time in the future is not).
fn older_than(t: SystemTime, age: Duration) -> bool {
    SystemTime::now().duration_since(t).is_ok_and(|a| a >= age)
}

fn same_inode(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// Whether `path` still names `folder` itself (not a symlink, not another
/// folder put in its place).
fn still_at(folder: &File, path: &Path) -> std::io::Result<bool> {
    let now = std::fs::symlink_metadata(path)?;
    Ok(now.file_type().is_dir() && same_inode(&folder.metadata()?, &now))
}

/// Whether `folder` is on a local volume (`MNT_LOCAL`).
#[cfg(target_os = "macos")]
fn on_local_volume(folder: &File) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd;
    let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::fstatfs(folder.as_raw_fd(), st.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let st = unsafe { st.assume_init() };
    Ok(st.f_flags & libc::MNT_LOCAL as u32 != 0)
}

/// Elsewhere every volume is treated as shared.
#[cfg(not(target_os = "macos"))]
fn on_local_volume(_folder: &File) -> std::io::Result<bool> {
    Ok(false)
}

/// Whether neither the folder nor anything directly in it was modified in
/// the last `idle` (a writer appending to its file updates that file only).
/// A time in the future counts as recent.
fn untouched_for(folder: &File, path: &Path, idle: Duration) -> std::io::Result<bool> {
    // The entries are read by path: only while it names the locked folder.
    if !still_at(folder, path)? {
        return Ok(false);
    }
    let mut newest = folder.metadata()?.modified()?;
    for entry in std::fs::read_dir(path)? {
        // Not followed: a symlink counts by its own time.
        if let Ok(t) = entry?.metadata().and_then(|m| m.modified()) {
            newest = newest.max(t);
        }
    }
    Ok(older_than(newest, idle))
}

/// Start of an edit's temporary file name (see "Edit leftovers" above);
/// `tempfile` adds six letters or digits, then the edit adds its suffix.
pub const EDIT_PREFIX: &str = ".bugle-edit-";

/// The containers an edit writes; its suffix is `.` and one of them.
const EDIT_EXTENSIONS: [&str; 3] = ["gif", "mp4", "mov"];

/// The containers of an edit's silent render (suffix `.video.` and one):
/// it is only made for a video target.
const EDIT_VIDEO_EXTENSIONS: [&str; 2] = ["mp4", "mov"];

/// How long an edit's temporary file in a local folder whose lock was taken
/// must have been untouched before it is removed. An edit holds the folder's
/// lock, so this only protects an edit that runs without it (an older build,
/// or one that could not get the lock). Such an edit's files exist only
/// while being written or briefly after, except the finished silent render,
/// which the audio mux reads untouched: the edit refreshes its time when the
/// mux starts, so only a mux running longer than this could lose it (and
/// that edit then fails; nothing else is lost).
pub const EDIT_STALE_AFTER: Duration = Duration::from_secs(60 * 60);

/// How long [`lock_for_edit`] waits for a sweep holding the folder.
const EDIT_LOCK_WAIT: Duration = Duration::from_secs(2);

/// The age floors an edit sweep applies (tests lower them).
#[derive(Debug, Clone, Copy)]
pub(crate) struct EditFloors {
    pub stale_after: Duration,
    pub remote_stale_after: Duration,
}

const EDIT_FLOORS: EditFloors = EditFloors { stale_after: EDIT_STALE_AFTER, remote_stale_after: REMOTE_STALE_AFTER };

#[cfg(test)]
impl EditFloors {
    pub(crate) const ZERO: EditFloors = EditFloors { stale_after: Duration::ZERO, remote_stale_after: Duration::ZERO };
}

/// How long an edit's file must be untouched, given the folder's lock and
/// its volume: as [`idle_floor`], only a lock taken on a local volume says
/// no edit anywhere holds the folder.
fn edit_idle_floor(lock: Lock, local: bool, floors: &EditFloors) -> Duration {
    match (lock, local) {
        (Lock::Taken, true) => floors.stale_after,
        _ => floors.remote_stale_after,
    }
}

/// Whether `name` is an edit's temporary file name, exactly.
pub fn is_edit_temp_name(name: &OsStr) -> bool {
    let Some(rest) = name.as_bytes().strip_prefix(EDIT_PREFIX.as_bytes()) else {
        return false;
    };
    if rest.len() < RANDOM_LEN || !rest[..RANDOM_LEN].iter().all(u8::is_ascii_alphanumeric) {
        return false;
    }
    let tail = &rest[RANDOM_LEN..];
    let (ext, allowed) = match tail.strip_prefix(b".video.") {
        Some(e) => (Some(e), &EDIT_VIDEO_EXTENSIONS[..]),
        None => (tail.strip_prefix(b"."), &EDIT_EXTENSIONS[..]),
    };
    ext.is_some_and(|e| allowed.iter().any(|x| x.as_bytes() == e))
}

/// A shared lock on a folder an edit works in (see "Edit leftovers" above),
/// held until dropped. Dropped after the edit's temporary files are gone.
#[must_use = "the folder is only protected while the lock is held"]
#[derive(Debug)]
pub struct EditLock {
    _folder: File,
}

/// Take the shared edit lock on `dir`, waiting briefly for a sweep that
/// holds it. `None` (logged) when it cannot be had: the edit goes ahead,
/// protected by the idle floor alone.
pub fn lock_for_edit(dir: &Path) -> Option<EditLock> {
    let folder = match OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(dir) {
        Ok(f) => f,
        Err(e) => {
            tracing::debug!("editing in {} without a lock: {e}", dir.display());
            return None;
        }
    };
    let deadline = Instant::now() + EDIT_LOCK_WAIT;
    loop {
        match folder.try_lock_shared() {
            Ok(()) => return Some(EditLock { _folder: folder }),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                tracing::debug!("editing in {} without a lock: {e}", dir.display());
                return None;
            }
        }
    }
}

/// Remove the stale edit leftovers directly in `dir` (see "Edit leftovers"
/// above). Returns how many were removed.
pub fn sweep_edits(dir: &Path) -> usize {
    sweep_edits_with(dir, &EDIT_FLOORS)
}

pub(crate) fn sweep_edits_with(dir: &Path, floors: &EditFloors) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let names: Vec<OsString> = entries.flatten().map(|e| e.file_name()).filter(|n| is_edit_temp_name(n)).collect();
    if names.is_empty() {
        return 0;
    }
    let folder = match OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(dir) {
        Ok(f) => f,
        Err(e) => {
            tracing::debug!("not sweeping edit leftovers in {}: {e}", dir.display());
            return 0;
        }
    };
    let local = match on_local_volume(&folder) {
        Ok(l) => l,
        Err(e) => {
            tracing::debug!("not sweeping edit leftovers in {}: {e}", dir.display());
            return 0;
        }
    };
    // Held (`folder` is open) until every removal is done.
    let lock = match folder.try_lock() {
        Ok(()) => Lock::Taken,
        Err(TryLockError::WouldBlock) => {
            tracing::debug!("not sweeping edit leftovers in {}: an edit is running there", dir.display());
            return 0;
        }
        Err(TryLockError::Error(e)) if matches!(e.raw_os_error(), Some(libc::ENOTSUP | libc::EOPNOTSUPP)) => Lock::Unsupported,
        // ENOLCK and the like: liveness unknown, so all kept.
        Err(TryLockError::Error(e)) => {
            tracing::debug!("not sweeping edit leftovers in {}: {e}", dir.display());
            return 0;
        }
    };
    let idle = edit_idle_floor(lock, local, floors);
    let mut removed = 0;
    for name in &names {
        let path = dir.join(name);
        match remove_edit_temp_if_stale(&folder, name, idle) {
            Ok(true) => {
                tracing::info!("removed the leftover edit file {}", path.display());
                removed += 1;
            }
            Ok(false) => {}
            Err(e) => tracing::debug!("keeping the edit file {}: {e}", path.display()),
        }
    }
    removed
}

/// `fstatat(folder, name, AT_SYMLINK_NOFOLLOW)`.
fn stat_at(folder: &File, name: &CString) -> std::io::Result<libc::stat> {
    use std::os::fd::AsRawFd;
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstatat(folder.as_raw_fd(), name.as_ptr(), st.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { st.assume_init() })
}

/// Whether `st` is a regular file with one link, unmodified for `idle`. A
/// folder, a symlink or anything else is not an edit's file; nor is a file
/// with another name elsewhere (a hard link). A time before 1970 counts as
/// old, one in the future as recent.
fn stale_single_file(st: &libc::stat, idle: Duration) -> bool {
    if (st.st_mode as u32) & (libc::S_IFMT as u32) != libc::S_IFREG as u32 || st.st_nlink != 1 {
        return false;
    }
    let modified = u64::try_from(st.st_mtime).map_or(SystemTime::UNIX_EPOCH, |s| SystemTime::UNIX_EPOCH + Duration::new(s, st.st_mtime_nsec.clamp(0, 999_999_999) as u32));
    older_than(modified, idle)
}

/// Remove the file `name` in the locked `folder` if it is an edit's
/// leftover untouched for `idle`. `Ok(false)` when it is recent, not a
/// regular file with one link, or no longer the file first looked at.
fn remove_edit_temp_if_stale(folder: &File, name: &OsStr, idle: Duration) -> std::io::Result<bool> {
    use std::os::fd::AsRawFd;
    let c = CString::new(name.as_bytes()).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let seen = stat_at(folder, &c)?;
    if !stale_single_file(&seen, idle) {
        return Ok(false);
    }
    // Removal is by name in the locked folder: still the same file, and
    // still a stale file with one link?
    let now = stat_at(folder, &c)?;
    if now.st_dev != seen.st_dev || now.st_ino != seen.st_ino || !stale_single_file(&now, idle) {
        return Ok(false);
    }
    if unsafe { libc::unlinkat(folder.as_raw_fd(), c.as_ptr(), 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT_ONCE: &Floors = &Floors::ZERO;

    fn staging(dir: &Path, random: &str) -> PathBuf {
        let p = dir.join(format!("{PREFIX}{random}"));
        std::fs::create_dir(&p).unwrap();
        std::fs::write(p.join("clip.mp4"), b"partial").unwrap();
        p
    }

    #[test]
    fn names() {
        assert!(is_staging_name(OsStr::new(".bugle-export.aZ09xY")));
        for n in [".bugle-export.aZ09x", ".bugle-export.aZ09xYz", ".bugle-export.aZ-9xY", "bugle-export.aZ09xY", ".bugle-export.", ".bugle-edit-aZ09xY", ".Bugle-export.aZ09xY"] {
            assert!(!is_staging_name(OsStr::new(n)), "{n}");
        }
    }

    #[test]
    fn a_stale_folder_is_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let p = staging(tmp.path(), "AbC123");
        std::fs::create_dir(p.join("nested")).unwrap();
        assert_eq!(sweep_with(tmp.path(), AT_ONCE), 1);
        assert!(!p.exists());
    }

    #[test]
    fn a_recent_folder_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let p = staging(tmp.path(), "AbC123");
        assert_eq!(sweep(tmp.path()), 0);
        assert!(p.join("clip.mp4").exists());
    }

    #[test]
    fn a_locked_folder_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let p = staging(tmp.path(), "AbC123");
        // What the shim does: its own descriptor, an exclusive flock. Ours
        // conflicts with it even within one process.
        let held = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(&p).unwrap();
        held.try_lock().unwrap();
        assert_eq!(sweep_with(tmp.path(), AT_ONCE), 0);
        assert!(p.join("clip.mp4").exists());
        // Released (as by the process exiting): now it goes.
        drop(held);
        assert_eq!(sweep_with(tmp.path(), AT_ONCE), 1);
        assert!(!p.exists());
    }

    #[test]
    fn look_alikes_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let mut kept = Vec::new();
        for name in [".bugle-export.AbC12", ".bugle-export.AbC1234", ".bugle-export.AbC_12", "bugle-export.AbC123", ".bugle-edit-AbC123"] {
            let p = tmp.path().join(name);
            std::fs::create_dir(&p).unwrap();
            std::fs::write(p.join("mine.txt"), b"user").unwrap();
            kept.push(p);
        }
        // The right name on a plain file is not a folder of ours either.
        let file = tmp.path().join(".bugle-export.File99");
        std::fs::write(&file, b"user").unwrap();
        kept.push(file);
        // Nor is a folder of that name one level down.
        let deeper = tmp.path().join("photos");
        std::fs::create_dir(&deeper).unwrap();
        kept.push(staging(&deeper, "Deep01"));
        assert_eq!(sweep_with(tmp.path(), AT_ONCE), 0);
        for p in &kept {
            assert!(p.exists(), "{}", p.display());
        }
    }

    #[test]
    fn symlinks_are_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let swept = tmp.path().join("save");
        std::fs::create_dir(&swept).unwrap();
        let user = tmp.path().join("user");
        std::fs::create_dir(&user).unwrap();
        std::fs::write(user.join("keep.txt"), b"user").unwrap();
        // A symlink named like a staging folder, pointing at user content.
        let link = swept.join(".bugle-export.Link01");
        std::os::unix::fs::symlink(&user, &link).unwrap();
        // A real (stale) staging folder holding a symlink to user content.
        let real = staging(&swept, "Real01");
        std::os::unix::fs::symlink(&user, real.join("inside")).unwrap();
        assert_eq!(sweep_with(&swept, AT_ONCE), 1);
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link itself is kept");
        assert!(!real.exists());
        assert!(user.join("keep.txt").exists(), "nothing behind a link is removed");
    }

    /// Set the modification time of `p` (a file or a folder) `secs` back.
    fn backdate(p: &Path, secs: u64) {
        let t = SystemTime::now() - Duration::from_secs(secs);
        File::open(p).unwrap().set_modified(t).unwrap();
    }

    #[test]
    fn idle_floors() {
        let f = FLOORS;
        assert_eq!(idle_floor(Lock::Taken, true, &f), STALE_AFTER);
        assert_eq!(idle_floor(Lock::Taken, false, &f), REMOTE_STALE_AFTER, "a share: another Mac's lock is invisible");
        assert_eq!(idle_floor(Lock::Unsupported, true, &f), REMOTE_STALE_AFTER);
        assert_eq!(idle_floor(Lock::Unsupported, false, &f), REMOTE_STALE_AFTER);
        assert!(PROBE_AFTER < STALE_AFTER && STALE_AFTER < REMOTE_STALE_AFTER);
    }

    #[test]
    fn a_new_folder_is_not_probed() {
        let tmp = tempfile::tempdir().unwrap();
        let p = staging(tmp.path(), "AbC123");
        // Every floor but the probe one at zero: a folder just made (its
        // writer may not have locked it yet) is not touched.
        let floors = Floors { probe_after: PROBE_AFTER, ..Floors::ZERO };
        assert_eq!(sweep_with(tmp.path(), &floors), 0);
        assert!(p.join("clip.mp4").exists());
        // Its writer can still lock it.
        let writer = File::open(&p).unwrap();
        writer.try_lock().unwrap();
        drop(writer);
        backdate(&p, 2 * 60);
        assert_eq!(sweep_with(tmp.path(), &floors), 1);
    }

    #[test]
    fn a_stale_folder_with_a_recent_child_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let p = staging(tmp.path(), "AbC123");
        // The folder itself is old; the file being written in it is not.
        backdate(&p, 60 * 60);
        assert_eq!(sweep(tmp.path()), 0);
        assert!(p.join("clip.mp4").exists());
        // Real floors, everything idle for an hour: removed.
        backdate(&p.join("clip.mp4"), 60 * 60);
        backdate(&p, 60 * 60);
        assert_eq!(sweep(tmp.path()), 1);
        assert!(!p.exists());
    }

    #[test]
    fn a_folder_put_in_place_of_the_locked_one_is_not_it() {
        let tmp = tempfile::tempdir().unwrap();
        let p = staging(tmp.path(), "AbC123");
        let folder = File::open(&p).unwrap();
        assert!(still_at(&folder, &p).unwrap());
        // Swapped for another folder of the same name, then for a symlink.
        std::fs::rename(&p, tmp.path().join("moved")).unwrap();
        std::fs::create_dir(&p).unwrap();
        assert!(!still_at(&folder, &p).unwrap());
        std::fs::remove_dir(&p).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("moved"), &p).unwrap();
        assert!(!still_at(&folder, &p).unwrap(), "a symlink to it is not it");
    }

    #[test]
    fn a_folder_is_swept_at_most_once_in_a_while() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out.mp4");
        sweep_beside(&out);
        // Stale by every floor, but the folder was just swept: left for now.
        let p = staging(tmp.path(), "AbC123");
        backdate(&p.join("clip.mp4"), 2 * 24 * 60 * 60);
        backdate(&p, 2 * 24 * 60 * 60);
        sweep_beside(&out);
        assert!(p.exists());
        // An unthrottled sweep takes it.
        assert_eq!(sweep(tmp.path()), 1);
    }

    #[test]
    fn sweeping_a_missing_folder_does_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(sweep_with(&tmp.path().join("missing"), AT_ONCE), 0);
        sweep_beside(&tmp.path().join("missing").join("out.mp4"));
    }

    // Edit leftovers.

    const EDITS_AT_ONCE: &EditFloors = &EditFloors::ZERO;

    fn edit_file(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, b"partial").unwrap();
        p
    }

    #[test]
    fn edit_names() {
        for n in [".bugle-edit-aZ09xY.mp4", ".bugle-edit-aZ09xY.mov", ".bugle-edit-aZ09xY.gif", ".bugle-edit-aZ09xY.video.mp4", ".bugle-edit-aZ09xY.video.mov"] {
            assert!(is_edit_temp_name(OsStr::new(n)), "{n}");
        }
        for n in [
            ".bugle-edit-aZ09x.mp4",
            ".bugle-edit-aZ09xYz.mp4",
            ".bugle-edit-aZ-9xY.mp4",
            ".bugle-edit-aZ09xY",
            ".bugle-edit-aZ09xY.",
            ".bugle-edit-aZ09xY.png",
            ".bugle-edit-aZ09xY.MP4",
            ".bugle-edit-aZ09xY.mp4.part",
            ".bugle-edit-aZ09xY.video.gif.mp4",
            ".bugle-edit-aZ09xY.video.gif",
            ".bugle-edit-aZ09xY.video.",
            ".bugle-edit-aZ09xY.video",
            ".bugle-edit-aZ09xY.audio.mp4",
            ".bugle-edit-aZ09xYmp4",
            "bugle-edit-aZ09xY.mp4",
            ".Bugle-edit-aZ09xY.mp4",
            ".bugle-export.aZ09xY",
            ".bugle-edit-",
        ] {
            assert!(!is_edit_temp_name(OsStr::new(n)), "{n}");
        }
        // The two patterns never overlap.
        assert!(!is_staging_name(OsStr::new(".bugle-edit-aZ09xY.mp4")));
        assert!(!is_edit_temp_name(OsStr::new(".bugle-export.aZ09xY")));
    }

    #[test]
    fn edit_names_match_what_tempfile_makes() {
        let tmp = tempfile::tempdir().unwrap();
        for suffix in [".mp4", ".mov", ".gif", ".video.mp4", ".video.mov"] {
            let t = tempfile::Builder::new().prefix(EDIT_PREFIX).suffix(suffix).tempfile_in(tmp.path()).unwrap();
            let name = t.path().file_name().unwrap();
            assert!(is_edit_temp_name(name), "{}", name.to_string_lossy());
        }
    }

    #[test]
    fn stale_edit_files_are_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let a = edit_file(tmp.path(), ".bugle-edit-AbC123.mp4");
        let b = edit_file(tmp.path(), ".bugle-edit-AbC123.video.mov");
        let c = edit_file(tmp.path(), ".bugle-edit-Zz9900.gif");
        assert_eq!(sweep_edits_with(tmp.path(), EDITS_AT_ONCE), 3);
        for p in [a, b, c] {
            assert!(!p.exists(), "{}", p.display());
        }
    }

    #[test]
    fn recent_edit_files_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let p = edit_file(tmp.path(), ".bugle-edit-AbC123.mp4");
        assert_eq!(sweep_edits(tmp.path()), 0);
        assert!(p.exists());
        // Just short of the floor: still kept.
        backdate(&p, EDIT_STALE_AFTER.as_secs() - 60);
        assert_eq!(sweep_edits(tmp.path()), 0);
        assert!(p.exists());
        // Real floors, idle for longer than the floor: removed.
        backdate(&p, EDIT_STALE_AFTER.as_secs() + 60);
        assert_eq!(sweep_edits(tmp.path()), 1);
        assert!(!p.exists());
    }

    #[test]
    fn edit_files_in_a_folder_being_edited_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let p = edit_file(tmp.path(), ".bugle-edit-AbC123.video.mp4");
        // What an edit does: a shared lock on the folder, which a sweep's
        // exclusive one conflicts with even within one process.
        let edit = lock_for_edit(tmp.path()).unwrap();
        // A second edit in the same folder can lock it too.
        let other = lock_for_edit(tmp.path()).unwrap();
        assert_eq!(sweep_edits_with(tmp.path(), EDITS_AT_ONCE), 0);
        drop(edit);
        assert_eq!(sweep_edits_with(tmp.path(), EDITS_AT_ONCE), 0);
        assert!(p.exists());
        // Both edits over (as by the process exiting): now it goes.
        drop(other);
        assert_eq!(sweep_edits_with(tmp.path(), EDITS_AT_ONCE), 1);
        assert!(!p.exists());
    }

    #[test]
    fn an_edit_waits_for_a_sweep_then_locks() {
        let tmp = tempfile::tempdir().unwrap();
        // A sweep's exclusive lock, released shortly.
        let sweeping = File::open(tmp.path()).unwrap();
        sweeping.try_lock().unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(sweeping);
        });
        let started = Instant::now();
        let lock = lock_for_edit(tmp.path());
        release.join().unwrap();
        assert!(lock.is_some());
        assert!(started.elapsed() >= Duration::from_millis(150));
    }

    #[test]
    fn an_edit_goes_ahead_unlocked_when_a_sweep_holds_on() {
        let tmp = tempfile::tempdir().unwrap();
        let sweeping = File::open(tmp.path()).unwrap();
        sweeping.try_lock().unwrap();
        assert!(lock_for_edit(tmp.path()).is_none());
        assert!(lock_for_edit(&tmp.path().join("missing")).is_none());
    }

    #[test]
    fn edit_look_alikes_are_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let mut kept = Vec::new();
        for name in [".bugle-edit-AbC12.mp4", ".bugle-edit-AbC1234.mp4", ".bugle-edit-AbC123.png", ".bugle-edit-AbC123", "bugle-edit-AbC123.mp4", "clip.mp4", ".bugle-export.AbC123"] {
            kept.push(edit_file(tmp.path(), name));
        }
        // The right name on a folder is not a file of ours.
        let folder = tmp.path().join(".bugle-edit-Dir001.mp4");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("mine.txt"), b"user").unwrap();
        kept.push(folder.join("mine.txt"));
        // Nor is one with another link to it (a hard link the user made).
        let linked = edit_file(tmp.path(), ".bugle-edit-Hard01.mp4");
        std::fs::hard_link(&linked, tmp.path().join("keep.mp4")).unwrap();
        kept.push(linked);
        // Nor is a file of that name one level down.
        let deeper = tmp.path().join("photos");
        std::fs::create_dir(&deeper).unwrap();
        kept.push(edit_file(&deeper, ".bugle-edit-Deep01.mp4"));
        assert_eq!(sweep_edits_with(tmp.path(), EDITS_AT_ONCE), 0);
        for p in &kept {
            assert!(p.exists(), "{}", p.display());
        }
    }

    #[test]
    fn edit_symlinks_are_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let swept = tmp.path().join("save");
        std::fs::create_dir(&swept).unwrap();
        let user = tmp.path().join("movie.mp4");
        std::fs::write(&user, b"user").unwrap();
        let user_dir = tmp.path().join("user");
        std::fs::create_dir(&user_dir).unwrap();
        std::fs::write(user_dir.join("keep.txt"), b"user").unwrap();
        // Symlinks named like edit files, to a file and to a folder.
        let to_file = swept.join(".bugle-edit-Link01.mp4");
        std::os::unix::fs::symlink(&user, &to_file).unwrap();
        let to_dir = swept.join(".bugle-edit-Link02.mov");
        std::os::unix::fs::symlink(&user_dir, &to_dir).unwrap();
        let real = edit_file(&swept, ".bugle-edit-Real01.gif");
        assert_eq!(sweep_edits_with(&swept, EDITS_AT_ONCE), 1);
        assert!(!real.exists());
        for l in [&to_file, &to_dir] {
            assert!(std::fs::symlink_metadata(l).unwrap().file_type().is_symlink(), "the link itself is kept");
        }
        assert!(user.exists() && user_dir.join("keep.txt").exists(), "nothing behind a link is removed");
    }

    #[test]
    fn the_edit_sweep_leaves_staging_folders_and_back() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = staging(tmp.path(), "AbC123");
        let file = edit_file(tmp.path(), ".bugle-edit-AbC123.mp4");
        assert_eq!(sweep_edits_with(tmp.path(), EDITS_AT_ONCE), 1);
        assert!(folder.join("clip.mp4").exists());
        assert!(!file.exists());
        let file = edit_file(tmp.path(), ".bugle-edit-AbC123.mp4");
        assert_eq!(sweep_with(tmp.path(), AT_ONCE), 1);
        assert!(!folder.exists());
        assert!(file.exists());
    }

    #[test]
    fn a_staging_writer_does_not_block_the_edit_sweep() {
        // The shim locks its own staging folder, not the folder it is in:
        // an export running beside an edit leftover does not keep it.
        let tmp = tempfile::tempdir().unwrap();
        let folder = staging(tmp.path(), "AbC123");
        let held = File::open(&folder).unwrap();
        held.try_lock().unwrap();
        let file = edit_file(tmp.path(), ".bugle-edit-AbC123.mov");
        assert_eq!(sweep_edits_with(tmp.path(), EDITS_AT_ONCE), 1);
        assert!(!file.exists());
        assert!(folder.exists());
    }

    #[test]
    fn edit_idle_floors() {
        let f = EDIT_FLOORS;
        assert_eq!(edit_idle_floor(Lock::Taken, true, &f), EDIT_STALE_AFTER);
        assert_eq!(edit_idle_floor(Lock::Taken, false, &f), REMOTE_STALE_AFTER, "a share: another Mac's lock is invisible");
        assert_eq!(edit_idle_floor(Lock::Unsupported, true, &f), REMOTE_STALE_AFTER);
        assert_eq!(edit_idle_floor(Lock::Unsupported, false, &f), REMOTE_STALE_AFTER);
        assert!(STALE_AFTER <= EDIT_STALE_AFTER && EDIT_STALE_AFTER < REMOTE_STALE_AFTER);
    }

    #[test]
    fn the_removal_goes_by_the_locked_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let save = tmp.path().join("save");
        std::fs::create_dir(&save).unwrap();
        let name = OsStr::new(".bugle-edit-AbC123.mp4");
        edit_file(&save, ".bugle-edit-AbC123.mp4");
        let folder = File::open(&save).unwrap();
        // The folder's path is moved and a symlink to user files put in its
        // place: the removal still acts in the folder that was opened.
        let user = tmp.path().join("user");
        std::fs::create_dir(&user).unwrap();
        let user_file = edit_file(&user, ".bugle-edit-AbC123.mp4");
        let moved = tmp.path().join("moved");
        std::fs::rename(&save, &moved).unwrap();
        std::os::unix::fs::symlink(&user, &save).unwrap();
        assert!(remove_edit_temp_if_stale(&folder, name, Duration::ZERO).unwrap());
        assert!(!moved.join(name).exists());
        assert!(user_file.exists());
        // A folder with the name is kept.
        std::fs::create_dir(moved.join(name)).unwrap();
        assert!(!remove_edit_temp_if_stale(&folder, name, Duration::ZERO).unwrap());
        assert!(moved.join(name).is_dir());
    }

    #[test]
    fn edit_sweeping_a_missing_or_empty_folder_does_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(sweep_edits_with(&tmp.path().join("missing"), EDITS_AT_ONCE), 0);
        assert_eq!(sweep_edits_with(tmp.path(), EDITS_AT_ONCE), 0);
    }

    #[test]
    fn sweep_beside_also_sweeps_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let p = edit_file(tmp.path(), ".bugle-edit-AbC123.mp4");
        backdate(&p, 2 * 24 * 60 * 60);
        sweep_beside(&tmp.path().join("out.mp4"));
        assert!(!p.exists());
    }
}
