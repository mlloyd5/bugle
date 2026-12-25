//! Starting Bugle again: a small shell waits for this process to be gone and
//! then opens the app. The caller quits as usual right after ([`spawn`]); if
//! that is refused after all, the shell gives up by itself.

use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Waits up to 30 s for process `$1` to end, then runs the arguments from
/// `$3` on. With a bundle identifier in `$2` they are `open -n <bundle> …`,
/// and when that fails (the app was moved while it ran, or a temporary place
/// macOS ran it from is gone) the app is opened by its identifier instead.
const WAIT_THEN_RUN: &str = r#"pid=$1; id=$2; shift 2; n=0
while kill -0 "$pid" 2>/dev/null; do n=$((n+1)); [ "$n" -gt 300 ] && exit 1; sleep 0.1; done
[ -n "$id" ] || exec "$@"
"$@" && exit 0
open=$1; shift 3
exec "$open" -n -b "$id" "$@""#;

/// Open this app again, with `config` if this run was given one, as soon as
/// this process has ended. `from_welcome`: from the welcome view, which then
/// shows that it worked.
pub fn spawn(config: Option<&Path>, serve: bool, from_welcome: bool) -> Result<()> {
    let exe = std::env::current_exe().context("finding the app")?;
    let bundle_id = bugle_platform::login_item::bundle_id();
    let what = command_line(&exe, bundle_id.is_some(), config, serve, from_welcome);
    waiting(std::process::id(), bundle_id.as_deref(), &what).spawn().context("starting the relaunch helper")?;
    Ok(())
}

fn waiting(pid: u32, bundle_id: Option<&str>, command: &[OsString]) -> Command {
    let mut c = Command::new("/bin/sh");
    c.arg("-c").arg(WAIT_THEN_RUN).arg("bugle-relaunch").arg(pid.to_string()).arg(bundle_id.unwrap_or_default()).args(command);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c
}

/// What opens the app again: LaunchServices for the bundle `exe` is in (as
/// Finder would, so the permissions are the app's own), else `exe` itself.
fn command_line(exe: &Path, bundled: bool, config: Option<&Path>, serve: bool, from_welcome: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    if let Some(c) = config {
        args.extend(["--config".into(), std::path::absolute(c).unwrap_or_else(|_| c.to_path_buf()).into()]);
    }
    if serve {
        args.push("--serve".into());
    }
    if from_welcome {
        args.push("--relaunched".into());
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
        assert_eq!(text(command_line(exe, true, None, false, false)), ["/usr/bin/open", "-n", "/Applications/My Apps/Bugle.app"]);
        assert_eq!(
            text(command_line(exe, true, Some(Path::new("/c/config.toml")), true, true)),
            ["/usr/bin/open", "-n", "/Applications/My Apps/Bugle.app", "--args", "--config", "/c/config.toml", "--serve", "--relaunched"]
        );
        assert_eq!(text(command_line(Path::new("/t/bugle-app"), false, None, true, false)), ["/t/bugle-app", "--serve"]);
    }

    #[test]
    fn the_helper_waits_for_the_process_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let done = tmp.path().join("it ran");
        let mut app = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let mut helper = waiting(app.id(), None, &["/usr/bin/touch".into(), done.clone().into()]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(!done.exists(), "ran while the app was still there");
        app.kill().unwrap();
        app.wait().unwrap();
        assert!(helper.wait().unwrap().success());
        assert!(done.exists());
    }

    #[test]
    fn an_app_that_was_moved_is_opened_by_its_identifier() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        // Stands in for /usr/bin/open: notes its arguments, and fails for a
        // bundle that is not there.
        let (open, log) = (tmp.path().join("open"), tmp.path().join("log"));
        std::fs::write(&open, format!("#!/bin/sh\necho \"$*\" >> '{}'\n[ \"$2\" = -b ] || [ -e \"$2\" ]\n", log.display())).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bundle = tmp.path().join("Bugle.app");
        let relaunch = || {
            let mut app = Command::new("/usr/bin/true").spawn().unwrap();
            app.wait().unwrap();
            let mut command = command_line(&bundle.join("Contents/MacOS/bugle-app"), true, None, true, false);
            command[0] = open.clone().into();
            let _ = std::fs::remove_file(&log);
            assert!(waiting(app.id(), Some("org.example.app"), &command).status().unwrap().success());
            std::fs::read_to_string(&log).unwrap()
        };
        let by_path = format!("-n {} --args --serve\n", bundle.display());
        assert_eq!(relaunch(), format!("{by_path}-n -b org.example.app --args --serve\n"));
        std::fs::create_dir(&bundle).unwrap();
        assert_eq!(relaunch(), by_path, "still where it was");
    }
}
