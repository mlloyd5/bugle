//! `--smoke-test` step for the notices the app shows once it has reaped a
//! recording that stopped by itself ([`crate::App::on_reaped`]): each case
//! makes such a recording, waits for the notice, checks what it said and how
//! it was shown (the quick-access panel, a toast or an error toast) and that
//! it is on screen (a window of it that was not there before the case), and,
//! with screenshots on ([`smoke_shots`]), takes a
//! picture of it.
//!
//! 1. *Recording saved*: this app's own recording that stopped by itself.
//!    The step starts a short recording with a `max_seconds` and then tells
//!    the app it started it, as the worker does after *Record Video*
//!    (`AppEvent::RecordStarted` with what the start returned, then
//!    `AppEvent::Done`), since a selection cannot be made without a person.
//!    The app's own recordings have no `max_seconds`; theirs stop by
//!    themselves at a GIF's size or length cap, which takes ten minutes, so
//!    `max_seconds` stands in for that cap. The notice is the same.
//! 2. *Recording stopped early*: a recording (an Agent API caller's) whose
//!    capture fails after it captured some frames, through
//!    [`Engine::fail_recording_capture`] (used nowhere else), which stops
//!    the stream and reports the failure as ScreenCaptureKit does. The reap
//!    keeps what was captured.
//! 3. *Recording failed…*: a reap that cannot finalise. A GIF recording with
//!    a `max_seconds` of 0 stops before its first frame, so finalising it
//!    fails with "no frames were captured", as it does for a stream that
//!    fails before its first frame. No hook: the API takes such a request.
//!
//! The recordings (the stream recorder for 1 and 2, without audio or the
//! pointer) cover a small corner of the main display, go to the temporary
//! folder and are deleted (files, pointer-event tracks and history entries)
//! afterwards unless `BUGLE_SMOKE_KEEP` is set. Cases 1 and 2 are skipped
//! where the stream recorder is unavailable or not used, and the step when
//! `[sync]` would copy or upload a recording or Screen Recording access is
//! not granted.

use crate::quick_access::QuickEvent;
use crate::recording_view::{self, STOPPED_EARLY_TITLE};
use crate::{meter_smoke, smoke_shots, Action, AppEvent, Notice, Proxy};
use bugle_core::{CaptureTarget, MediaKind, RecordRequest, RecordingFormat, RecordingState, Rect};
use bugle_engine::Engine;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

/// Case 1's `max_seconds`: long enough for the *Recording video* toast the
/// start shows (3 s) to be gone before the notice comes.
const SAVED_AFTER_S: f64 = 3.5;
/// Case 2's `max_seconds`, in case the capture failure never comes.
const FAIL_BY_S: f64 = 15.0;
/// How long case 2 records before its capture fails.
const FAIL_AFTER: Duration = Duration::from_millis(1200);
/// What case 2's capture failure says.
const FAILURE: &str = "the display was disconnected (smoke test)";
/// How long the app may take to show a notice once the recording stopped
/// (the reap comes on the housekeeping tick, about once a second).
const SHOW_TIMEOUT: Duration = Duration::from_secs(6);

/// How the app showed a reaped recording's notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// The quick-access panel, with its generation.
    Panel(u64),
    Toast,
    ErrorToast,
}

impl Shown {
    fn kind(self) -> &'static str {
        match self {
            Shown::Panel(_) => "quick-access panel",
            Shown::Toast => "toast",
            Shown::ErrorToast => "error toast",
        }
    }
}

/// A notice the app showed for a reaped recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub shown: Shown,
    pub title: String,
    pub subtitle: String,
}

/// Set once the step starts: before that (outside the smoke test, always)
/// nothing is noted.
static NOTING: AtomicBool = AtomicBool::new(false);
/// Every notice shown for a reaped recording since the step started, oldest
/// first.
static TOLD: Mutex<Vec<Told>> = Mutex::new(Vec::new());

/// Main thread, once a reaped recording's notice is up: note it, while the
/// step runs.
pub fn note_told(shown: Shown, title: &str, subtitle: &str) {
    if !NOTING.load(Ordering::SeqCst) {
        return;
    }
    TOLD.lock().unwrap_or_else(|e| e.into_inner()).push(Told { shown, title: title.into(), subtitle: subtitle.into() });
}

fn told() -> Vec<Told> {
    TOLD.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn say(msg: impl AsRef<str>) {
    eprintln!("smoke test: reap notices: {}", msg.as_ref());
}

/// What a case's notice must be: how it is shown (`panel`: the quick-access
/// panel, else a toast; `error`: an error toast) and its two lines.
#[derive(Debug, Clone, PartialEq)]
struct Want {
    panel: bool,
    error: bool,
    title: String,
    subtitle: String,
}

/// *Recording saved* for this app's own recording of `seconds` saved as
/// `file`; shown on the panel when quick access is on.
fn want_saved(quick_access: bool, seconds: f64, file: &str) -> Want {
    Want { panel: quick_access, error: false, title: recording_view::saved_title(seconds), subtitle: file.into() }
}

/// *Recording stopped early* for a recording whose capture stream failed
/// with `cause` (the error's own words, which the stream recorder's failure
/// puts after "the capture stream stopped: "), saved as `file`.
fn want_stopped_early(quick_access: bool, cause: &str, file: &str) -> Want {
    let mut why = cause.to_string();
    if let Some(c) = why.get_mut(..1) {
        c.make_ascii_uppercase();
    }
    Want { panel: quick_access, error: false, title: STOPPED_EARLY_TITLE.into(), subtitle: format!("{why}.\nSaved {file}") }
}

/// The error toast for a reap that failed with `error`.
fn want_failed(error: &str) -> Want {
    Want { panel: false, error: true, title: "Bugle".into(), subtitle: recording_view::reap_failed(error) }
}

/// How `told` differs from `want`; empty when it matches.
fn mismatches(case: &str, told: &Told, want: &Want) -> Vec<String> {
    let mut out = Vec::new();
    let kind_ok = match told.shown {
        Shown::Panel(_) => want.panel && !want.error,
        Shown::Toast => !want.panel && !want.error,
        Shown::ErrorToast => want.error,
    };
    if !kind_ok {
        let want_kind = if want.error { "an error toast" } else if want.panel { "the quick-access panel" } else { "a toast" };
        out.push(format!("{case}: shown as a {}, not {want_kind}", told.shown.kind()));
    }
    if told.title != want.title {
        out.push(format!("{case}: the title is {:?}, not {:?}", told.title, want.title));
    }
    if told.subtitle != want.subtitle {
        out.push(format!("{case}: the subtitle is {:?}, not {:?}", told.subtitle, want.subtitle));
    }
    out
}

/// Poll `f` every 25 ms until it holds or `limit` passes; how long it took.
fn wait_for(limit: Duration, mut f: impl FnMut() -> bool) -> Option<Duration> {
    let t = Instant::now();
    loop {
        if f() {
            return Some(t.elapsed());
        }
        if t.elapsed() > limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// The first notice noted after the first `seen`, waiting up to `limit`.
fn next_told(seen: usize, limit: Duration) -> Option<Told> {
    let mut found = None;
    wait_for(limit, || {
        found = told().into_iter().nth(seen);
        found.is_some()
    });
    found
}

/// The panels up, as the app's state and the window layer count them.
fn panel_count(proxy: &Proxy) -> Option<(usize, usize)> {
    let (tx, rx) = mpsc::channel();
    proxy.send(AppEvent::QuickAccess(QuickEvent::Count(tx)));
    rx.recv_timeout(Duration::from_secs(2)).ok()
}

/// Check that the notice `told` is on screen (a window of this app's at the
/// toast level, which a quick-access panel is too, that was not in
/// `before`: a hidden panel or toast is not listed), take shot `shot` of it,
/// and take it down: the panel is closed, a toast waited out (gone in 5 s)
/// unless `last`, so it is not in the next case's pictures.
fn on_screen(proxy: &Proxy, case: &str, told: &Told, before: &HashSet<u32>, shot: &str, last: bool) -> Vec<String> {
    let mut failures = Vec::new();
    // Let it fade in and draw.
    std::thread::sleep(Duration::from_millis(500));
    let new: Vec<u32> = smoke_shots::toast_ids().difference(before).copied().collect();
    say(format!("{case}: new {} windows on screen {new:?} (want one)", told.shown.kind()));
    if new.is_empty() {
        failures.push(format!("{case}: no {} on screen", told.shown.kind()));
    }
    smoke_shots::shoot_notices(shot, &new);
    match told.shown {
        Shown::Panel(generation) => {
            say(format!("{case}: quick-access panels (state, on screen) {:?}, panel {generation}", panel_count(proxy)));
            proxy.send(AppEvent::QuickAccess(QuickEvent::Choice { generation, choice: bugle_platform::PanelChoice::Close }));
            let gone = || !new.iter().any(|id| smoke_shots::toast_ids().contains(id));
            if wait_for(SHOW_TIMEOUT, gone).is_none() {
                failures.push(format!("{case}: the panel did not close (panels {:?})", panel_count(proxy)));
            }
        }
        Shown::Toast | Shown::ErrorToast if !last => {
            let t = Instant::now();
            while new.iter().any(|id| smoke_shots::toast_ids().contains(id)) && t.elapsed() < Duration::from_secs(7) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        Shown::Toast | Shown::ErrorToast => {}
    }
    failures
}

/// Run the step. `Err` carries its failures (each also printed as a detail
/// line above it); a skip is `Ok`. Whatever happens, the recordings are
/// stopped (if still running) and removed.
pub fn smoke(engine: &Engine, proxy: &Proxy) -> Result<(), String> {
    let dir = std::env::temp_dir();
    let outs = [dir.join("bugle-smoke-reap-saved.mp4"), dir.join("bugle-smoke-reap-stopped-early.mp4"), dir.join("bugle-smoke-reap-failed.gif")];
    NOTING.store(true, Ordering::SeqCst);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(engine, proxy, &outs)));
    NOTING.store(false, Ordering::SeqCst);
    cleanup(engine, &outs);
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(failures)) => {
            for f in &failures {
                say(format!("FAIL detail: {f}"));
            }
            Err(failures.join("; "))
        }
        Err(_) => Err("the step panicked".into()),
    }
}

/// Stop a recording of ours left running, let a reap finish, and remove the
/// files and their history entries.
fn cleanup(engine: &Engine, outs: &[PathBuf]) {
    let ours = |p: Option<&str>| outs.iter().any(|o| o.to_str() == p);
    engine.wait_for_recording_save();
    let st = engine.record_status();
    if st.state != RecordingState::Idle && ours(st.output.as_deref()) {
        if let Err(e) = engine.record_stop() {
            say(format!("stopping the recording left running failed: {e:#}"));
        }
    }
    // The app's reaper may have taken the slot meanwhile.
    engine.wait_for_recording_save();
    if std::env::var_os("BUGLE_SMOKE_KEEP").is_some() {
        say(format!("kept {outs:?}"));
        return;
    }
    let all = engine.history.all().unwrap_or_default();
    for out in outs {
        for m in all.iter().filter(|m| &m.path == out) {
            let _ = engine.history.delete(&m.id, true);
        }
        let _ = std::fs::remove_file(out);
        for l in meter_smoke::leftovers_of(out) {
            let _ = std::fs::remove_file(out.with_file_name(l));
        }
        let left = meter_smoke::leftovers_of(out);
        if out.exists() || !left.is_empty() {
            say(format!("could not remove {} or what was written next to it: {left:?}", out.display()));
        }
    }
    say("removed the recordings and the files written next to them");
}

/// A recording of a small corner of the main display into `out`.
fn request(format: RecordingFormat, max_seconds: f64, out: &Path) -> Result<RecordRequest, String> {
    let display = bugle_platform::main_display().map_err(|e| format!("no display: {e:#}"))?;
    Ok(RecordRequest {
        target: CaptureTarget::Area { rect: Rect::new(display.frame.x, display.frame.y, 320.0, 200.0) },
        format,
        fps: None,
        microphone: false,
        system_audio: false,
        mix_audio: false,
        mix: Default::default(),
        max_seconds: Some(max_seconds),
        highlight_clicks: false,
        cursor_events: false,
        // Makes `backend = "auto"` pick the stream recorder for a video.
        hide_cursor: format != RecordingFormat::Gif,
        output: Some(out.display().to_string()),
        label: None,
    })
}

/// Wait until no recording runs or saves (the previous case's reap done).
fn settle(engine: &Engine) -> Result<(), String> {
    let idle = || engine.record_status().state == RecordingState::Idle && !engine.recording_saving();
    match wait_for(SHOW_TIMEOUT, idle) {
        Some(_) => Ok(()),
        None => Err(format!("a recording is still running or saving ({:?})", engine.record_status().state)),
    }
}

/// The history entry of the recording saved as `out`.
fn saved(engine: &Engine, out: &Path) -> Option<bugle_core::MediaItem> {
    engine.history.all().unwrap_or_default().into_iter().find(|m| m.path == out)
}

fn run(engine: &Engine, proxy: &Proxy, outs: &[PathBuf; 3]) -> Result<(), Vec<String>> {
    let skip = |why: &str| {
        say(format!("skipped ({why})"));
        Ok(())
    };
    if !bugle_platform::screen_access_preflight() {
        return skip("Screen Recording access is not granted");
    }
    if engine.config.sync.applies_to(MediaKind::Video) || engine.config.sync.applies_to(MediaKind::Gif) {
        return skip("[sync] would copy, move or upload the recordings");
    }
    if engine.record_status().state != RecordingState::Idle || engine.recording_saving() {
        return skip("a recording is already running or saving");
    }
    let stream = if !bugle_platform::sck_record_available() {
        Err("the ScreenCaptureKit recorder needs macOS 14")
    } else if engine.config.recordings.backend == bugle_core::config::RecordingBackend::SystemRecorder {
        Err("recordings.backend = \"system\"")
    } else {
        Ok(())
    };
    let quick = engine.config.quick_access.enabled;
    let mut failures = Vec::new();
    let mut case = |name: &str, f: &mut dyn FnMut() -> Result<Vec<String>, String>| {
        if let Err(e) = settle(engine) {
            failures.push(format!("{name}: before it: {e}"));
            return;
        }
        match f() {
            Ok(v) if v.is_empty() => say(format!("{name}: ok")),
            Ok(v) => failures.extend(v),
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    };
    match stream {
        Ok(()) => {
            case("saved", &mut || saved_case(engine, proxy, quick, &outs[0]));
            case("stopped early", &mut || stopped_early_case(engine, proxy, quick, &outs[1]));
        }
        Err(why) => say(format!("the saved and stopped-early cases skipped ({why})")),
    }
    case("failed", &mut || failed_case(engine, proxy, &outs[2]));
    if failures.is_empty() {
        say("ok");
        Ok(())
    } else {
        Err(failures)
    }
}

/// Case 1: this app's own recording stops by itself; *Recording saved*.
fn saved_case(engine: &Engine, proxy: &Proxy, quick: bool, out: &Path) -> Result<Vec<String>, String> {
    const CASE: &str = "saved";
    let _ = std::fs::remove_file(out);
    let seen = told().len();
    let status = engine.record_start(&request(RecordingFormat::Mp4, SAVED_AFTER_S, out)?).map_err(|e| format!("could not start the recording: {e:#}"))?;
    let t0 = Instant::now();
    // What the worker sends once *Record Video* started a recording: the app
    // takes it as its own, then shows the *Recording video* toast.
    let Some(own) = recording_view::OwnRecording::of(&status) else {
        return Err(format!("the start returned no recording ({status:?})"));
    };
    let toasts = smoke_shots::toast_ids();
    proxy.send(AppEvent::RecordStarted(own));
    proxy.send(AppEvent::Done(
        Action::RecordVideo,
        Ok(Some(Notice {
            title: "Recording video".into(),
            subtitle: status.output.as_deref().map(|p| crate::file_name(Path::new(p))).unwrap_or_default(),
            thumb: None,
            open: None,
        })),
    ));
    // Its toast is not the notice looked for.
    wait_for(Duration::from_secs(2), || !smoke_shots::toast_ids().is_subset(&toasts));
    let before = smoke_shots::toast_ids();
    let Some(told) = next_told(seen, Duration::from_secs_f64(SAVED_AFTER_S) + SHOW_TIMEOUT) else {
        return Err(format!("no notice within {:.1}s of the start (record state {:?})", t0.elapsed().as_secs_f64(), engine.record_status().state));
    };
    say(format!("{CASE}: {} {:?} / {:?} {:.2}s after the start", told.shown.kind(), told.title, told.subtitle, t0.elapsed().as_secs_f64()));
    let Some(m) = saved(engine, out) else {
        return Err(format!("no history entry for {}", out.display()));
    };
    let seconds = m.duration_seconds.unwrap_or(0.0);
    let mut failures = mismatches(CASE, &told, &want_saved(quick, seconds, &crate::file_name(out)));
    if m.failure.is_some() {
        failures.push(format!("{CASE}: the recording has a failure: {:?}", m.failure));
    }
    failures.extend(on_screen(proxy, CASE, &told, &before, "reap-saved", false));
    Ok(failures)
}

/// Case 2: a recording's capture fails; *Recording stopped early*.
fn stopped_early_case(engine: &Engine, proxy: &Proxy, quick: bool, out: &Path) -> Result<Vec<String>, String> {
    const CASE: &str = "stopped early";
    let _ = std::fs::remove_file(out);
    let seen = told().len();
    let toasts = smoke_shots::toast_ids();
    engine.record_start(&request(RecordingFormat::Mp4, FAIL_BY_S, out)?).map_err(|e| format!("could not start the recording: {e:#}"))?;
    let t0 = Instant::now();
    // Some frames first, so there is something to keep.
    std::thread::sleep(FAIL_AFTER);
    if wait_for(SHOW_TIMEOUT, || engine.record_status().frames > 0).is_none() {
        return Err("the recording captured no frame".into());
    }
    engine.fail_recording_capture(FAILURE).map_err(|e| format!("could not make the capture fail: {e:#}"))?;
    let Some(told) = next_told(seen, SHOW_TIMEOUT) else {
        return Err(format!("no notice within {:.1}s of the capture failure (record state {:?})", SHOW_TIMEOUT.as_secs_f64(), engine.record_status().state));
    };
    say(format!("{CASE}: {} {:?} / {:?} {:.2}s after the start", told.shown.kind(), told.title, told.subtitle, t0.elapsed().as_secs_f64()));
    let Some(m) = saved(engine, out) else {
        return Err(format!("no history entry for {}", out.display()));
    };
    let failure = format!("the capture stream stopped: {FAILURE}");
    let mut failures = mismatches(CASE, &told, &want_stopped_early(quick, FAILURE, &crate::file_name(out)));
    if m.failure.as_deref() != Some(failure.as_str()) {
        failures.push(format!("{CASE}: the recording's failure is {:?}, not {failure:?}", m.failure));
    }
    match bugle_platform::video_info(out) {
        Ok(i) => say(format!("{CASE}: kept {} {}×{} {:.1}s", out.display(), i.width, i.height, i.duration)),
        Err(e) => failures.push(format!("{CASE}: what was captured is not a readable movie: {e:#}")),
    }
    failures.extend(on_screen(proxy, CASE, &told, &toasts, "reap-stopped-early", false));
    Ok(failures)
}

/// Case 3: a reap that cannot finalise; *Recording failed…*.
fn failed_case(engine: &Engine, proxy: &Proxy, out: &Path) -> Result<Vec<String>, String> {
    const CASE: &str = "failed";
    const ERROR: &str = "no frames were captured";
    let _ = std::fs::remove_file(out);
    let seen = told().len();
    let toasts = smoke_shots::toast_ids();
    engine.record_start(&request(RecordingFormat::Gif, 0.0, out)?).map_err(|e| format!("could not start the recording: {e:#}"))?;
    let t0 = Instant::now();
    let Some(told) = next_told(seen, SHOW_TIMEOUT) else {
        return Err(format!("no notice within {:.1}s of the start (record state {:?})", t0.elapsed().as_secs_f64(), engine.record_status().state));
    };
    say(format!("{CASE}: {} {:?} / {:?} {:.2}s after the start", told.shown.kind(), told.title, told.subtitle, t0.elapsed().as_secs_f64()));
    let mut failures = mismatches(CASE, &told, &want_failed(ERROR));
    // The Agent API caller that asked for it gets the same error.
    match engine.record_stop() {
        Ok(m) => failures.push(format!("{CASE}: record_stop returned {} instead of the reap's error", m.path.display())),
        Err(e) if format!("{e:#}") == ERROR => {}
        Err(e) => failures.push(format!("{CASE}: record_stop failed with {:?}, not {ERROR:?}", format!("{e:#}"))),
    }
    if saved(engine, out).is_some() || out.exists() {
        failures.push(format!("{CASE}: {} was saved", out.display()));
    }
    failures.extend(on_screen(proxy, CASE, &told, &toasts, "reap-failed", true));
    Ok(failures)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording_view::Reaped;

    fn told(shown: Shown, title: &str, subtitle: &str) -> Told {
        Told { shown, title: title.into(), subtitle: subtitle.into() }
    }

    #[test]
    fn nothing_is_noted_outside_the_step() {
        assert!(!NOTING.load(Ordering::SeqCst));
        note_told(Shown::Toast, "Recording saved (1s)", "a.mp4");
        assert!(super::told().is_empty());
    }

    #[test]
    fn a_saved_recording_is_told_on_the_panel_or_a_toast() {
        let want = want_saved(true, 3.46, "a.mp4");
        assert_eq!((want.title.as_str(), want.subtitle.as_str()), ("Recording saved (3s)", "a.mp4"));
        assert!(mismatches("c", &told(Shown::Panel(1), "Recording saved (3s)", "a.mp4"), &want).is_empty());
        let e = mismatches("c", &told(Shown::Toast, "Recording saved (3s)", "a.mp4"), &want);
        assert_eq!(e, vec!["c: shown as a toast, not the quick-access panel".to_string()]);
        let want = want_saved(false, 3.5, "a.mp4");
        assert_eq!(want.title, "Recording saved (4s)");
        assert!(mismatches("c", &told(Shown::Toast, "Recording saved (4s)", "a.mp4"), &want).is_empty());
        assert_eq!(mismatches("c", &told(Shown::ErrorToast, "Recording saved (4s)", "a.mp4"), &want).len(), 1);
    }

    #[test]
    fn the_stopped_early_notice_says_what_the_app_says() {
        let mut m = bugle_core::MediaItem::new(MediaKind::Video, Path::new("/tmp/b.mp4"));
        m.failure = Some(format!("the capture stream stopped: {FAILURE}"));
        let Reaped::StoppedEarly { title, subtitle } = recording_view::reaped(&m, false) else { panic!("not stopped early") };
        let want = want_stopped_early(true, FAILURE, "b.mp4");
        assert_eq!((want.title.as_str(), want.subtitle.as_str()), (title.as_str(), subtitle.as_str()));
        assert!(mismatches("c", &told(Shown::Panel(2), &title, &subtitle), &want).is_empty());
        let e = mismatches("c", &told(Shown::Panel(2), &title, "Saved b.mp4"), &want);
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].starts_with("c: the subtitle is \"Saved b.mp4\""), "{e:?}");
    }

    #[test]
    fn a_failed_reap_is_an_error_toast() {
        let want = want_failed("no frames were captured");
        assert_eq!((want.title.as_str(), want.subtitle.as_str()), ("Bugle", "Recording failed: no frames were captured"));
        assert!(mismatches("c", &told(Shown::ErrorToast, "Bugle", "Recording failed: no frames were captured"), &want).is_empty());
        let e = mismatches("c", &told(Shown::Toast, "Recording", "Recording failed"), &want);
        assert_eq!(e.len(), 3, "{e:?}");
        assert_eq!(e[0], "c: shown as a toast, not an error toast");
    }
}
