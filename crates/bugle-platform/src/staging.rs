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
//! `.video.mov` (the silent render before its audio is muxed). A video
//! file does not exist while its writer works (video writers stage in a
//! `.bugle-export.` folder and rename the finished file over the name); a
//! GIF is written straight into its name, its time advancing as it grows.
//! They are files, never folders, and are removed or renamed when the edit
//! ends, unless the process is killed; [`sweep_edits`] removes such
//! leftovers.
//!
//! A file cannot carry the lock itself (writers replace it by renaming a
//! new file over it), so the lock is on the folder: every edit holds an
//! [`EditGuard`] ([`guard_edit`]), a shared `flock` on the output's folder,
//! from before it creates its first temporary file until it has removed or
//! renamed its last. A sweep takes the exclusive lock on that
//! folder without waiting, and holds it while it removes anything, so while
//! any edit on this Mac that got the lock works in the folder nothing there
//! is removed, and no edit can start creating files halfway through a
//! sweep. An edit that cannot get the lock within 2 s (a sweep that holds
//! on, another program's exclusive lock on the folder, or a volume without
//! locks) goes ahead without it, protected by its files' times alone: until
//! its guard is dropped (also on failure or panic) a keep-alive sets the
//! time of each of its temporary files to now once
//! [`EDIT_KEEP_FRESH_EVERY`] has passed by the wall clock, checking every
//! [`EDIT_KEEP_FRESH_TICK`]. While the Mac is awake none of them is ever
//! older than about that interval, far below any idle floor, not even the
//! finished silent render that the audio mux only reads, for what can be
//! hours. The keep-alive's waits stop while the Mac sleeps, so after a
//! sleep longer than a floor its files look idle until its next check, at
//! most one tick after waking: a sweep in that window can still remove
//! them. Once the edit is gone, by ending or by its process being killed,
//! nothing touches them, and its leftovers age out and are removed as any
//! others. Another program's shared lock on the folder keeps sweeps from
//! removing anything there. A file is removed only when:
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
use std::sync::{mpsc, Arc, Mutex};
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
/// lock, so this only protects an edit that runs without it: one that could
/// not get the lock keeps its files fresh while it runs (see [`EditGuard`]),
/// and an older build that does not lock has them only while being written
/// or briefly after, except the finished silent render, which its audio mux
/// reads untouched for as long as the mux runs.
pub const EDIT_STALE_AFTER: Duration = Duration::from_secs(60 * 60);

/// How long an edit waits for a sweep holding its folder's lock.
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

/// How often an edit without the folder's lock sets its temporary files'
/// times to now, by the wall clock: well below [`EDIT_STALE_AFTER`].
pub const EDIT_KEEP_FRESH_EVERY: Duration = Duration::from_secs(10 * 60);

/// How often that keep-alive wakes to check the wall clock. Its waits run
/// on a clock that stops while the Mac sleeps, so after a sleep it notices
/// that the files' times have aged within this long of waking.
pub const EDIT_KEEP_FRESH_TICK: Duration = Duration::from_secs(30);

/// The lock wait and keep-alive timing of an edit guard (tests lower them).
#[derive(Debug, Clone)]
pub(crate) struct EditTiming {
    pub lock_wait: Duration,
    pub every: Duration,
    pub tick: Duration,
    /// Each file the keep-alive (not the first touch on registering) set the
    /// time of, in order.
    pub touched: Option<Arc<Mutex<Vec<PathBuf>>>>,
}

const EDIT_TIMING: EditTiming = EditTiming { lock_wait: EDIT_LOCK_WAIT, every: EDIT_KEEP_FRESH_EVERY, tick: EDIT_KEEP_FRESH_TICK, touched: None };

/// A shared lock on a folder an edit works in (see "Edit leftovers" above),
/// held until dropped.
#[derive(Debug)]
struct EditLock {
    _folder: File,
}

/// Take the shared edit lock on `dir`, waiting up to `wait` for a sweep that
/// holds it. `None` (logged) when it cannot be had.
fn lock_for_edit(dir: &Path, wait: Duration) -> Option<EditLock> {
    let folder = match OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(dir) {
        Ok(f) => f,
        Err(e) => {
            tracing::debug!("editing in {} without a lock: {e}", dir.display());
            return None;
        }
    };
    let deadline = Instant::now() + wait;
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

/// What protects an edit's temporary files from sweeps until it is dropped
/// (see "Edit leftovers" above): the folder's shared lock, or, when that
/// could not be had, a keep-alive that sets the time of every file passed to
/// [`EditGuard::keep_fresh`] to now every [`EDIT_KEEP_FRESH_EVERY`] by the
/// wall clock (checked every [`EDIT_KEEP_FRESH_TICK`]). Dropped after the
/// edit's temporary files are gone; once it is dropped (also when the edit
/// fails or panics) no file is touched again, so what the edit left ages
/// out as before.
#[must_use = "the edit's files are only protected while the guard is held"]
#[derive(Debug)]
pub struct EditGuard {
    /// Held, not read: the lock lasts as long as the guard.
    _lock: Option<EditLock>,
    /// The files to keep fresh; emptied when dropped. Touches happen while
    /// it is held, so none is in flight once the guard is gone.
    files: Arc<Mutex<Vec<PathBuf>>>,
    /// Stops the keep-alive (if any) when dropped.
    _stop: Option<mpsc::Sender<()>>,
}

/// Take the shared edit lock on the folder `dir`, waiting up to 2 s for a
/// sweep that holds it, or, if it cannot be had, start keeping the edit's
/// files fresh. Hold the guard from before the edit creates its first
/// temporary file until its last is removed or renamed.
pub fn guard_edit(dir: &Path) -> EditGuard {
    #[cfg(feature = "test-hooks")]
    if let Some(t) = test_hooks::edit_timing() {
        return guard_edit_with(dir, &t);
    }
    guard_edit_with(dir, &EDIT_TIMING)
}

pub(crate) fn guard_edit_with(dir: &Path, timing: &EditTiming) -> EditGuard {
    let lock = lock_for_edit(dir, timing.lock_wait);
    let files = Arc::new(Mutex::new(Vec::new()));
    let stop = if lock.is_some() { None } else { keep_fresh_in_background(dir, files.clone(), timing.clone()) };
    EditGuard { _lock: lock, files, _stop: stop }
}

impl EditGuard {
    /// Whether the edit holds the folder's lock.
    #[cfg(test)]
    fn is_locked(&self) -> bool {
        self._lock.is_some()
    }

    /// Count `path` as one of the edit's temporary files: its time is set to
    /// now if it exists yet (a video writer stages its file and only renames
    /// it onto `path` when done), and, without the lock, kept fresh while
    /// the guard is held. Never creates it; a failure is only logged.
    pub fn keep_fresh(&self, path: &Path) {
        let mut files = self.files.lock().unwrap_or_else(|e| e.into_inner());
        touch(path);
        files.push(path.to_path_buf());
    }
}

impl Drop for EditGuard {
    fn drop(&mut self) {
        // Waits for a touch in flight (so a touch stalled on a slow volume
        // delays the edit's return); `_stop` then ends the keep-alive.
        self.files.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// Whether the keep-alive should touch its files now, `last` being when it
/// last did, by the wall clock: once `every` has passed (including over a
/// sleep, which the wall clock counts), or if the clock was set back.
fn touch_due(last: SystemTime, now: SystemTime, every: Duration) -> bool {
    now.duration_since(last).map_or(true, |d| d >= every)
}

/// Every `timing.tick`, set the time of each of `files` to now if
/// [`touch_due`], until the sender returned is dropped. `None` (logged)
/// when no thread can be started: the edit then has only its files' last
/// write times, as before.
fn keep_fresh_in_background(dir: &Path, files: Arc<Mutex<Vec<PathBuf>>>, timing: EditTiming) -> Option<mpsc::Sender<()>> {
    let (stop, stopped) = mpsc::channel::<()>();
    let spawned = std::thread::Builder::new().name("bugle-edit-keep-fresh".into()).spawn(move || {
        let mut last = SystemTime::now();
        while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(timing.tick) {
            let now = SystemTime::now();
            if !touch_due(last, now, timing.every) {
                continue;
            }
            last = now;
            for f in files.lock().unwrap_or_else(|e| e.into_inner()).iter() {
                if touch(f) {
                    if let Some(log) = &timing.touched {
                        log.lock().unwrap_or_else(|e| e.into_inner()).push(f.clone());
                    }
                }
            }
        }
    });
    match spawned {
        Ok(_) => Some(stop),
        Err(e) => {
            tracing::debug!("not keeping the edit files in {} fresh: {e}", dir.display());
            None
        }
    }
}

/// Set the access and modification times of `path` to now, by name, without
/// following a symlink or creating anything. Whether it did; a missing file
/// is skipped quietly, any other failure is logged.
fn touch(path: &Path) -> bool {
    let c = match CString::new(path.as_os_str().as_bytes()) {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!("could not refresh the time of {}: {e}", path.display());
            return false;
        }
    };
    if unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), std::ptr::null(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::debug!("could not refresh the time of {}: {e}", path.display());
        }
        return false;
    }
    true
}

/// Hooks for other crates' tests (the `test-hooks` feature, enabled only
/// by dev-dependencies): lower the lock wait and keep-alive timing of the
/// edits guarded on this thread, and see what the keep-alive touched.
#[cfg(feature = "test-hooks")]
pub mod test_hooks {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static TIMING: RefCell<Option<EditTiming>> = const { RefCell::new(None) };
    }

    pub(super) fn edit_timing() -> Option<EditTiming> {
        TIMING.with(|t| t.borrow().clone())
    }

    /// Until the value returned is dropped, edits guarded on this thread
    /// wait `lock_wait` for the lock and, without it, touch their files
    /// every `tick` (no wall-clock interval). Returns the log of the
    /// keep-alive's touches.
    #[must_use = "the timing is reset when this is dropped"]
    pub fn edit_timing_for_tests(lock_wait: Duration, tick: Duration) -> (EditTimingOverride, Arc<Mutex<Vec<PathBuf>>>) {
        let touched = Arc::new(Mutex::new(Vec::new()));
        let t = EditTiming { lock_wait, every: Duration::ZERO, tick, touched: Some(touched.clone()) };
        TIMING.with(|c| *c.borrow_mut() = Some(t));
        (EditTimingOverride { _not_send: std::marker::PhantomData }, touched)
    }

    /// Resets the timing set by [`edit_timing_for_tests`] when dropped.
    #[derive(Debug)]
    pub struct EditTimingOverride {
        _not_send: std::marker::PhantomData<*const ()>,
    }

    impl Drop for EditTimingOverride {
        fn drop(&mut self) {
            TIMING.with(|c| *c.borrow_mut() = None);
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
        let edit = lock_for_edit(tmp.path(), EDIT_LOCK_WAIT).unwrap();
        // A second edit in the same folder can lock it too.
        let other = lock_for_edit(tmp.path(), EDIT_LOCK_WAIT).unwrap();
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
        let lock = lock_for_edit(tmp.path(), EDIT_LOCK_WAIT);
        release.join().unwrap();
        assert!(lock.is_some());
        assert!(started.elapsed() >= Duration::from_millis(150));
    }

    #[test]
    fn an_edit_goes_ahead_unlocked_when_a_sweep_holds_on() {
        let tmp = tempfile::tempdir().unwrap();
        let sweeping = File::open(tmp.path()).unwrap();
        sweeping.try_lock().unwrap();
        assert!(lock_for_edit(tmp.path(), EDIT_LOCK_WAIT).is_none());
        assert!(lock_for_edit(&tmp.path().join("missing"), EDIT_LOCK_WAIT).is_none());
    }

    fn modified(p: &Path) -> SystemTime {
        std::fs::symlink_metadata(p).unwrap().modified().unwrap()
    }

    /// Wait (briefly) until `p` was modified within the last `within`.
    fn wait_until_fresh(p: &Path, within: Duration) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while older_than(modified(p), within) {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    /// The real local floor for both cases, so the test holds whatever
    /// volume the temporary folder is on.
    const AN_HOUR: &EditFloors = &EditFloors { stale_after: EDIT_STALE_AFTER, remote_stale_after: EDIT_STALE_AFTER };

    /// No lock wait, and a keep-alive touching every `tick_ms`.
    fn fast(tick_ms: u64) -> EditTiming {
        EditTiming { lock_wait: Duration::ZERO, every: Duration::ZERO, tick: Duration::from_millis(tick_ms), touched: None }
    }

    #[test]
    fn the_keep_alive_goes_by_the_wall_clock() {
        let now = SystemTime::now();
        let every = EDIT_KEEP_FRESH_EVERY;
        assert!(!touch_due(now - Duration::from_secs(60), now, every));
        assert!(touch_due(now - every, now, every));
        // Woken from a sleep longer than the interval: the wall clock moved
        // on although the keep-alive's own wait barely did, so its next
        // check touches.
        assert!(touch_due(now - 2 * EDIT_STALE_AFTER, now, every));
        // The clock set back: touched too, rather than waiting it out.
        assert!(touch_due(now + Duration::from_secs(60), now, every));
        assert!(EDIT_KEEP_FRESH_TICK < EDIT_KEEP_FRESH_EVERY);
    }

    #[test]
    fn the_keep_alive_does_not_touch_on_every_tick() {
        let tmp = tempfile::tempdir().unwrap();
        let sweeping = File::open(tmp.path()).unwrap();
        sweeping.try_lock().unwrap();
        // Checks every 5 ms, but touches only once an hour has passed.
        let touched = Arc::new(Mutex::new(Vec::new()));
        let timing = EditTiming { every: EDIT_STALE_AFTER, touched: Some(touched.clone()), ..fast(5) };
        let edit = guard_edit_with(tmp.path(), &timing);
        drop(sweeping);
        assert!(!edit.is_locked());
        let silent = edit_file(tmp.path(), ".bugle-edit-AbC123.video.mp4");
        edit.keep_fresh(&silent);
        backdate(&silent, 60);
        std::thread::sleep(Duration::from_millis(60));
        assert!(older_than(modified(&silent), Duration::from_secs(30)));
        assert!(touched.lock().unwrap().is_empty());
    }

    #[test]
    fn an_unlocked_edit_keeps_its_silent_render_through_a_long_mux() {
        let tmp = tempfile::tempdir().unwrap();
        // A sweep (or another program) holds the folder past the edit's
        // wait: the edit goes ahead without the lock.
        let sweeping = File::open(tmp.path()).unwrap();
        sweeping.try_lock().unwrap();
        let edit = guard_edit_with(tmp.path(), &fast(20));
        assert!(!edit.is_locked());
        drop(sweeping);
        // Its output is not written yet (video writers stage it); its
        // finished silent render has been read by the mux, untouched, for
        // longer than the floor.
        let output = tmp.path().join(".bugle-edit-AbC123.mp4");
        edit.keep_fresh(&output);
        let silent = edit_file(tmp.path(), ".bugle-edit-AbC123.video.mp4");
        edit.keep_fresh(&silent);
        backdate(&silent, 2 * EDIT_STALE_AFTER.as_secs());
        // The keep-alive brings it back, and a sweep (now able to take the
        // exclusive lock) keeps it.
        assert!(wait_until_fresh(&silent, EDIT_STALE_AFTER));
        assert_eq!(sweep_edits_with(tmp.path(), AN_HOUR), 0);
        assert!(silent.exists());
        assert!(!output.exists(), "keeping fresh never creates a file");
        // The edit is gone (ended, or its process killed): nothing touches
        // the render any more, and it ages out as any leftover.
        drop(edit);
        backdate(&silent, 2 * EDIT_STALE_AFTER.as_secs());
        std::thread::sleep(Duration::from_millis(60));
        assert!(older_than(modified(&silent), EDIT_STALE_AFTER));
        assert_eq!(sweep_edits_with(tmp.path(), AN_HOUR), 1);
        assert!(!silent.exists());
    }

    #[test]
    fn a_locked_edit_needs_no_keep_alive() {
        let tmp = tempfile::tempdir().unwrap();
        let edit = guard_edit_with(tmp.path(), &fast(20));
        assert!(edit.is_locked());
        let silent = edit_file(tmp.path(), ".bugle-edit-AbC123.video.mov");
        backdate(&silent, 2 * EDIT_STALE_AFTER.as_secs());
        // Registering it still sets its time once (for sweeps that cannot
        // see the lock, as on another Mac), but nothing does so again.
        edit.keep_fresh(&silent);
        assert!(!older_than(modified(&silent), EDIT_STALE_AFTER));
        backdate(&silent, 2 * EDIT_STALE_AFTER.as_secs());
        std::thread::sleep(Duration::from_millis(60));
        assert!(older_than(modified(&silent), EDIT_STALE_AFTER));
        // The lock is what keeps it.
        assert_eq!(sweep_edits_with(tmp.path(), EDITS_AT_ONCE), 0);
        drop(edit);
        assert_eq!(sweep_edits_with(tmp.path(), AN_HOUR), 1);
    }

    #[test]
    fn keeping_fresh_never_fails_or_follows() {
        let tmp = tempfile::tempdir().unwrap();
        let sweeping = File::open(tmp.path()).unwrap();
        sweeping.try_lock().unwrap();
        let edit = guard_edit_with(tmp.path(), &fast(5));
        drop(sweeping);
        let user = tmp.path().join("movie.mp4");
        std::fs::write(&user, b"user").unwrap();
        backdate(&user, 2 * EDIT_STALE_AFTER.as_secs());
        let link = tmp.path().join(".bugle-edit-Link01.mp4");
        std::os::unix::fs::symlink(&user, &link).unwrap();
        // Missing files, a missing folder, and a symlink: nothing created,
        // nothing behind the link touched, no error.
        edit.keep_fresh(&tmp.path().join(".bugle-edit-Gone01.gif"));
        edit.keep_fresh(&tmp.path().join("missing").join(".bugle-edit-Gone02.gif"));
        edit.keep_fresh(&link);
        std::thread::sleep(Duration::from_millis(30));
        drop(edit);
        assert!(!tmp.path().join(".bugle-edit-Gone01.gif").exists());
        assert!(!tmp.path().join("missing").exists());
        assert!(older_than(modified(&user), EDIT_STALE_AFTER));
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
        // Two refreshes missed still leave a live edit's file short of the
        // lowest floor it can be swept by.
        assert!(3 * EDIT_KEEP_FRESH_EVERY < EDIT_STALE_AFTER);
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
