//! What the status item and the recording entries show: this app's own
//! recording, or failing that one another Bugle process on this Mac is
//! making (`bugle record`, `bugle serve`, `bugle mcp`), read from the
//! engine's recording-state files (`bugle_engine::record::marker`), and
//! the save of a recording this app's engine finalises after it stopped by
//! itself, which a new recording from the menu waits for, and what the
//! user is told once that save is over ([`reaped`]).

use crate::Action;
use bugle_core::{RecordingState, RecordingStatus};
use bugle_engine::record::marker::LiveRecording;
use chrono::{DateTime, Utc};

/// The label of the *Stop Recording* entry while nothing else is recording.
pub const STOP_LABEL: &str = "Stop Recording";

/// The status item's title while this app's engine saves a recording.
pub const SAVING_TITLE: &str = "Saving…";

/// Whether this app's engine is saving a recording, stopped by the user or
/// by itself (it is out of the slot, so its status reads idle until the file
/// is written).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Saving {
    #[default]
    No,
    /// Saving, and nothing waits for it.
    Previous,
    /// Saving, and a Record from the menu or a hotkey waits for the save
    /// before it opens the picker and starts.
    RecordWaits,
}

impl Saving {
    /// From the engine's `recording_saving` (a reap) and `recording_finishing`
    /// (any stopped recording), and whether a Record action is with the
    /// worker (its `Done` not handled yet). A Record waits for a reap only,
    /// and one that is no longer waiting (the save is over; the picker is
    /// up) is not shown. One chosen while the app's own Stop still saves is
    /// kept back by the app ([`waits_for_stop`]) and shows as waiting too.
    pub fn of(reaping: bool, finishing: bool, record_running: bool) -> Saving {
        match (reaping, finishing, record_running) {
            (true, _, true) => Saving::RecordWaits,
            (true, _, false) | (false, true, _) => Saving::Previous,
            (false, false, _) => Saving::No,
        }
    }
}

/// One state of the recording UI; the app redraws only when it changes.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingView {
    /// The status item's title (`● m:ss`, plus the level meter for this
    /// app's own recording, or [`SAVING_TITLE`]); `None` shows the icon
    /// alone.
    pub title: Option<String>,
    /// This app's engine is recording: Stop works, Record turns into Stop.
    pub own: bool,
    /// Another process is recording (and this app is not): its pid.
    pub other: Option<u32>,
    /// This app's engine is saving a recording (and not recording).
    pub saving: Saving,
}

impl RecordingView {
    /// The *Stop Recording* entry: its label, and whether it is enabled. A
    /// recording of another process cannot be stopped from here (`bugle
    /// serve` and `bugle mcp` would quit on a signal), so the entry says
    /// where it runs instead of offering a Stop that does nothing; a save
    /// in progress says so the same way.
    pub fn stop_item(&self) -> (String, bool) {
        if let Some(label) = self.saving_label() {
            return (label.to_string(), false);
        }
        match (self.own, self.other) {
            (false, Some(pid)) => (other_process_label(pid), false),
            (own, _) => (STOP_LABEL.to_string(), own),
        }
    }

    /// Whether the Record entries are enabled: not while this app records
    /// (Stop is the way out) nor while a Record already waits for a save, so
    /// a second one cannot be queued behind it.
    pub fn record_enabled(&self) -> bool {
        !self.own && self.saving != Saving::RecordWaits
    }

    /// The Stop entry's label while a save is in progress: short, so the
    /// menu keeps its width ([`saving_note`](Self::saving_note) has the
    /// toast's longer wording).
    pub fn saving_label(&self) -> Option<&'static str> {
        match self.saving {
            Saving::No => None,
            Saving::Previous => Some("Saving the previous recording…"),
            Saving::RecordWaits => Some("Saving, then the new recording…"),
        }
    }

    /// What a save in progress means for the user, for the toast a Record or
    /// Stop hotkey gets meanwhile: the Stop entry's label, spelt out in full
    /// while a Record waits.
    pub fn saving_note(&self) -> Option<&'static str> {
        match self.saving {
            Saving::No | Saving::Previous => self.saving_label(),
            Saving::RecordWaits => Some("Saving the previous recording; the new one starts once it is saved"),
        }
    }
}

/// How the menu names a recording another process makes.
pub fn other_process_label(pid: u32) -> String {
    format!("Recording in another Bugle process (pid {pid})")
}

fn clock(secs: f64) -> String {
    let secs = secs.max(0.0) as u64;
    format!("● {}:{:02}", secs / 60, secs % 60)
}

/// The view for this app's recorder status `own`, its save in progress
/// `saving`, and the recordings other processes make (`others`, oldest
/// first, as `marker::scan` returns them), at `now`. The app's own
/// recording wins, then its own save (another process's recording is not
/// one the app waits for); otherwise the oldest other one shows, without a
/// level meter (its levels stay in that process).
pub fn view(own: &RecordingStatus, saving: Saving, others: &[LiveRecording], now: DateTime<Utc>) -> RecordingView {
    if own.state != RecordingState::Idle {
        let meter = own.audio_levels.as_ref().and_then(bugle_core::audio_level::meter_title);
        let meter = meter.map(|m| format!(" {m}")).unwrap_or_default();
        let title = Some(format!("{}{meter}", clock(own.elapsed_seconds)));
        return RecordingView { title, own: true, other: None, saving: Saving::No };
    }
    if saving != Saving::No {
        return RecordingView { title: Some(SAVING_TITLE.to_string()), own: false, other: None, saving };
    }
    match others.first() {
        Some(r) => RecordingView { title: Some(clock(r.elapsed_seconds(now))), own: false, other: Some(r.pid), saving },
        None => RecordingView { title: None, own: false, other: None, saving },
    }
}

/// What the app does with a command from the menu or a hotkey, before its
/// busy check ([`command`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Go on with this action (a Record turns into Stop while recording);
    /// `record`: it is a Record, which may wait for a save
    /// (the app's `record_running` while it is with the worker).
    Send { action: Action, record: bool },
    /// Do nothing but say this in a toast.
    Toast(String),
    /// Do nothing, without a word (Stop with nothing to stop).
    Ignore,
}

/// What a Record or Stop command does given what the app shows (`shown`,
/// fresh); any other action goes on unchanged. While this app records,
/// Record means Stop. Stop with nothing of this app's to stop explains a
/// save in progress or another process's recording. A Record while one
/// already waits for a save is not queued behind it; one during a plain
/// save goes on and becomes the waiting Record.
pub fn command(action: Action, shown: &RecordingView) -> Step {
    let record = matches!(action, Action::RecordVideo | Action::RecordGif | Action::RecordWindow);
    if record && shown.own {
        return Step::Send { action: Action::StopRecording, record: false };
    }
    if action == Action::StopRecording && !shown.own {
        return match (shown.saving_note(), shown.other) {
            (Some(note), _) => Step::Toast(note.to_string()),
            (None, Some(pid)) => Step::Toast(format!(
                "{}: stop it where it was started (bugle record, or record_stop through bugle serve / bugle mcp)",
                other_process_label(pid)
            )),
            (None, None) => Step::Ignore,
        };
    }
    if record && shown.saving == Saving::RecordWaits {
        return Step::Toast(shown.saving_note().unwrap_or_default().to_string());
    }
    Step::Send { action, record }
}

/// A hotkey pressed again this soon is one press too many, not a new command.
const DOUBLE_PRESS: std::time::Duration = std::time::Duration::from_millis(600);

/// Whether a command (`record`: a Record) chosen while the worker has been at
/// `running` for `elapsed` is kept until that is done: a Record while the
/// recording just stopped is saved, as it waits for any other save.
pub fn waits_for_stop(record: bool, running: Action, elapsed: std::time::Duration) -> bool {
    record && running == Action::StopRecording && elapsed >= DOUBLE_PRESS
}

/// What to say to a command that is dropped because the worker has been at
/// `running` for `elapsed`. Nothing for a second press right after the first,
/// nor during a scrolling capture or the start of a recording, which would
/// have the toast in the picture.
pub fn busy_note(running: Action, elapsed: std::time::Duration) -> Option<&'static str> {
    let filming = matches!(running, Action::ScrollCapture | Action::RecordVideo | Action::RecordGif | Action::RecordWindow);
    let quiet = filming || elapsed < DOUBLE_PRESS;
    (!quiet).then_some("Still finishing the last action")
}

/// The notice for a video that was to have the microphone but is being
/// recorded without it, for `bugle_platform::microphone_access`'s `access`.
pub fn microphone_notice(access: &str) -> Option<(&'static str, &'static str)> {
    matches!(access, "denied" | "restricted").then_some((
        "Recording without microphone",
        "Allow Bugle in System Settings → Privacy & Security → Microphone",
    ))
}

/// The notice for a recording that began without something it was to have:
/// `access` as for [`microphone_notice`] (empty when no microphone was
/// wanted), `warning` from `Engine::recording_warning`. A refused microphone
/// can be in both; it is told once, with the way to allow it.
pub fn missing_notice(access: &str, warning: Option<&str>) -> Option<(String, String)> {
    const NO_SYSTEM_AUDIO: &str = "recording without system audio: ";
    let system_audio = warning.and_then(|w| w.strip_prefix(NO_SYSTEM_AUDIO));
    match (microphone_notice(access), system_audio, warning) {
        (Some((_, allow)), Some(why), _) => Some(("Recording without sound".into(), format!("Microphone: {allow}\nSystem audio: {why}"))),
        (Some((title, allow)), None, _) => Some((title.into(), allow.into())),
        (None, Some(why), _) => Some(("Recording without system audio".into(), capitalized(why))),
        (None, None, Some(w)) => Some(("Recording, with something missing".into(), capitalized(w))),
        (None, None, None) => None,
    }
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// What the user is told about a recording once it is saved: one this app
/// stopped (*Stop Recording*), or one that stopped by itself and that the app
/// finalised (`Engine::record_reap`).
#[derive(Debug, Clone, PartialEq)]
pub enum Reaped {
    /// Nothing: an Agent API caller's recording that stopped at its
    /// `max_seconds`; that caller collects it with `record_stop`.
    Quiet,
    /// The usual *Recording saved* notice: a recording this app started,
    /// stopped from the menu or by itself (a GIF at its size or length cap,
    /// a system recorder that exited).
    Saved,
    /// Its capture stopped early (the stream failed, or the user stopped it
    /// from the system's screen-sharing control): a notice that opens the
    /// file, which keeps what was captured. The subtitle is the reason (for
    /// a stream that failed, the system's words without the
    /// `the capture stream stopped: ` the title makes redundant) and, after a
    /// line break, `Saved {file name}`.
    StoppedEarly { title: String, subtitle: String },
}

/// The title of the usual notice for a saved recording of `seconds`.
pub fn saved_title(seconds: f64) -> String {
    format!("Recording saved ({seconds:.0}s)")
}

/// The title of the notice for a recording whose capture stopped early.
pub const STOPPED_EARLY_TITLE: &str = "Recording stopped early";

/// What to tell the user about the saved recording `m`; `ours`: this app's
/// worker started it (from the menu or a hotkey).
pub fn reaped(m: &bugle_core::MediaItem, ours: bool) -> Reaped {
    match m.failure.as_deref().map(|w| w.trim().trim_end_matches('.').trim_end()).filter(|w| !w.is_empty()) {
        Some(why) => {
            let name = m.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| m.path.display().to_string());
            // One line break, between the reason and the file: the panel never
            // cuts the reason in the middle and leaves out the file name first.
            let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
            // The title already says the capture stopped: start with the cause.
            // `MediaItem::failure` (history, the API, the log) keeps it all.
            let why = why.strip_prefix(bugle_platform::STREAM_STOPPED_PREFIX).unwrap_or(&why);
            Reaped::StoppedEarly { title: STOPPED_EARLY_TITLE.into(), subtitle: format!("{}.\nSaved {name}", capitalised(why)) }
        }
        None if ours => Reaped::Saved,
        None => Reaped::Quiet,
    }
}

/// The recording this app's worker started (from the menu or a hotkey), as
/// the engine reported it: its file, and its start, which tells it apart
/// from a later recording written to the same file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnRecording {
    pub output: std::path::PathBuf,
    pub started_at: DateTime<Utc>,
}

impl OwnRecording {
    /// The recording the engine holds in `st` (running, or stopped by itself
    /// and not finalised yet); `None` when idle.
    pub fn of(st: &RecordingStatus) -> Option<OwnRecording> {
        match (&st.state, &st.output, st.started_at) {
            (RecordingState::Idle, _, _) => None,
            (_, Some(output), Some(started_at)) => Some(OwnRecording { output: output.into(), started_at }),
            _ => None,
        }
    }
}

/// `own` while the engine (status `st`) still holds that recording, running
/// or stopped by itself and waiting for the app to finalise it; `None` once
/// something else took it: an Agent API `record_stop`, or a `record_start`
/// that finalised it and started another (even one to the same file). The
/// app takes `own` itself when it finalises the recording, so a pending
/// finalisation needs nothing here.
pub fn still_own(own: Option<OwnRecording>, st: &RecordingStatus) -> Option<OwnRecording> {
    own.filter(|o| OwnRecording::of(st).as_ref() == Some(o))
}

/// The error toast for a recording that stopped by itself and could not be
/// finalised; `e` is `record_reap`'s error (`{e:#}`). Some errors already say
/// "recording failed" ("converting the recording failed; the original was
/// kept at …", "finalising the recording failed: …"), and are not prefixed
/// again.
pub fn reap_failed(e: &str) -> String {
    let e = e.trim();
    if e.is_empty() {
        "Recording failed".into()
    } else if e.to_ascii_lowercase().contains("recording failed") {
        capitalised(e)
    } else {
        format!("Recording failed: {e}")
    }
}

fn capitalised(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bugle_core::RecordingFormat;
    use std::path::PathBuf;

    fn idle() -> RecordingStatus {
        RecordingStatus {
            state: RecordingState::Idle,
            format: None,
            started_at: None,
            elapsed_seconds: 0.0,
            frames: 0,
            output: None,
            audio_levels: None,
            failure: None,
        }
    }

    fn other(pid: u32, started_at: DateTime<Utc>) -> LiveRecording {
        LiveRecording { pid, process_started_us: 0, started_at, format: RecordingFormat::Mp4, output: PathBuf::from("/tmp/r.mp4"), max_seconds: None }
    }

    #[test]
    fn stop_label_matches_the_menu_table() {
        assert_eq!(crate::commands::find("stop_recording").map(|e| e.label), Some(STOP_LABEL));
    }

    #[test]
    fn nothing_recording() {
        let v = view(&idle(), Saving::No, &[], Utc::now());
        assert_eq!(v, RecordingView { title: None, own: false, other: None, saving: Saving::No });
        assert_eq!(v.stop_item(), (STOP_LABEL.to_string(), false));
    }

    #[test]
    fn own_recording() {
        let st = RecordingStatus { state: RecordingState::Active, elapsed_seconds: 65.9, ..idle() };
        let v = view(&st, Saving::No, &[], Utc::now());
        assert_eq!(v, RecordingView { title: Some("● 1:05".into()), own: true, other: None, saving: Saving::No });
        assert_eq!(v.stop_item(), (STOP_LABEL.to_string(), true));
        // Finishing (stopped by itself, not finalised yet) still counts.
        let st = RecordingStatus { state: RecordingState::Finishing, ..st };
        assert!(view(&st, Saving::No, &[], Utc::now()).own);
    }

    #[test]
    fn another_process_recording() {
        let now = Utc::now();
        let others = [other(4242, now - chrono::Duration::seconds(125)), other(77, now - chrono::Duration::seconds(3))];
        let v = view(&idle(), Saving::No, &others, now);
        assert_eq!(v, RecordingView { title: Some("● 2:05".into()), own: false, other: Some(4242), saving: Saving::No });
        let (label, enabled) = v.stop_item();
        assert!(!enabled, "a Stop that cannot stop it is not offered");
        assert_eq!(label, "Recording in another Bugle process (pid 4242)");
    }

    #[test]
    fn another_process_recording_clamps_its_time() {
        let now = Utc::now();
        let mut r = other(9, now - chrono::Duration::seconds(600));
        r.max_seconds = Some(30.0);
        assert_eq!(view(&idle(), Saving::No, &[r.clone()], now).title.as_deref(), Some("● 0:30"));
        r.started_at = now + chrono::Duration::seconds(10);
        assert_eq!(view(&idle(), Saving::No, &[r], now).title.as_deref(), Some("● 0:00"));
    }

    #[test]
    fn own_recording_wins_over_another_process() {
        let now = Utc::now();
        let st = RecordingStatus { state: RecordingState::Active, elapsed_seconds: 2.0, ..idle() };
        let v = view(&st, Saving::No, &[other(4242, now - chrono::Duration::seconds(500))], now);
        assert_eq!(v, RecordingView { title: Some("● 0:02".into()), own: true, other: None, saving: Saving::No });
        assert_eq!(v.stop_item(), (STOP_LABEL.to_string(), true));
    }

    #[test]
    fn saving_follows_the_engine_and_a_waiting_record() {
        assert_eq!(Saving::of(false, false, false), Saving::No);
        // A Record past its wait (picker up, starting) is not a save.
        assert_eq!(Saving::of(false, false, true), Saving::No);
        // Engine::recording_finishing ends just before recording_saving.
        for finishing in [true, false] {
            assert_eq!(Saving::of(true, finishing, false), Saving::Previous);
            assert_eq!(Saving::of(true, finishing, true), Saving::RecordWaits);
        }
    }

    #[test]
    fn a_stop_shows_its_save() {
        // Stop from the menu, a hotkey or the Agent API: no reap, but the
        // file is still being written.
        let v = shown(Saving::of(false, true, false));
        assert_eq!(v.title.as_deref(), Some(SAVING_TITLE));
        assert_eq!(command(Action::StopRecording, &v), Step::Toast("Saving the previous recording…".into()));
        // A Record does not wait for one the Agent API stopped.
        assert_eq!(Saving::of(false, true, true), Saving::Previous);
    }

    #[test]
    fn a_record_waits_for_the_save_of_a_stop() {
        let ms = std::time::Duration::from_millis;
        assert!(waits_for_stop(true, Action::StopRecording, ms(2000)));
        assert!(!waits_for_stop(true, Action::StopRecording, ms(150)), "Stop pressed twice");
        assert!(!waits_for_stop(false, Action::StopRecording, ms(2000)), "a capture or another Stop");
        assert!(!waits_for_stop(true, Action::OcrLatest, ms(2000)));
    }

    #[test]
    fn a_command_dropped_by_a_long_action_says_so() {
        let ms = std::time::Duration::from_millis;
        assert!(busy_note(Action::OcrLatest, ms(2000)).is_some());
        assert_eq!(busy_note(Action::CaptureArea, ms(100)), None, "a double press");
        for filming in [Action::ScrollCapture, Action::RecordVideo, Action::RecordGif, Action::RecordWindow] {
            assert_eq!(busy_note(filming, ms(5000)), None, "{filming:?}: it would be in the picture");
        }
    }

    #[test]
    fn a_refused_microphone_is_mentioned() {
        for access in ["denied", "restricted"] {
            assert_eq!(microphone_notice(access).map(|n| n.0), Some("Recording without microphone"));
        }
        for access in ["authorized", "not_determined"] {
            assert_eq!(microphone_notice(access), None);
        }
    }

    #[test]
    fn what_a_recording_lacks_is_told_once() {
        let title = |access, warning| missing_notice(access, warning).map(|n| n.0);
        let system = "recording without system audio: it needs macOS 14 or later";
        assert_eq!(title("", None), None);
        assert_eq!(title("authorized", None), None);
        assert_eq!(missing_notice("", Some(system)), Some(("Recording without system audio".into(), "It needs macOS 14 or later".into())));
        let refused = "microphone access not granted; recording without microphone";
        assert_eq!(missing_notice("denied", Some(refused)), missing_notice("denied", None), "the way to allow it, once");
        let (both, text) = missing_notice("denied", Some(system)).unwrap();
        assert_eq!(both, "Recording without sound");
        assert!(text.contains("Microphone") && text.contains("macOS 14"), "{text}");
        let (_, text) = missing_notice("authorized", Some("no microphone found; recording without microphone")).unwrap();
        assert!(text.starts_with("No microphone found"), "{text}");
    }

    #[test]
    fn saving_the_previous_recording() {
        let v = view(&idle(), Saving::Previous, &[], Utc::now());
        assert_eq!(v, RecordingView { title: Some(SAVING_TITLE.into()), own: false, other: None, saving: Saving::Previous });
        let (label, enabled) = v.stop_item();
        assert!(!enabled, "nothing to stop while the file is written");
        assert_eq!(label, "Saving the previous recording…");
        // A Record meanwhile waits for the save; it may still be asked for.
        assert!(v.record_enabled());
        // The toast says the same as the entry.
        assert_eq!(v.saving_note(), v.saving_label());
    }

    #[test]
    fn saving_labels_keep_the_menu_narrow() {
        // The everyday menu's width is set by its widest entry, the default
        // *Start Agent API (127.0.0.1:4848)*; a saving label no longer than
        // it does not widen the menu. Characters stand in for rendered width
        // (the entries share one font, and these labels have no wide glyphs).
        let widest = crate::start_api_label(&bugle_core::config::ApiConfig::default().bind).chars().count();
        for saving in [Saving::Previous, Saving::RecordWaits] {
            let label = shown(saving).stop_item().0;
            assert!(label.chars().count() <= widest, "{label:?} is longer than the {widest} characters of the widest entry");
        }
    }

    #[test]
    fn record_waiting_for_the_save() {
        let v = view(&idle(), Saving::RecordWaits, &[], Utc::now());
        assert_eq!(v.title.as_deref(), Some(SAVING_TITLE));
        assert_eq!(v.stop_item(), ("Saving, then the new recording…".to_string(), false));
        // A second Record is not queued behind the first: the entries are
        // off, and a hotkey gets the longer note in a toast instead.
        assert!(!v.record_enabled());
        assert_eq!(v.saving_note(), Some("Saving the previous recording; the new one starts once it is saved"));
    }

    #[test]
    fn saving_clears_with_the_engine() {
        // The save over (written or failed) or the start done: nothing left.
        let v = view(&idle(), Saving::of(false, false, true), &[], Utc::now());
        assert_eq!(v, RecordingView { title: None, own: false, other: None, saving: Saving::No });
        assert_eq!(v.saving_note(), None);
        assert!(v.record_enabled());
        assert_eq!(v.stop_item(), (STOP_LABEL.to_string(), false));
        // The new recording then shows as any other.
        let st = RecordingStatus { state: RecordingState::Active, elapsed_seconds: 1.0, ..idle() };
        let v = view(&st, Saving::of(false, false, false), &[], Utc::now());
        assert!(v.own && !v.record_enabled());
        assert_eq!(v.stop_item(), (STOP_LABEL.to_string(), true));
    }

    #[test]
    fn own_save_wins_over_another_process_recording() {
        let now = Utc::now();
        let others = [other(4242, now - chrono::Duration::seconds(5))];
        let v = view(&idle(), Saving::RecordWaits, &others, now);
        assert_eq!(v.title.as_deref(), Some(SAVING_TITLE));
        assert_eq!(v.other, None, "the other recording is not what the title shows");
        assert!(!v.stop_item().1);
        // Once saved, the other process's recording shows again.
        let v = view(&idle(), Saving::No, &others, now);
        assert_eq!(v.other, Some(4242));
        assert!(v.record_enabled(), "another process's recording never blocks Record");
    }

    #[test]
    fn own_recording_shows_no_save() {
        // Saving is only ever set while the slot is empty; a recording in
        // it (the next one already started) wins regardless.
        let st = RecordingStatus { state: RecordingState::Active, elapsed_seconds: 3.0, ..idle() };
        let v = view(&st, Saving::RecordWaits, &[], Utc::now());
        assert_eq!(v, RecordingView { title: Some("● 0:03".into()), own: true, other: None, saving: Saving::No });
    }

    fn shown(saving: Saving) -> RecordingView {
        view(&idle(), saving, &[], Utc::now())
    }

    const RECORDS: [Action; 3] = [Action::RecordVideo, Action::RecordGif, Action::RecordWindow];

    #[test]
    fn record_without_a_save_goes_on() {
        for a in RECORDS {
            assert_eq!(command(a, &shown(Saving::No)), Step::Send { action: a, record: true });
        }
    }

    #[test]
    fn record_during_a_save_becomes_the_waiting_record() {
        for a in RECORDS {
            assert_eq!(command(a, &shown(Saving::Previous)), Step::Send { action: a, record: true });
        }
    }

    #[test]
    fn second_record_is_not_queued() {
        for a in RECORDS {
            assert_eq!(
                command(a, &shown(Saving::RecordWaits)),
                Step::Toast("Saving the previous recording; the new one starts once it is saved".into())
            );
        }
    }

    #[test]
    fn stop_hotkey_during_a_save_says_so() {
        assert_eq!(command(Action::StopRecording, &shown(Saving::Previous)), Step::Toast("Saving the previous recording…".into()));
        assert_eq!(
            command(Action::StopRecording, &shown(Saving::RecordWaits)),
            Step::Toast("Saving the previous recording; the new one starts once it is saved".into())
        );
        assert_eq!(command(Action::StopRecording, &shown(Saving::No)), Step::Ignore);
    }

    #[test]
    fn stop_hotkey_during_another_process_recording() {
        let now = Utc::now();
        let v = view(&idle(), Saving::No, &[other(4242, now)], now);
        let Step::Toast(msg) = command(Action::StopRecording, &v) else { panic!("no toast") };
        assert!(msg.starts_with("Recording in another Bugle process (pid 4242): stop it where it was started"), "{msg}");
    }

    #[test]
    fn record_while_recording_stops() {
        let st = RecordingStatus { state: RecordingState::Active, ..idle() };
        let v = view(&st, Saving::No, &[], Utc::now());
        for a in RECORDS.into_iter().chain([Action::StopRecording]) {
            assert_eq!(command(a, &v), Step::Send { action: Action::StopRecording, record: false });
        }
    }

    #[test]
    fn other_actions_never_wait_for_a_save() {
        for saving in [Saving::No, Saving::Previous, Saving::RecordWaits] {
            for a in [Action::CaptureArea, Action::CaptureScreen, Action::OcrLatest, Action::SyncLatest] {
                assert_eq!(command(a, &shown(saving)), Step::Send { action: a, record: false });
            }
        }
    }

    fn item(failure: Option<&str>) -> bugle_core::MediaItem {
        let mut m = bugle_core::MediaItem::new(bugle_core::MediaKind::Video, "/nonexistent/clip.mp4");
        m.failure = failure.map(str::to_string);
        m
    }

    #[test]
    fn reap_of_an_api_recording_that_stopped_as_asked_is_quiet() {
        assert_eq!(reaped(&item(None), false), Reaped::Quiet);
        assert_eq!(reaped(&item(Some("  ")), false), Reaped::Quiet, "a blank reason is no reason");
    }

    #[test]
    fn reap_of_our_own_recording_says_it_was_saved() {
        assert_eq!(reaped(&item(None), true), Reaped::Saved);
    }

    #[test]
    fn stream_that_failed_early_says_so_whoever_started_it() {
        let m = item(Some("the capture stream stopped: The display was disconnected"));
        let want = Reaped::StoppedEarly {
            title: STOPPED_EARLY_TITLE.into(),
            subtitle: "The display was disconnected.\nSaved clip.mp4".into(),
        };
        assert_eq!(reaped(&m, false), want);
        assert_eq!(reaped(&m, true), want);
        let Reaped::StoppedEarly { subtitle, .. } = reaped(&item(Some("the capture was stopped by the user")), false) else {
            panic!("not stopped early")
        };
        assert_eq!(subtitle, "The capture was stopped by the user.\nSaved clip.mp4");
    }

    #[test]
    fn stopped_early_reason_ending_in_a_full_stop_is_not_doubled() {
        let Reaped::StoppedEarly { subtitle, .. } =
            reaped(&item(Some("the capture stream stopped: The operation couldn\u{2019}t be completed. ")), true)
        else {
            panic!("not stopped early")
        };
        assert_eq!(subtitle, "The operation couldn\u{2019}t be completed.\nSaved clip.mp4");
        let Reaped::StoppedEarly { subtitle, .. } = reaped(&item(Some("the capture stream stopped: Gone (code 3)...")), true) else {
            panic!("not stopped early")
        };
        assert_eq!(subtitle, "Gone (code 3).\nSaved clip.mp4");
    }

    #[test]
    fn stopped_early_subtitle_leaves_out_the_stream_lead_in() {
        // As the stream recorder words it (`bugle-platform` checks the shim
        // writes this prefix).
        let failure = format!("{}The display was disconnected", bugle_platform::STREAM_STOPPED_PREFIX);
        let Reaped::StoppedEarly { subtitle, .. } = reaped(&item(Some(&failure)), true) else { panic!("not stopped early") };
        assert_eq!(subtitle, "The display was disconnected.\nSaved clip.mp4");
    }

    #[test]
    fn stopped_early_subtitle_breaks_only_before_the_file() {
        let Reaped::StoppedEarly { subtitle, .. } = reaped(&item(Some("the capture stream stopped:\n  Gone\t(code 3)")), true) else {
            panic!("not stopped early")
        };
        assert_eq!(subtitle, "Gone (code 3).\nSaved clip.mp4");
    }

    #[test]
    fn reap_that_could_not_finalise_is_an_error() {
        assert_eq!(
            reap_failed("no frames were captured (the capture was stopped by the user)"),
            "Recording failed: no frames were captured (the capture was stopped by the user)"
        );
        assert_eq!(reap_failed("recording failed: the disk is full"), "Recording failed: the disk is full", "not said twice");
        assert_eq!(
            reap_failed("converting the recording failed; the original was kept at /tmp/clip.mov: export session failed"),
            "Converting the recording failed; the original was kept at /tmp/clip.mov: export session failed"
        );
        assert_eq!(
            reap_failed("finalising the recording failed: The disk is full."),
            "Finalising the recording failed: The disk is full."
        );
        assert_eq!(reap_failed(" "), "Recording failed");
    }

    fn recording(state: RecordingState, output: &str, started_at: DateTime<Utc>) -> RecordingStatus {
        RecordingStatus { state, output: Some(output.into()), started_at: Some(started_at), format: Some(RecordingFormat::Mp4), ..idle() }
    }

    #[test]
    fn own_recording_of_the_status() {
        let t = Utc::now();
        let own = OwnRecording { output: PathBuf::from("/tmp/a.mp4"), started_at: t };
        assert_eq!(OwnRecording::of(&recording(RecordingState::Active, "/tmp/a.mp4", t)), Some(own.clone()));
        assert_eq!(OwnRecording::of(&recording(RecordingState::Finishing, "/tmp/a.mp4", t)), Some(own));
        assert_eq!(OwnRecording::of(&idle()), None);
        assert_eq!(OwnRecording::of(&RecordingStatus { state: RecordingState::Active, ..idle() }), None, "no file reported");
        assert_eq!(OwnRecording::of(&recording(RecordingState::Idle, "/tmp/a.mp4", t)), None, "idle, whatever else it says");
    }

    #[test]
    fn own_recording_moved_by_sync_is_still_saved() {
        // Whose it is comes from the status before the reap; the saved
        // item's path is not compared (a `[sync]` in move mode moves it).
        let t = Utc::now();
        let own = Some(OwnRecording { output: PathBuf::from("/tmp/a.mp4"), started_at: t });
        let ours = still_own(own, &recording(RecordingState::Finishing, "/tmp/a.mp4", t)).is_some();
        let moved = bugle_core::MediaItem { path: PathBuf::from("/Volumes/Sync/a.mp4"), ..item(None) };
        assert_eq!(reaped(&moved, ours), Reaped::Saved);
    }

    #[test]
    fn own_recording_kept_while_the_engine_holds_it() {
        let t = Utc::now();
        let own = OwnRecording { output: PathBuf::from("/tmp/a.mp4"), started_at: t };
        // Running.
        assert_eq!(still_own(Some(own.clone()), &recording(RecordingState::Active, "/tmp/a.mp4", t)), Some(own.clone()));
        // Stopped by itself, waiting to be finalised: its reap still gets
        // the *Recording saved* notice.
        assert_eq!(still_own(Some(own.clone()), &recording(RecordingState::Finishing, "/tmp/a.mp4", t)), Some(own));
        assert_eq!(still_own(None, &recording(RecordingState::Active, "/tmp/a.mp4", t)), None, "not adopted");
    }

    #[test]
    fn own_recording_dropped_once_something_else_took_it() {
        let t = Utc::now();
        let own = || Some(OwnRecording { output: PathBuf::from("/tmp/a.mp4"), started_at: t });
        // An Agent API `record_stop` took it.
        assert_eq!(still_own(own(), &idle()), None);
        // An Agent API `record_start` finalised it and started another,
        // to a different file or to the same one.
        let later = t + chrono::Duration::milliseconds(1500);
        assert_eq!(still_own(own(), &recording(RecordingState::Active, "/tmp/b.mp4", later)), None);
        assert_eq!(still_own(own(), &recording(RecordingState::Active, "/tmp/b.mp4", t)), None, "same start, other file");
        assert_eq!(still_own(own(), &recording(RecordingState::Active, "/tmp/a.mp4", later)), None);
        assert_eq!(still_own(own(), &recording(RecordingState::Finishing, "/tmp/a.mp4", later)), None, "and that one stopped by itself");
    }
}
