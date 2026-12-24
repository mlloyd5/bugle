//! Starting Bugle again: a small shell waits for this process to be gone and
//! then opens the app. The caller quits as usual right after ([`spawn`]); if
//! that is refused after all, the shell gives up by itself.

use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Waits up to 30 s for process `$1` to end, then runs the rest of the
/// arguments.
const WAIT_THEN_RUN: &str = r#"pid=$1; shift; n=0
while kill -0 "$pid" 2>/dev/null; do n=$((n+1)); [ "$n" -gt 300 ] && exit 1; sleep 0.1; done
exec "$@""#;

/// Open this app again, with `config` if this run was given one, as soon as
/// this process has ended.
pub fn spawn(config: Option<&Path>, serve: bool) -> Result<()> {
    let exe = std::env::current_exe().context("finding the app")?;
    let bundled = bugle_platform::login_item::in_app_bundle();
    let what = command_line(&exe, bundled, config, serve);
    waiting(std::process::id(), &what).spawn().context("starting the relaunch helper")?;
    Ok(())
}

fn waiting(pid: u32, command: &[OsString]) -> Command {
    let mut c = Command::new("/bin/sh");
    c.arg("-c").arg(WAIT_THEN_RUN).arg("bugle-relaunch").arg(pid.to_string()).args(command);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c
}

/// What opens the app again: LaunchServices for the bundle `exe` is in (as
/// Finder would, so the permissions are the app's own), else `exe` itself.
fn command_line(exe: &Path, bundled: bool, config: Option<&Path>, serve: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    if let Some(c) = config {
        args.extend(["--config".into(), std::path::absolute(c).unwrap_or_else(|_| c.to_path_buf()).into()]);
    }
    if serve {
        args.push("--serve".into());
    }
    // <bundle>/Contents/MacOS/bugle-app
    let bundle: Option<PathBuf> = exe.ancestors().nth(3).filter(|_| bundled).map(Path::to_path_buf);
    let Some(bundle) = bundle else {
        args.insert(0, exe.into());
        return args;
    };
    let mut out: Vec<OsString> = vec!["/usr/bin/open".into(), "-n".into(), bundle.into()];
    if !args.is_empty() {
        out.push("--args".into());
        out.extend(args);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_command_reopens_the_bundle_or_the_binary() {
        let text = |v: Vec<OsString>| v.iter().map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let exe = Path::new("/Applications/My Apps/Bugle.app/Contents/MacOS/bugle-app");
        assert_eq!(text(command_line(exe, true, None, false)), ["/usr/bin/open", "-n", "/Applications/My Apps/Bugle.app"]);
        assert_eq!(
            text(command_line(exe, true, Some(Path::new("/c/config.toml")), true)),
            ["/usr/bin/open", "-n", "/Applications/My Apps/Bugle.app", "--args", "--config", "/c/config.toml", "--serve"]
        );
        assert_eq!(text(command_line(Path::new("/t/bugle-app"), false, None, true)), ["/t/bugle-app", "--serve"]);
    }

    #[test]
    fn the_helper_waits_for_the_process_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let done = tmp.path().join("it ran");
        let mut app = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let mut helper = waiting(app.id(), &["/usr/bin/touch".into(), done.clone().into()]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(!done.exists(), "ran while the app was still there");
        app.kill().unwrap();
        app.wait().unwrap();
        assert!(helper.wait().unwrap().success());
        assert!(done.exists());
    }
}
