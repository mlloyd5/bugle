//! `--smoke-test` step for the *Saving…* states: what the status item and
//! the recording entries show while this app's engine saves a recording
//! that stopped by itself, and that they clear once it is saved.
//!
//! A short recording with a `max_seconds` (as an Agent API request makes)
//! is started behind the app's back; it stops by itself, and the app reaps
//! it on its housekeeping tick. A save takes milliseconds, so the step holds
//! it open once the file is written ([`Engine::hold_recording_save`], used
//! nowhere else). While held, the status item must read *Saving…* and the
//! open menu a disabled *Saving the previous recording…* entry with the
//! Record entries enabled; then *Record Video* is chosen, which waits for
//! the save, and the entry must read *Saving, then the new recording…*,
//! with the three Record entries disabled. Once the hold is released the
//! waiting Record opens its selection (a pick session with the window
//! picker on, which the step cancels; a plain selection without, which the
//! smoke test's main loop cancels), and the status item and menu must be
//! back to idle: no title in the button's own font, *Stop Recording*
//! disabled, Record enabled. With screenshots on ([`smoke_shots`]), a
//! picture of each state.
//!
//! The recording (the stream recorder, which stops at `max_seconds` to the
//! frame) covers a small corner of the main display, without audio or the
//! pointer, goes to the temporary folder and is deleted (file, its
//! pointer-event track and history entry) afterwards unless
//! `BUGLE_SMOKE_KEEP` is set. The step is skipped when `[sync]` would copy
//! or upload a video, and where the stream recorder is unavailable or not
//! used.

use crate::recording_view::{Saving, SAVING_TITLE, STOP_LABEL};
use crate::{meter_smoke, picker, smoke_shots, AppEvent, Proxy, UiRequest};
use anyhow::{bail, Context, Result};
use bugle_core::{CaptureTarget, MediaKind, RecordRequest, RecordingFormat, RecordingState, Rect};
use bugle_engine::Engine;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};
use tray_icon::menu::MenuId;

/// The recording's own `max_seconds`: it stops by itself after this.
const RECORD_FOR_S: f64 = 1.5;
/// How long the app may take to show a state the step waits for (the reap
/// comes on the housekeeping tick, about once a second).
const SHOW_TIMEOUT: Duration = Duration::from_secs(6);

/// The Record entries, as the menu labels them.
const RECORD_LABELS: [&str; 3] = ["Record Video", "Record GIF", "Record Window"];

/// What the app last showed, written on the main thread whenever the
/// recording UI changes: the [`Saving`] state (0 no, 1 previous, 2 a
/// Record waits) and whether the Record entries are enabled.
static SHOWN_SAVING: AtomicU8 = AtomicU8::new(0);
static SHOWN_RECORD_ENABLED: AtomicBool = AtomicBool::new(true);

/// Main thread: note what the recording UI shows now.
pub fn note_shown(saving: Saving, record_enabled: bool) {
    let n = match saving {
        Saving::No => 0,
        Saving::Previous => 1,
        Saving::RecordWaits => 2,
    };
    SHOWN_SAVING.store(n, Ordering::SeqCst);
    SHOWN_RECORD_ENABLED.store(record_enabled, Ordering::SeqCst);
}

fn shown() -> (u8, bool) {
    (SHOWN_SAVING.load(Ordering::SeqCst), SHOWN_RECORD_ENABLED.load(Ordering::SeqCst))
}

fn say(msg: impl AsRef<str>) {
    eprintln!("smoke test: saving: {}", msg.as_ref());
}

fn recording_path() -> std::path::PathBuf {
    std::env::temp_dir().join("bugle-smoke-saving.mp4")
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

/// Open the status menu through the main thread and read it once
/// ([`meter_smoke::ask_probe`]), with shot `shot` of it open; opened again
/// once if something closed it before it was read. `what` names the step in
/// the log. The probe's `sample`.
pub(crate) fn read_open_menu(proxy: &Proxy, shot: &'static str, what: &str) -> Result<serde_json::Value> {
    let mut json = String::new();
    for attempt in 1..=2 {
        let s = smoke_shots::shoot_open_menu_soon(shot);
        let report = meter_smoke::ask_probe(proxy).recv_timeout(Duration::from_secs(6));
        if let Some(s) = s {
            let _ = s.join();
        }
        json = match report {
            Ok(Ok(json)) => json,
            Ok(Err(e)) => bail!("status menu probe: {e}"),
            Err(_) => bail!("no report from the status menu probe"),
        };
        match meter_smoke::closed_early(&json) {
            Some(after) if attempt == 1 => eprintln!(
                "smoke test: {what}: the status menu was closed from outside after {after:.2}s, before it was read; opening it again"
            ),
            _ => break,
        }
    }
    let v: serde_json::Value = serde_json::from_str(&json).context("status menu probe report")?;
    if v["opened"] != serde_json::Value::Bool(true) {
        bail!("the status menu did not open");
    }
    if v["sample"].is_null() {
        bail!("the status menu closed before it was read, twice");
    }
    Ok(v["sample"].clone())
}

/// The open menu's entry `label`: whether it is there and enabled.
fn entry(sample: &serde_json::Value, label: &str) -> Option<bool> {
    let items = sample["items"].as_array()?;
    let at = items.iter().position(|i| i.as_str() == Some(label))?;
    sample["enabled"][at].as_bool()
}

/// What one state of the menu should read: the status item title, the Stop
/// entry (label, enabled), whether the Record entries are enabled and
/// whether the title's digits are monospaced.
struct Want<'a> {
    title: &'a str,
    stop: &'a str,
    stop_enabled: bool,
    record_enabled: bool,
    monospaced: bool,
}

/// Check `sample` against `want`, logging what it read as `state`; each
/// mismatch is pushed onto `failures`.
fn check(state: &str, sample: &serde_json::Value, want: &Want, failures: &mut Vec<String>) {
    let title = sample["title"].as_str().unwrap_or("");
    let stop = entry(sample, want.stop);
    let records: Vec<Option<bool>> = RECORD_LABELS.iter().map(|l| entry(sample, l)).collect();
    let mono = sample["digits_monospaced"].as_bool();
    say(format!(
        "{state}: status item title {title:?} (want {:?}), entry {:?} enabled {stop:?} (want Some({})), Record entries enabled {records:?} (want all Some({})), monospaced digits {mono:?} (want Some({}))",
        want.title, want.stop, want.stop_enabled, want.record_enabled, want.monospaced
    ));
    if title != want.title {
        failures.push(format!("{state}: the status item title is {title:?}, not {:?}", want.title));
    }
    if stop != Some(want.stop_enabled) {
        failures.push(format!("{state}: the open menu has {:?} as {stop:?}, not enabled = {}", want.stop, want.stop_enabled));
    }
    if records.iter().any(|r| *r != Some(want.record_enabled)) {
        failures.push(format!("{state}: the Record entries read {records:?}, not all enabled = {}", want.record_enabled));
    }
    if mono != Some(want.monospaced) {
        failures.push(format!("{state}: the status item title's digits monospaced {mono:?}, not {}", want.monospaced));
    }
}

/// Run the step. `Err` carries its failures (each also printed as a detail
/// line above it); a skip is `Ok`. Whatever happens, the hold is released,
/// and the recording stopped (if still running) and removed.
pub fn smoke(engine: &Engine, proxy: &Proxy) -> Result<(), String> {
    let out = recording_path();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(engine, proxy, &out)));
    cleanup(engine, proxy, &out);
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

fn cleanup(engine: &Engine, proxy: &Proxy, out: &Path) {
    // A Record the step left waiting (it failed or panicked midway) opens
    // its selection once the save is over: close it, so it does not stay
    // up until the app quits.
    let overlay = || bugle_platform::window_pick_active() || bugle_platform::select_rect_active();
    let record_pending = shown().0 == 2;
    if overlay() || (record_pending && wait_for(SHOW_TIMEOUT, overlay).is_some()) {
        proxy.send(AppEvent::Ui(UiRequest::PickControl(picker::Control::Cancel)));
        if wait_for(SHOW_TIMEOUT, || !overlay()).is_none() {
            say("a selection the step left open did not close");
        }
    }
    // A reap still running (the step failed midway) finishes once the hold
    // is gone (dropped with `run`); let it, so its history entry is there.
    engine.wait_for_recording_save();
    if engine.record_status().state != RecordingState::Idle && engine.record_status().output.as_deref() == out.to_str() {
        if let Err(e) = engine.record_stop() {
            say(format!("stopping the recording left running failed: {e:#}"));
        }
    }
    // The app's reaper may have taken the slot between the wait and the
    // check above: let it finish writing before the sweep.
    engine.wait_for_recording_save();
    if std::env::var_os("BUGLE_SMOKE_KEEP").is_some() {
        say(format!("kept {}", out.display()));
        return;
    }
    // With its pointer-event track (`hide_cursor` records one).
    for m in engine.history.all().unwrap_or_default().into_iter().filter(|m| m.path == out) {
        let _ = engine.history.delete(&m.id, true);
    }
    let _ = std::fs::remove_file(out);
    for l in meter_smoke::leftovers_of(out) {
        let _ = std::fs::remove_file(out.with_file_name(l));
    }
    let left = meter_smoke::leftovers_of(out);
    if out.exists() || !left.is_empty() {
        say(format!("could not remove {} or what was written next to it: {left:?}", out.display()));
    } else {
        say(format!("removed {} and the files written next to it", out.display()));
    }
}

/// The step's recording to `out`, or why it cannot be made here.
fn request(engine: &Engine, out: &Path) -> Result<RecordRequest, String> {
    let no = |why: &str| Err(why.to_string());
    // The stream recorder stops at `max_seconds` to the frame; the system
    // recorder's `-V` takes whole seconds and is not counted on here.
    if !bugle_platform::sck_record_available() {
        return no("the ScreenCaptureKit recorder needs macOS 14");
    }
    if engine.config.recordings.backend == bugle_core::config::RecordingBackend::SystemRecorder {
        return no("recordings.backend = \"system\"");
    }
    if !bugle_platform::screen_access_preflight() {
        return no("Screen Recording access is not granted");
    }
    if engine.config.sync.applies_to(MediaKind::Video) {
        return no("[sync] would copy, move or upload the recording");
    }
    if engine.record_status().state != RecordingState::Idle || engine.recording_saving() {
        return no("a recording is already running or saving");
    }
    let display = bugle_platform::main_display().map_err(|e| format!("no display: {e:#}"))?;
    let _ = std::fs::remove_file(out);
    Ok(RecordRequest {
        target: CaptureTarget::Area { rect: Rect::new(display.frame.x, display.frame.y, 320.0, 200.0) },
        format: RecordingFormat::Mp4,
        fps: None,
        microphone: false,
        system_audio: false,
        mix_audio: false,
        mix: Default::default(),
        max_seconds: Some(RECORD_FOR_S),
        highlight_clicks: false,
        cursor_events: false,
        // Makes `backend = "auto"` pick the stream recorder.
        hide_cursor: true,
        output: Some(out.display().to_string()),
        label: None,
    })
}

/// Where [`quit_while_saving`] is, for [`on_exit`]: 0 it did not run, 1 Quit
/// was sent while the save is held, 2 the save was let go.
static QUIT_STEP: AtomicU8 = AtomicU8::new(0);

fn quit_recording_path() -> std::path::PathBuf {
    std::env::temp_dir().join("bugle-smoke-quit.mp4")
}

/// The end of the smoke test: quit while a recording is being saved. The app
/// must wait for the file, then quit by itself; [`on_exit`] checks both.
/// `Ok(false)` when the step was skipped and the app is still to be quit.
pub fn quit_while_saving(engine: &Engine, proxy: &Proxy) -> Result<bool, String> {
    let req = match request(engine, &quit_recording_path()) {
        Ok(r) => r,
        Err(why) => {
            eprintln!("smoke test: quit while saving: skipped ({why})");
            return Ok(false);
        }
    };
    let hold = engine.hold_recording_save();
    engine.record_start(&req).map_err(|e| format!("could not start the recording: {e:#}"))?;
    if wait_for(Duration::from_secs_f64(RECORD_FOR_S) + SHOW_TIMEOUT, || engine.recording_saving()).is_none() {
        return Err("the app did not start to save the recording".into());
    }
    QUIT_STEP.store(1, Ordering::SeqCst);
    proxy.send(AppEvent::Quit);
    std::thread::sleep(Duration::from_millis(1500));
    // Still here: a Quit that does not wait has ended the process by now.
    QUIT_STEP.store(2, Ordering::SeqCst);
    drop(hold);
    Ok(true)
}

/// Main thread, as the event loop ends: what [`quit_while_saving`] left
/// must be a finished recording, and Quit must have waited for it.
pub fn on_exit(engine: &Engine) -> Result<(), String> {
    let step = QUIT_STEP.swap(0, Ordering::SeqCst);
    if step == 0 {
        return Ok(());
    }
    let out = quit_recording_path();
    let item = engine.history.all().unwrap_or_default().into_iter().find(|m| m.path == out);
    let saved = item.as_ref().map(|m| bugle_platform::video_info(&m.path).map(|i| i.duration).map_err(|e| format!("{e:#}")));
    eprintln!("smoke test: quit while saving: waited for the save: {} (want true), saved recording {saved:?} (want Some(Ok(seconds)))", step == 2);
    if let Some(m) = item {
        let _ = engine.history.delete(&m.id, true);
    }
    for l in meter_smoke::leftovers_of(&out) {
        let _ = std::fs::remove_file(out.with_file_name(l));
    }
    let _ = std::fs::remove_file(&out);
    match (step, saved) {
        (2, Some(Ok(_))) => Ok(()),
        (2, _) => Err("the recording was not saved when the app quit".into()),
        _ => Err("the app quit without waiting for the save".into()),
    }
}

fn run(engine: &Engine, proxy: &Proxy, out: &Path) -> Result<(), Vec<String>> {
    let skip = |why: &str| {
        say(format!("skipped ({why})"));
        Ok(())
    };
    let req = match request(engine, out) {
        Ok(r) => r,
        Err(why) => return skip(&why),
    };
    let mut failures = Vec::new();
    // Before the start, so the reap cannot slip through first.
    let hold = engine.hold_recording_save();
    if let Err(e) = engine.record_start(&req) {
        return Err(vec![format!("could not start the recording: {e:#}")]);
    }
    let t0 = Instant::now();

    // It stops by itself; the app reaps it and shows the save.
    let Some(after) = wait_for(Duration::from_secs_f64(RECORD_FOR_S) + SHOW_TIMEOUT, || {
        engine.recording_saving() && shown() == (1, true)
    }) else {
        return Err(vec![format!(
            "the app did not show the save of a recording that stopped by itself within {:.1}s (record state {:?}, saving {}, shown {:?})",
            t0.elapsed().as_secs_f64(),
            engine.record_status().state,
            engine.recording_saving(),
            shown()
        )]);
    };
    say(format!("the app showed Saving… {:.2}s after the recording started ({:.2}s of waiting)", t0.elapsed().as_secs_f64(), after.as_secs_f64()));
    if smoke_shots::enabled() {
        // The title was set just now; let the menu bar draw it.
        std::thread::sleep(Duration::from_millis(400));
        smoke_shots::shoot("saving-title");
    }
    let label = |s: Saving| crate::recording_view::RecordingView { title: None, own: false, other: None, saving: s }.saving_label().unwrap_or_default();
    match read_open_menu(proxy, "saving-menu", "saving") {
        Ok(s) => check(
            "while saving",
            &s,
            &Want { title: SAVING_TITLE, stop: label(Saving::Previous), stop_enabled: false, record_enabled: true, monospaced: true },
            &mut failures,
        ),
        Err(e) => failures.push(format!("while saving: {e:#}")),
    }

    // A Record from the menu now waits for the save.
    proxy.send(AppEvent::Menu(MenuId("record".into())));
    match wait_for(SHOW_TIMEOUT, || shown() == (2, false)) {
        Some(after) => say(format!("Record Video waits for the save: shown after {:.2}s", after.as_secs_f64())),
        None => failures.push(format!("after Record Video the app did not show a Record waiting for the save (shown {:?})", shown())),
    }
    match read_open_menu(proxy, "saving-record-waits-menu", "saving") {
        Ok(s) => check(
            "Record waiting",
            &s,
            &Want { title: SAVING_TITLE, stop: label(Saving::RecordWaits), stop_enabled: false, record_enabled: false, monospaced: true },
            &mut failures,
        ),
        Err(e) => failures.push(format!("Record waiting: {e:#}")),
    }
    let still_saving = engine.recording_saving();
    if !still_saving {
        failures.push("the save ended while the step held it".into());
    }

    // Saved: the waiting Record goes on to its selection. With the window
    // picker that is a pick session, which stays open until the step
    // cancels it; without, a plain selection, which the smoke test's main
    // loop cancels on its next turn (too soon to be caught by a poll), so
    // there the sign is that the Record ended without starting a recording.
    drop(hold);
    let picker_on = engine.config.screenshots.window_picker;
    let overlay = || bugle_platform::window_pick_active() || bugle_platform::select_rect_active();
    let saved = wait_for(SHOW_TIMEOUT, || !engine.recording_saving());
    if saved.is_none() {
        failures.push("the save did not finish once released".into());
    }
    if picker_on {
        let opened = wait_for(SHOW_TIMEOUT, overlay);
        say(format!(
            "hold released: saved after {saved:?} (want some), the waiting Record opened its pick session after {opened:?} (want some)"
        ));
        if opened.is_none() {
            failures.push("the waiting Record did not open its pick session once the save finished".into());
        }
        proxy.send(AppEvent::Ui(UiRequest::PickControl(picker::Control::Cancel)));
        if wait_for(SHOW_TIMEOUT, || !overlay()).is_none() {
            failures.push("the pick session did not close when cancelled".into());
        }
    } else {
        say(format!(
            "hold released: saved after {saved:?} (want some); window picker off, so the waiting Record's selection is cancelled by the smoke test's main loop"
        ));
    }
    match wait_for(SHOW_TIMEOUT, || shown() == (0, true)) {
        Some(after) => say(format!("cleared: the app showed no save and Record enabled after {:.2}s", after.as_secs_f64())),
        None => failures.push(format!("after the save and the cancelled Record the app still shows {:?}", shown())),
    }
    if engine.record_status().state != RecordingState::Idle {
        failures.push("the cancelled Record started a recording".into());
    }
    if smoke_shots::enabled() {
        std::thread::sleep(Duration::from_millis(400));
        smoke_shots::shoot("saving-cleared");
    }
    match read_open_menu(proxy, "saving-cleared-menu", "saving") {
        Ok(s) => check(
            "after the save",
            &s,
            &Want { title: "", stop: STOP_LABEL, stop_enabled: false, record_enabled: true, monospaced: false },
            &mut failures,
        ),
        Err(e) => failures.push(format!("after the save: {e:#}")),
    }

    // The reaped recording is a real file.
    match engine.history.all().unwrap_or_default().into_iter().find(|m| m.path == out) {
        Some(m) => match bugle_platform::video_info(&m.path) {
            Ok(i) => say(format!("saved {} {}×{} {:.1}s", out.display(), i.width, i.height, i.duration)),
            Err(e) => failures.push(format!("the saved recording is not a readable movie: {e:#}")),
        },
        None => failures.push(format!("no history entry for the saved recording {}", out.display())),
    }
    if failures.is_empty() {
        say("ok");
        Ok(())
    } else {
        Err(failures)
    }
}
