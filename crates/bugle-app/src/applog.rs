//! Logging: to stderr, and when running from Bugle.app (where nobody sees
//! stderr) also to `~/Library/Logs/Bugle/bugle.log`, panics included.
//!
//! The file is kept small: past [`LIMIT`] it becomes `bugle.previous.log`
//! (replacing the last one) and a new one starts, at launch and while the
//! app runs. Both are readable by the owner only. What goes in is what
//! `tracing` gets: actions, file names and errors. Tokens and keys are never
//! logged anywhere, so they are not here either.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter, Layer};

const LIMIT: u64 = 1024 * 1024;

/// Where the log is, whether or not this run writes one.
pub fn path() -> PathBuf {
    bugle_core::config::expand_tilde("~/Library/Logs/Bugle/bugle.log")
}

/// Whether this run writes the file.
pub fn to_file(smoke_test: bool) -> bool {
    bugle_platform::login_item::in_app_bundle() && !smoke_test
}

/// Set up logging; call once, first thing.
pub fn init(verbose: bool, smoke_test: bool) {
    let filter = || EnvFilter::try_from_default_env().unwrap_or_else(|_| if verbose { "debug" } else { "info" }.into());
    let stderr = fmt::layer().with_writer(std::io::stderr).with_target(false).with_filter(filter());
    let file = to_file(smoke_test).then(|| Rotating::open(&path(), LIMIT)).and_then(|f| match f {
        Ok(f) => Some(f),
        Err(e) => {
            eprintln!("no log file ({}): {e}", path().display());
            None
        }
    });
    let logs_to_file = file.is_some();
    let file = file.map(|f| fmt::layer().with_writer(Mutex::new(f)).with_ansi(false).with_target(false).with_filter(filter()));
    tracing_subscriber::registry().with(stderr).with(file).init();
    if logs_to_file {
        tracing::info!("Bugle {} started", env!("CARGO_PKG_VERSION"));
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            tracing::error!("panic: {info}\n{}", std::backtrace::Backtrace::force_capture());
            before(info);
        }));
    }
}

/// An append-only file that starts over once it is `limit` bytes long.
struct Rotating {
    path: PathBuf,
    limit: u64,
    file: File,
    len: u64,
}

impl Rotating {
    fn open(path: &Path, limit: u64) -> std::io::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if std::fs::metadata(path).is_ok_and(|m| m.len() >= limit) {
            std::fs::rename(path, previous(path))?;
        }
        let file = OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { path: path.to_path_buf(), limit, file, len })
    }
}

fn previous(path: &Path) -> PathBuf {
    path.with_extension("previous.log")
}

impl Write for Rotating {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // One write is one line, so lines are never split over two files.
        if self.len >= self.limit {
            if let Ok(new) = Self::open(&self.path, self.limit) {
                *self = new;
            }
        }
        let n = self.file.write(buf)?;
        self.len += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_log_is_private_and_never_grows_past_two_files() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("Bugle").join("bugle.log");
        let mut log = Rotating::open(&path, 100).unwrap();
        for i in 0..50 {
            log.write_all(format!("line {i:02}.....\n").as_bytes()).unwrap();
        }
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let sizes: Vec<u64> = std::fs::read_dir(path.parent().unwrap()).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).collect();
        assert_eq!(sizes.len(), 2, "{sizes:?}");
        assert!(sizes.iter().all(|s| *s < 100 + 20), "{sizes:?}");
        let text = std::fs::read_to_string(previous(&path)).unwrap() + &std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("line 49.....\n") && text.lines().all(|l| l.len() == 12), "{text}");

        // The next launch goes on in the same file, or starts over when it is full.
        drop(log);
        std::fs::write(&path, "x".repeat(100)).unwrap();
        assert_eq!(Rotating::open(&path, 100).unwrap().len, 0);
        assert_eq!(std::fs::metadata(previous(&path)).unwrap().len(), 100);
        std::fs::write(&path, "short\n").unwrap();
        assert_eq!(Rotating::open(&path, 100).unwrap().len, 6);
    }
}
