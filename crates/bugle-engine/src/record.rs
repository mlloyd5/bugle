//! Screen recording.
//!
//! * GIF: an in-process frame-grab loop encoded with the `image` crate.
//! * Video: either the system `screencapture -v` recorder (H.264 .mov,
//!   optional microphone, click highlight), remuxed to MP4 on request, or the
//!   in-process ScreenCaptureKit recorder (`SCStream` + `AVAssetWriter`,
//!   H.264 + AAC straight to .mp4, click highlight on macOS 15+) which is the
//!   only one that can capture system audio. `recording.backend` picks between them; `auto` uses
//!   ScreenCaptureKit whenever system audio, a hidden pointer or a cursor event track is requested.

use crate::event_log::{EventLog, VideoClock};
use crate::Engine;
use anyhow::{anyhow, bail, Context, Result};
use bugle_core::audio_level::AudioLevels;
use bugle_core::audio_mix::AudioMixConfig;
use bugle_core::config::{RecordingBackend, RecordingConfig};
use bugle_platform::{SckRecordOptions, SckRecorder};
use bugle_core::{BugleError, CaptureTarget, EventTrack, MediaItem, MediaKind, Rect, RecordRequest, RecordingFormat, RecordingState, RecordingStatus};
use chrono::Utc;
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, RgbaImage};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, RwLockWriteGuard};
use std::time::{Duration, Instant};

pub mod marker;

/// GIF frames are kept decoded until the recording stops; stop capturing once
/// they take this much memory.
const GIF_MAX_BYTES: u64 = 1 << 30;
/// Longest GIF recording, whatever `max_seconds` says.
const GIF_MAX_SECONDS: f64 = 600.0;
/// How long `screencapture` must survive after spawning before the recording
/// is considered started.
const SCREENCAPTURE_STARTUP: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct RecorderState {
    inner: Mutex<Option<Active>>,
    /// Levels set with [`Engine::set_recording_levels`] since launch, in
    /// place of the `[recordings]` ones.
    levels: Mutex<Option<AudioMixConfig>>,
    /// A recording [`Engine::record_reap`] finalised after it stopped by
    /// itself (and when), for the `record_stop` that comes for it; cleared
    /// by the next start, ignored after [`REAPED_KEPT`]. The error keeps its
    /// type, so the stop reports it as it would its own failure.
    reaped: Mutex<Option<(Instant, Result<MediaItem>)>>,
    /// Set while [`Engine::record_reap`] finalises a recording it took out
    /// of the slot (set with `inner` locked), so a start meanwhile
    /// answers "busy" at once instead of waiting for the save.
    saving: AtomicBool,
    /// Recordings out of the slot whose file is not finished yet, however
    /// they were stopped ([`Engine::recording_finishing`]).
    finishing: AtomicUsize,
    /// Held (written) by [`Engine::hold_recording_save`], so a smoke test
    /// can look at the app while [`Engine::record_reap`] is saving; the reap
    /// takes it (read) once the file is written, before `saving` clears.
    /// Nobody else writes it, so normally that read never waits.
    save_hold: RwLock<()>,
    /// Cancels the watchdog of the recording state last published
    /// (`marker`).
    marker_watch: Mutex<Option<Arc<AtomicBool>>>,
}

/// Clears [`RecorderState::saving`] however the reap ends.
struct SavingGuard<'a>(&'a AtomicBool);

impl Drop for SavingGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Counts a recording in [`RecorderState::finishing`] until its save ends
/// (by an error or a panic too), then tells the UI host. Taken with the
/// recorder slot still locked, so a recording is always visible either there
/// or here: a quit between the two would lose it.
struct FinishingGuard<'a>(&'a Engine);

impl<'a> FinishingGuard<'a> {
    fn new(engine: &'a Engine) -> Self {
        engine.recorder_state.finishing.fetch_add(1, Ordering::SeqCst);
        Self(engine)
    }
}

impl Drop for FinishingGuard<'_> {
    fn drop(&mut self) {
        self.0.recorder_state.finishing.fetch_sub(1, Ordering::SeqCst);
        // After the count, so a host that waits for it to reach zero can.
        self.0.recording_changed();
    }
}

/// How long a `record_stop` may still collect a recording that
/// [`Engine::record_reap`] finalised; later it is "no recording in
/// progress" again rather than a stale record.
const REAPED_KEPT: Duration = Duration::from_secs(10 * 60);

struct Active {
    format: RecordingFormat,
    started: Instant,
    started_at: chrono::DateTime<chrono::Utc>,
    output: PathBuf,
    /// Keeps the name of `output` (unless the request gave it) while
    /// nothing is written there; frees it when nothing ever is.
    _reserved: Option<bugle_core::naming::Reserved>,
    label: Option<String>,
    source: String,
    backend: Backend,
    frames: Arc<AtomicU64>,
    max_seconds: Option<f64>,
    /// What it lacks although it was asked for, known at its start.
    warning: Option<String>,
    /// When the backend was first seen to have stopped by itself.
    finished_at: Option<Instant>,
    /// Pointer/click log written next to the recording (`cursor_events`).
    events: Option<EventLog>,
}

/// A running recorder. Dropping it stops the recorder (the file may or may
/// not be finalised); `Engine::finalize` is the orderly path.
enum Backend {
    Gif {
        stop: Arc<AtomicBool>,
        /// Set by the frame loop once it stops capturing (before encoding).
        capture_done: Arc<AtomicBool>,
        /// Why the loop stopped before it was asked to: a limit it hit.
        capped: Arc<OnceLock<String>>,
        /// `None` once joined.
        handle: Option<std::thread::JoinHandle<Result<u64>>>,
    },
    Video { child: std::process::Child, wants_mp4: bool },
    /// ScreenCaptureKit stream written by AVAssetWriter. Always produces an
    /// MP4; a `.mov` request is remuxed afterwards. `rec` is `None` once
    /// stopped. `audio` says what happens to the audio tracks on stop, at
    /// which levels.
    Sck { rec: Option<SckRecorder>, wants_mov: bool, audio: Option<(AudioPass, AudioMixConfig)> },
}

impl Backend {
    /// Whether the recorder has stopped capturing without being asked to
    /// (deadline reached, process exited, frame cap hit).
    fn stopped_by_itself(&mut self, elapsed: f64, max_seconds: Option<f64>) -> bool {
        match self {
            Backend::Gif { capture_done, handle, .. } => {
                capture_done.load(Ordering::Relaxed) || handle.as_ref().is_none_or(|h| h.is_finished())
            }
            Backend::Video { child, .. } => !matches!(child.try_wait(), Ok(None)),
            // The stream stops itself at the deadline, and stops early when
            // capture fails (permission revoked, display gone, writer error).
            Backend::Sck { rec, .. } => rec.as_ref().is_none_or(|r| r.probe().stopped()) || deadline_passed(elapsed, max_seconds),
        }
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        match self {
            Backend::Gif { stop, handle, .. } => {
                stop.store(true, Ordering::Relaxed);
                if let Some(h) = handle.take() {
                    let _ = h.join();
                }
            }
            Backend::Video { child, .. } => interrupt_child(child),
            // SckRecorder stops and finalises itself when dropped.
            Backend::Sck { rec, .. } => drop(rec.take()),
        }
    }
}

/// SIGINT a still-running child (screencapture finalises the file on
/// SIGINT), wait for it, and kill it if it does not exit within 5 s.
fn interrupt_child(child: &mut std::process::Child) {
    if !matches!(child.try_wait(), Ok(None)) {
        return;
    }
    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
    for _ in 0..50 {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    tracing::warn!("screencapture did not exit after SIGINT; killing it");
    let _ = child.kill();
    let _ = child.wait();
}

fn deadline_passed(elapsed: f64, max_seconds: Option<f64>) -> bool {
    max_seconds.is_some_and(|m| elapsed >= m)
}

impl Active {
    fn frames(&self) -> u64 {
        match &self.backend {
            Backend::Sck { rec: Some(rec), .. } => rec.frames(),
            _ => self.frames.load(Ordering::Relaxed),
        }
    }

    /// Check whether the backend stopped by itself and remember when.
    fn poll(&mut self) -> RecordingState {
        if self.finished_at.is_none() {
            let elapsed = self.started.elapsed().as_secs_f64();
            if self.backend.stopped_by_itself(elapsed, self.max_seconds) {
                self.finished_at = Some(Instant::now());
            }
        }
        if self.finished_at.is_some() {
            RecordingState::Finishing
        } else {
            RecordingState::Active
        }
    }

    /// Seconds recorded; frozen once the backend has stopped by itself and
    /// never more than the requested maximum.
    fn elapsed_seconds(&self) -> f64 {
        let end = self.finished_at.unwrap_or_else(Instant::now);
        let e = end.saturating_duration_since(self.started).as_secs_f64();
        match self.max_seconds {
            Some(m) if m > 0.0 => e.min(m),
            _ => e,
        }
    }

    /// Live levels of the audio sources while the stream recorder captures
    /// any; the other recorders do not measure them.
    fn audio_levels(&self) -> Option<AudioLevels> {
        match &self.backend {
            Backend::Sck { rec: Some(rec), .. } => Some(rec.audio_levels()).filter(|l| !l.is_empty()),
            _ => None,
        }
    }

    /// Why the recorder stopped capturing before it was stopped, when it
    /// failed (only the stream recorder tells) or hit a GIF's limits.
    fn failure(&self) -> Option<String> {
        match &self.backend {
            Backend::Gif { capped, .. } => capped.get().cloned(),
            Backend::Sck { rec: Some(rec), .. } => rec.probe().failure(),
            _ => None,
        }
    }

    fn status(&mut self) -> RecordingStatus {
        let state = self.poll();
        RecordingStatus {
            failure: if state == RecordingState::Finishing { self.failure() } else { None },
            audio_levels: if state == RecordingState::Active { self.audio_levels() } else { None },
            state,
            format: Some(self.format),
            started_at: Some(self.started_at),
            elapsed_seconds: self.elapsed_seconds(),
            frames: self.frames(),
            output: Some(self.output.display().to_string()),
        }
    }
}

/// Recording targets must be real, finite areas of at least 2x2 points.
fn validate_record_rect(r: &Rect) -> std::result::Result<(), BugleError> {
    if !(r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite()) {
        return Err(BugleError::Invalid(format!("recording rect is not finite: {r}")));
    }
    if r.w < 2.0 || r.h < 2.0 {
        return Err(BugleError::Invalid(format!("recording rect must be at least 2x2 points: {r}")));
    }
    Ok(())
}

/// `screencapture -R` takes integer points. Rounds the edges so the result
/// covers the same pixels, never narrower than 1 point.
fn screencapture_rect_arg(r: &Rect) -> String {
    let x0 = r.x.round();
    let y0 = r.y.round();
    let w = ((r.x + r.w).round() - x0).max(1.0);
    let h = ((r.y + r.h).round() - y0).max(1.0);
    format!("{},{},{},{}", x0 as i64, y0 as i64, w as i64, h as i64)
}

/// Size of a GIF frame after fitting its long side into `max_size`; never 0.
fn gif_frame_dims(w: u32, h: u32, max_size: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= max_size {
        return (w.max(1), h.max(1));
    }
    let s = max_size as f64 / long as f64;
    ((((w as f64) * s) as u32).max(1), (((h as f64) * s) as u32).max(1))
}

/// Why the GIF loop must stop regardless of the caller's deadline.
fn gif_cap_reason(bytes: u64, elapsed: f64) -> Option<String> {
    if bytes >= GIF_MAX_BYTES {
        Some(format!("the GIF reached its {} GiB memory limit", GIF_MAX_BYTES >> 30))
    } else if elapsed >= GIF_MAX_SECONDS {
        Some(format!("the GIF reached its {} minute length limit", GIF_MAX_SECONDS / 60.0))
    } else {
        None
    }
}

/// The `foo.rec.mov` / `foo.rec.mp4` intermediate file next to `output`.
fn temp_path(output: &Path, ext: &str) -> PathBuf {
    output.with_extension(format!("rec.{ext}"))
}

fn file_nonempty(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false)
}

/// A conversion of `tmp` failed: drop any partial output and keep the raw
/// recording, under its final name (`foo.rec.mov` -> `foo.mov`, numbered when
/// that is taken; its own name if it cannot be moved). Returns the error to
/// report.
fn keep_raw_after_failed_export(tmp: &Path, output: &Path, ext: &str, e: anyhow::Error) -> anyhow::Error {
    let _ = std::fs::remove_file(output);
    if !file_nonempty(tmp) {
        let _ = std::fs::remove_file(tmp);
        return e;
    }
    let stem = output.file_stem().unwrap_or_default().to_string_lossy();
    let kept = bugle_core::naming::reserve_path(output.parent().unwrap_or(Path::new("/")), &stem, ext)
        .and_then(|r| std::fs::rename(tmp, r.path()).map(|()| r.path().to_path_buf()))
        .unwrap_or_else(|_| tmp.to_path_buf());
    e.context(format!("converting the recording failed; the original was kept at {}", kept.display()))
}

/// The post-pass a stream recording's audio tracks get on stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioPass {
    /// Fold the tracks into one at the recording's levels (`mix_audio`).
    Mix,
    /// Keep the tracks separate and apply the levels to each.
    Level,
}

impl AudioPass {
    fn verb(self) -> &'static str {
        match self {
            AudioPass::Mix => "mixing",
            AudioPass::Level => "leveling",
        }
    }

    /// What the recording keeps when the pass does not run.
    fn fallback(self) -> &'static str {
        match self {
            AudioPass::Mix => "keeping them separate",
            AudioPass::Level => "keeping them as recorded",
        }
    }

    /// The platform call for this pass, at `levels`.
    fn run(self, src: &Path, dst: &Path, levels: &AudioMixConfig) -> Result<bool> {
        match self {
            AudioPass::Mix => bugle_platform::mix_audio_tracks_with(src, dst, levels),
            AudioPass::Level => bugle_platform::level_audio_tracks(src, dst, levels),
        }
    }
}

/// What happens to the audio tracks of a video recording, and at which
/// levels: `base` (the engine's [`Engine::recording_levels`]) with the
/// request's overrides on top. With `mix_audio` (request or config) the
/// tracks are mixed; otherwise they stay separate and are re-encoded only
/// when the levels change them (a gain other than 1, or ducking) and the
/// recording has both tracks to level (`both_tracks`). Out-of-range levels
/// that would be used are an invalid request; levels a recording cannot use
/// are dropped without being checked.
fn audio_pass(cfg: &RecordingConfig, base: &AudioMixConfig, req: &RecordRequest, both_tracks: bool) -> Result<Option<(AudioPass, AudioMixConfig)>> {
    let levels = base.with(&req.mix);
    let invalid = |e: String| BugleError::Invalid(format!("audio levels: {e}"));
    if req.mix_audio || cfg.mix_audio {
        levels.validate().map_err(invalid)?;
        if !both_tracks {
            tracing::warn!("mix_audio has nothing to mix: it needs both the microphone and system audio, recorded by the ScreenCaptureKit recorder");
        }
        return Ok(Some((AudioPass::Mix, levels)));
    }
    if !levels.changes_tracks() {
        return Ok(None);
    }
    if !both_tracks {
        // Levels from the config or the menu are routine; a request that
        // asks for them is worth a warning.
        let why = "audio levels need both the microphone and system audio, recorded by the ScreenCaptureKit recorder; recording without them";
        if req.mix.is_empty() {
            tracing::debug!("{why}");
        } else {
            tracing::warn!("{why}");
        }
        return Ok(None);
    }
    levels.validate().map_err(invalid)?;
    Ok(Some((AudioPass::Level, levels)))
}

/// The audio post-pass: [`AudioPass::run`] at the recording's levels (a
/// parameter so the tests can make it fail).
type MixFn<'a> = &'a dyn Fn(&Path, &Path) -> Result<bool>;

/// Check that `mixed`, the output of `pass` over `src`, is complete before
/// it replaces anything: one audio track for a mix (as many as `src` when
/// leveling), as many video tracks as `src`, and the same duration give or
/// take half a second (or 2%).
fn check_mixed_copy(src: &Path, mixed: &Path, pass: AudioPass) -> Result<()> {
    let want = match pass {
        AudioPass::Mix => 1,
        AudioPass::Level => bugle_platform::audio_track_count(src)?,
    };
    let audio = bugle_platform::audio_track_count(mixed)?;
    if audio != want {
        bail!("the {} copy has {audio} audio tracks instead of {want}", pass.verb());
    }
    let (v0, v1) = (bugle_platform::video_track_count(src)?, bugle_platform::video_track_count(mixed)?);
    if v0 != v1 {
        bail!("the mixed copy has {v1} video tracks instead of {v0}");
    }
    let (d0, d1) = (bugle_platform::media_duration(src)?, bugle_platform::media_duration(mixed)?);
    if (d0 - d1).abs() > (d0 * 0.02).max(0.5) {
        bail!("the mixed copy lasts {d1:.2}s instead of {d0:.2}s");
    }
    Ok(())
}

/// Run `pass` over the audio tracks of `src` into `dst` and check the
/// result. Returns whether `dst` now holds a good copy; on failure `dst` is
/// removed and the reason logged (`src` is never touched). With fewer than
/// two audio tracks nothing is written.
fn mix_into(src: &Path, dst: &Path, pass: AudioPass, mix: MixFn) -> bool {
    let result = mix(src, dst).and_then(|mixed| {
        if mixed {
            check_mixed_copy(src, dst, pass)?;
        }
        Ok(mixed)
    });
    match result {
        Ok(mixed) => {
            if !mixed {
                tracing::info!("{} the audio: the recording has fewer than two audio tracks; nothing to do", pass.verb());
            }
            mixed
        }
        Err(e) => {
            let _ = std::fs::remove_file(dst);
            tracing::warn!("{} the audio tracks failed; {}: {e:#}", pass.verb(), pass.fallback());
            false
        }
    }
}

/// Create a new, uniquely named hidden file next to `path` for its mixed
/// copy. Creating it (rather than picking a name) guarantees no existing
/// file is ever overwritten or removed.
fn reserve_mix_temp(path: &Path) -> std::io::Result<PathBuf> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut last = None;
    for n in 0..100 {
        let candidate = dir.join(format!(".{stem}.{}-{n}.mix.mp4", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no free temp name")))
}

/// Run `pass` over the audio tracks of the finished recording at `path`,
/// replacing the file once the new copy has been checked. Needs free space
/// for a second copy while it runs. With fewer than two tracks there is
/// nothing to do; any failure is logged and leaves the recording as it was.
/// Returns whether the file was replaced.
fn mix_audio_in_place(path: &Path, pass: AudioPass, mix: MixFn) -> bool {
    let tmp = match reserve_mix_temp(path) {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!("{} the audio tracks failed (no temp file next to the recording: {e}); {}", pass.verb(), pass.fallback());
            return false;
        }
    };
    if mix_into(path, &tmp, pass, mix) {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return true,
            Err(e) => tracing::warn!("replacing the recording with its {} copy failed; {}: {e}", pass.verb(), pass.fallback()),
        }
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

/// Turn the stream recorder's MP4 at `written` into the final `output`:
/// mix or level the audio tracks if asked (`pass`), and for a `.mov` request
/// write QuickTime (straight from the pass when it ran, otherwise by
/// remuxing). `written` is removed once it is no longer needed.
fn finish_stream_file(written: &Path, output: &Path, wants_mov: bool, pass: Option<AudioPass>, mix: MixFn) -> Result<()> {
    if !wants_mov {
        if let Some(pass) = pass {
            mix_audio_in_place(written, pass, mix);
        }
        return Ok(());
    }
    if !pass.is_some_and(|pass| mix_into(written, output, pass, mix)) {
        if let Err(e) = bugle_platform::export_mov(written, output) {
            return Err(keep_raw_after_failed_export(written, output, "mp4", e));
        }
    }
    let _ = std::fs::remove_file(written);
    Ok(())
}

/// What to say when system audio was asked for and the recorder in use (the
/// stream recorder or not) cannot capture it.
fn system_audio_warning(asked: bool, stream: bool, stream_available: bool) -> Option<String> {
    (asked && !stream).then(|| {
        let why = if stream_available { "[recordings] backend = \"system\" cannot record it" } else { "it needs macOS 14 or later" };
        format!("recording without system audio: {why}")
    })
}

/// Read whatever the child wrote to its piped stderr.
fn child_stderr(child: &mut std::process::Child) -> String {
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        use std::io::Read;
        let _ = e.read_to_string(&mut err);
    }
    err.trim().to_string()
}

impl Engine {
    /// The microphone and system-audio levels video recordings use, before
    /// a request's own overrides: the `[recordings]` levels from the config,
    /// or the ones last given to [`Engine::set_recording_levels`].
    pub fn recording_levels(&self) -> AudioMixConfig {
        let set = *self.recorder_state.levels.lock().unwrap_or_else(|e| e.into_inner());
        set.unwrap_or(self.config.recordings.mix)
    }

    /// Use `levels` for the recordings started from now on, whoever starts
    /// them (the app's Audio Levels menu, its agent API). Not written to the
    /// config file; that is up to the caller.
    pub fn set_recording_levels(&self, levels: AudioMixConfig) {
        *self.recorder_state.levels.lock().unwrap_or_else(|e| e.into_inner()) = Some(levels);
    }

    /// What the running recording lacks although it was asked for, in a
    /// sentence for the user: system audio that this macOS or `[recordings]
    /// backend` cannot record, a microphone that was refused. The saved item
    /// keeps it ([`MediaItem::warning`]).
    pub fn recording_warning(&self) -> Option<String> {
        self.recorder_state.inner.lock().unwrap().as_ref()?.warning.clone()
    }

    pub fn record_status(&self) -> RecordingStatus {
        let mut g = self.recorder_state.inner.lock().unwrap();
        match g.as_mut() {
            None => RecordingStatus {
                state: RecordingState::Idle,
                format: None,
                started_at: None,
                elapsed_seconds: 0.0,
                frames: 0,
                output: None,
                audio_levels: None,
                failure: None,
            },
            Some(a) => a.status(),
        }
    }

    /// [`Engine::free_recorder`] that answers busy (as `record_start`).
    #[cfg(test)]
    fn idle_recorder(&self) -> Result<MutexGuard<'_, Option<Active>>> {
        self.free_recorder(false)
    }

    /// Lock the recorder state with no recording in it. A recording whose
    /// backend already stopped by itself is finalised first (as
    /// `record_stop` would); one that is still capturing is an error, and
    /// one that [`Engine::record_reap`] is still saving is a
    /// [`BugleError::Busy`] (retrying once the save is done works), or with
    /// `wait_for_save` waited for.
    fn free_recorder(&self, wait_for_save: bool) -> Result<MutexGuard<'_, Option<Active>>> {
        loop {
            let mut g = self.recorder_state.inner.lock().unwrap();
            let state = match g.as_mut() {
                None if self.recorder_state.saving.load(Ordering::SeqCst) => {
                    if !wait_for_save {
                        return Err(BugleError::Busy("the previous recording (stopped at its max_seconds) is still being saved; try again in a moment".into()).into());
                    }
                    drop(g);
                    self.wait_for_recording_save();
                    continue;
                }
                None => return Ok(g),
                Some(a) => a.poll(),
            };
            if state != RecordingState::Finishing {
                return Err(BugleError::Conflict("a recording is already in progress".into()).into());
            }
            let finished = g.take().expect("checked above");
            let finishing = FinishingGuard::new(self);
            drop(g);
            match self.finish(finished, finishing) {
                Ok(m) => tracing::info!("finalised the previous recording: {}", m.path.display()),
                Err(e) => tracing::warn!("finalising the previous recording failed: {e:#}"),
            }
        }
    }

    /// Finalise a recording whose backend stopped by itself (it reached its
    /// `max_seconds`), so a front end need not wait for a `record_stop` to
    /// show it ended. `None` when there is none (idle, or still capturing).
    /// The next `record_stop`, until another recording starts and within
    /// [`REAPED_KEPT`], returns the
    /// same result, so a caller that asked for the auto-stop still gets its
    /// media record, or its error with its type (as for a failed stop). The
    /// result returned here is a copy whose error is the message alone.
    /// A `record_start` meanwhile fails with [`BugleError::Busy`].
    pub fn record_reap(&self) -> Option<Result<MediaItem>> {
        let mut g = self.recorder_state.inner.lock().unwrap();
        if g.as_mut()?.poll() != RecordingState::Finishing {
            return None;
        }
        let finished = g.take().expect("checked above");
        let finishing = FinishingGuard::new(self);
        self.recorder_state.saving.store(true, Ordering::SeqCst);
        let saving = SavingGuard(&self.recorder_state.saving);
        // Stored before the slot is seen to be free, so a `record_stop`
        // racing the finalisation finds the result once it is there.
        let mut reaped = self.recorder_state.reaped.lock().unwrap_or_else(|e| e.into_inner());
        drop(g);
        let r = self.finish(finished, finishing);
        drop(self.recorder_state.save_hold.read().unwrap_or_else(|e| e.into_inner()));
        let copy = match &r {
            Ok(m) => Ok(m.clone()),
            Err(e) => Err(anyhow!("{e:#}")),
        };
        *reaped = Some((Instant::now(), r));
        // Cleared before a start can get past the result lock (`install`).
        drop(saving);
        drop(reaped);
        Some(copy)
    }

    /// Whether [`Engine::record_reap`] is saving a recording right now (the
    /// status reads idle meanwhile, and a [`Engine::record_start`] is busy).
    pub fn recording_saving(&self) -> bool {
        self.recorder_state.saving.load(Ordering::SeqCst)
    }

    /// Whether the file of any stopped recording is still being written,
    /// converted, recorded in the history or synced, whoever stopped it
    /// ([`Engine::record_stop`], a reap, or a start that found one already
    /// ended). The status reads idle meanwhile, so this is what a front end
    /// checks before it exits; [`UiHost::recording_changed`] is called when
    /// it turns false.
    ///
    /// [`UiHost::recording_changed`]: crate::UiHost::recording_changed
    pub fn recording_finishing(&self) -> bool {
        self.recorder_state.finishing.load(Ordering::SeqCst) > 0
    }

    /// For the app's `--smoke-test` only: while the returned guard lives, an
    /// [`Engine::record_reap`] that has written its file stays saving
    /// ([`Engine::recording_saving`] reads true, a waiting Record waits), so
    /// the *Saving…* state can be read and pictured instead of lasting
    /// milliseconds. Drop it to let the reap finish.
    #[doc(hidden)]
    pub fn hold_recording_save(&self) -> RwLockWriteGuard<'_, ()> {
        self.recorder_state.save_hold.write().unwrap_or_else(|e| e.into_inner())
    }

    /// For the app's `--smoke-test` only: make the running stream
    /// recording's capture fail now with `message`
    /// ([`SckRecorder::fail_stream`]), as when its display goes away, so it
    /// stops by itself early and its reap keeps what was captured, with the
    /// failure. An error when no stream recording is capturing.
    #[doc(hidden)]
    pub fn fail_recording_capture(&self, message: &str) -> Result<()> {
        let mut g = self.recorder_state.inner.lock().unwrap();
        let Some(active) = g.as_mut() else { bail!("no recording is capturing") };
        if active.poll() != RecordingState::Active {
            bail!("no recording is capturing");
        }
        match &active.backend {
            Backend::Sck { rec: Some(rec), .. } => {
                rec.fail_stream(message);
                Ok(())
            }
            _ => bail!("the recording is not made by the stream recorder"),
        }
    }

    /// Block until no [`Engine::record_reap`] is saving a recording. For a
    /// front end about to ask the user for a selection to record, so the
    /// selection is not wasted on a busy start.
    pub fn wait_for_recording_save(&self) {
        while self.recording_saving() {
            // The reap holds the result lock for the whole save (taken just
            // after `saving` is set; hence the loop).
            drop(self.recorder_state.reaped.lock().unwrap_or_else(|e| e.into_inner()));
            if self.recording_saving() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// Start a recording. While [`Engine::record_reap`] is saving a
    /// previous one this fails at once with [`BugleError::Busy`].
    pub fn record_start(&self, req: &RecordRequest) -> Result<RecordingStatus> {
        self.start_recording(req, false)
    }

    /// [`Engine::record_start`], but waiting for a reap's save instead of
    /// failing busy: for a front end whose user already chose the target.
    pub fn record_start_after_save(&self, req: &RecordRequest) -> Result<RecordingStatus> {
        self.start_recording(req, true)
    }

    fn start_recording(&self, req: &RecordRequest, wait_for_save: bool) -> Result<RecordingStatus> {
        self.check_target_host(&req.target)?;
        crate::capture::require_screen_access()?;
        // Fail before asking the user for a selection; checked again below
        // since the lock is not held while the target is resolved.
        drop(self.free_recorder(wait_for_save)?);
        let (rect, window) = match &req.target {
            CaptureTarget::Screen { display } => {
                let d = match display {
                    Some(id) => bugle_platform::displays()?.into_iter().find(|d| d.id == *id).ok_or(bugle_core::BugleError::NoSuchDisplay(*id))?,
                    None => bugle_platform::main_display()?,
                };
                (d.frame, None)
            }
            CaptureTarget::Area { rect } => {
                validate_record_rect(rect)?;
                crate::capture::check_on_display(rect, &bugle_platform::displays()?)?;
                (*rect, None)
            }
            CaptureTarget::Window { id, title, owner } => {
                let w = self.resolve_window(*id, title.as_deref(), owner.as_deref())?;
                (w.frame, Some(w))
            }
            // Space switches to the window picker where the selection runs
            // in-process (a terminal); see `Engine::select_area_or_window`.
            CaptureTarget::Interactive => match self.select_area_or_window()?.ok_or(BugleError::Cancelled)? {
                crate::pick::Picked::Area(r) => (r, None),
                crate::pick::Picked::Window(w) => (w.frame, Some(w)),
            },
            CaptureTarget::PickWindow => {
                let w = self.pick_window()?;
                (w.frame, Some(w))
            }
            CaptureTarget::AllScreens => {
                return Err(BugleError::Invalid(
                    "recordings support screen (one display), area, window, interactive and pick_window targets, not all screens".into(),
                )
                .into())
            }
        };
        validate_record_rect(&rect)?;
        let g = self.free_recorder(wait_for_save)?;
        let mut vars = HashMap::new();
        vars.insert("kind", "recording".to_string());
        if let Some(w) = &window {
            vars.insert("app", w.owner.clone());
            vars.insert("title", w.title.clone());
        }
        if let Some(l) = &req.label {
            vars.insert("label", l.clone());
        }
        let frames = Arc::new(AtomicU64::new(0));
        let hide_cursor = req.hide_cursor || self.config.recordings.hide_cursor;
        let cursor_events = hide_cursor || req.cursor_events || self.config.recordings.cursor_events;
        // Whether the frames end up without the pointer (the system recorder
        // cannot leave it out).
        let mut cursor_hidden = hide_cursor;
        let gif_fps = req.fps.unwrap_or(self.config.recordings.gif_frame_rate).clamp(1, 30);
        let video_fps = req.fps.unwrap_or(self.config.recordings.video_fps).clamp(1, 60);
        // Host times of the GIF frames, which place the events on its timeline.
        let frame_times = Arc::new(Mutex::new(Vec::new()));
        // Started before the recorder; placed on the video's timeline when
        // finalised (see `event_log`).
        let mut log = if cursor_events {
            match EventLog::start(rect, window.as_ref().map(|w| w.id)) {
                Ok(l) => Some(l),
                Err(e) => {
                    tracing::warn!("could not start the cursor event log: {e}");
                    None
                }
            }
        } else {
            None
        };
        // A new name is taken now and written minutes later (a GIF only when
        // it stops): nothing else may save there meanwhile.
        let name = self.output_name(req.output.as_deref(), &vars)?;
        let mut warning = None;
        let (output, reserved, backend) = match req.format {
            RecordingFormat::Gif => {
                if req.mix_audio {
                    tracing::warn!("mix_audio applies to video recordings; a GIF has no audio");
                }
                let (output, reserved) = name.reserve("gif")?;
                let stop = Arc::new(AtomicBool::new(false));
                let capture_done = Arc::new(AtomicBool::new(false));
                let capped = Arc::new(OnceLock::new());
                let fps = gif_fps;
                let max_size = self.config.recordings.gif_max_size;
                let max_secs = req.max_seconds;
                let show_cursor = !hide_cursor;
                let out = output.clone();
                let stop2 = stop.clone();
                let done2 = capture_done.clone();
                let capped2 = capped.clone();
                let frames2 = frames.clone();
                let window_id = window.as_ref().map(|w| w.id);
                let times = cursor_events.then(|| frame_times.clone());
                let handle = std::thread::Builder::new().name("bugle-gif".into()).spawn(move || {
                    gif_loop(rect, window_id, fps, max_size, max_secs, show_cursor, stop2, done2, capped2, frames2, times, out)
                })?;
                (output, reserved, Backend::Gif { stop, capture_done, capped, handle: Some(handle) })
            }
            RecordingFormat::Mov | RecordingFormat::Mp4 => {
                let wants_mp4 = req.format == RecordingFormat::Mp4;
                let microphone = req.microphone || self.config.recordings.microphone;
                let system_audio = req.system_audio || self.config.recordings.system_audio;
                let highlight_clicks = req.highlight_clicks || self.config.recordings.highlight_clicks;
                let sck_available = bugle_platform::sck_record_available();
                let use_sck = match self.config.recordings.backend {
                    RecordingBackend::StreamCapture => {
                        if !sck_available {
                            tracing::warn!("recordings.backend = \"stream\" but ScreenCaptureKit recording needs macOS 14; using the system recorder");
                        }
                        sck_available
                    }
                    RecordingBackend::SystemRecorder => false,
                    RecordingBackend::Auto => (system_audio || hide_cursor || cursor_events) && sck_available,
                };
                warning = system_audio_warning(system_audio, use_sck, sck_available);
                if hide_cursor && !use_sck {
                    tracing::warn!("hide_cursor needs the ScreenCaptureKit recorder (macOS 14+); the pointer stays in the frames");
                    cursor_hidden = false;
                }
                let both_tracks = use_sck && microphone && system_audio;
                let audio = audio_pass(&self.config.recordings, &self.recording_levels(), req, both_tracks)?;
                let (output, reserved) = name.reserve(if wants_mp4 { "mp4" } else { "mov" })?;
                if use_sck {
                    // AVAssetWriter writes the MP4 container directly; a .mov
                    // request is remuxed on stop.
                    let tmp = if wants_mp4 { output.clone() } else { temp_path(&output, "mp4") };
                    let opts = SckRecordOptions {
                        rect,
                        window_id: window.as_ref().map(|w| w.id),
                        fps: video_fps,
                        retina: self.config.recordings.retina,
                        system_audio,
                        microphone,
                        show_cursor: !hide_cursor,
                        highlight_clicks,
                        max_seconds: req.max_seconds,
                    };
                    let rec = SckRecorder::start(&opts, &tmp).context("starting ScreenCaptureKit recording")?;
                    warning = rec.warnings();
                    (output, reserved, Backend::Sck { rec: Some(rec), wants_mov: !wants_mp4, audio })
                } else {
                    let tmp_mov = if wants_mp4 { temp_path(&output, "mov") } else { output.clone() };
                    let mut cmd = std::process::Command::new("/usr/sbin/screencapture");
                    cmd.arg("-v").arg("-x");
                    match &window {
                        Some(w) => {
                            cmd.arg("-l").arg(w.id.to_string());
                            // Without the shadow the frames are the window
                            // frame, which the event track maps onto.
                            if cursor_events {
                                cmd.arg("-o");
                            }
                        }
                        None => {
                            cmd.arg("-R").arg(screencapture_rect_arg(&rect));
                        }
                    }
                    if microphone {
                        cmd.arg("-g");
                    }
                    if highlight_clicks {
                        cmd.arg("-k");
                    }
                    if let Some(s) = req.max_seconds {
                        cmd.arg("-V").arg(format!("{}", s.max(1.0) as u64));
                    }
                    if reserved.is_some() && !wants_mp4 {
                        // It creates this file itself. (An MP4 is exported
                        // over the reserved name when the recording stops.)
                        let _ = std::fs::remove_file(&output);
                    }
                    cmd.arg(&tmp_mov);
                    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
                    let mut child = cmd.spawn().context("starting screencapture")?;
                    // A bad window id or missing permission makes it exit
                    // straight away; report that now rather than at stop.
                    let t0 = Instant::now();
                    while t0.elapsed() < SCREENCAPTURE_STARTUP {
                        std::thread::sleep(Duration::from_millis(50));
                        if let Some(status) = child.try_wait()? {
                            let err = child_stderr(&mut child);
                            if !file_nonempty(&tmp_mov) {
                                let _ = std::fs::remove_file(&tmp_mov);
                            }
                            bail!("screencapture exited immediately (status {status}): {err}");
                        }
                    }
                    (output, reserved, Backend::Video { child, wants_mp4 })
                }
            }
        };
        if let Some(w) = &warning {
            tracing::warn!("{w}");
        }
        let source = match &window {
            Some(w) => format!("window {} — {} ({})", w.id, w.owner, w.title),
            None => format!("area {rect}"),
        };
        if let Some(l) = log.as_mut() {
            let (clock, fps) = match &backend {
                Backend::Gif { .. } => (VideoClock::Frames { times: frame_times, fps: gif_fps as f64 }, Some(gif_fps as f64)),
                Backend::Sck { rec: Some(r), .. } => (r.session_start().map_or(VideoClock::EndAligned, VideoClock::StartsAt), Some(video_fps as f64)),
                Backend::Sck { rec: None, .. } => (VideoClock::EndAligned, None),
                Backend::Video { child, .. } => {
                    l.watch_child(child.id());
                    (VideoClock::EndAligned, None)
                }
            };
            l.attach(clock, !cursor_hidden, fps);
        }
        Ok(self.install(g, Active {
            format: req.format,
            started: Instant::now(),
            started_at: Utc::now(),
            output,
            _reserved: reserved,
            label: req.label.clone(),
            source,
            backend,
            frames,
            max_seconds: req.max_seconds,
            warning,
            finished_at: None,
            events: log,
        }))
    }

    /// Put a started recording in the (idle, locked) slot `g` and tell the
    /// UI host, so a front end shows it straight away.
    fn install(&self, mut g: MutexGuard<'_, Option<Active>>, active: Active) -> RecordingStatus {
        *g = Some(active);
        drop(g);
        // Not under the recorder lock: a reap may hold this one while it
        // finalises, and the status must stay readable meanwhile.
        self.recorder_state.reaped.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.recording_changed();
        self.record_status()
    }

    /// Stop the active recording and finalise the file. With none running,
    /// the result of a recording [`Engine::record_reap`] finalised (once).
    pub fn record_stop(&self) -> Result<MediaItem> {
        let mut g = self.recorder_state.inner.lock().unwrap();
        let Some(active) = g.take() else {
            drop(g);
            let reaped = self.recorder_state.reaped.lock().unwrap_or_else(|e| e.into_inner()).take();
            return match reaped {
                Some((at, r)) if at.elapsed() < REAPED_KEPT => r,
                _ => Err(BugleError::Conflict("no recording in progress".into()).into()),
            };
        };
        let finishing = FinishingGuard::new(self);
        drop(g);
        self.finish(active, finishing)
    }

    /// Finalise `active`, just taken out of the slot, telling the UI host
    /// once it is idle (it can show that while an MP4 export runs) and again
    /// once the file is done (`finishing` does the latter).
    fn finish(&self, active: Active, finishing: FinishingGuard<'_>) -> Result<MediaItem> {
        self.recording_changed();
        let r = self.finalize(active);
        drop(finishing);
        r
    }

    fn recording_changed(&self) {
        if let Some(host) = &self.ui_host {
            host.recording_changed();
        }
        // Other Bugle processes (the menu-bar app) see the recording too;
        // after the host, so a slow volume cannot delay its redraw.
        self.sync_recording_marker();
    }

    /// Stop `active`'s backend (if still running), finish the file and add
    /// it to the history. Error paths remove the intermediate files.
    fn finalize(&self, mut active: Active) -> Result<MediaItem> {
        // Freezes the elapsed time if the backend already stopped by itself.
        active.poll();
        let duration = active.elapsed_seconds();
        let auto_stop = active.max_seconds.is_some();
        // When the system recorder's movie ended, if the event log (stopped
        // here, before anything is finalised) cannot have seen it: the
        // moment it was interrupted, or seen to exit while waited for.
        let mut video_ended_at = None;
        // Why the recorder stopped capturing early, if it did: kept with
        // the result, which a reaper may hand out long after.
        let mut stopped_early = None;
        if let Some(log) = active.events.as_mut() {
            log.stop();
        }
        let kind = match &mut active.backend {
            Backend::Gif { stop, capped, handle, .. } => {
                stop.store(true, Ordering::Relaxed);
                let h = handle.take().ok_or_else(|| anyhow!("gif recorder already stopped"))?;
                let n = match h.join().map_err(|_| anyhow!("gif thread panicked")).and_then(|r| r) {
                    Ok(n) => n,
                    Err(e) => {
                        let _ = std::fs::remove_file(&active.output);
                        return Err(e);
                    }
                };
                if n == 0 {
                    bail!("no frames were captured");
                }
                stopped_early = capped.get().cloned();
                MediaKind::Gif
            }
            Backend::Video { child, wants_mp4 } => {
                let wants_mp4 = *wants_mp4;
                // With a deadline, screencapture stops by itself; give it a
                // few seconds to finalise before interrupting it.
                let mut exited = child.try_wait()?.is_some();
                if !exited && auto_stop {
                    for _ in 0..400 {
                        std::thread::sleep(Duration::from_millis(10));
                        if child.try_wait()?.is_some() {
                            exited = true;
                            video_ended_at = Some(bugle_platform::host_time_now());
                            break;
                        }
                    }
                }
                if !exited {
                    video_ended_at = Some(bugle_platform::host_time_now());
                    unsafe { libc::kill(child.id() as i32, libc::SIGINT) };
                }
                let status = child.wait()?;
                // screencapture exits 0 on a clean stop; a non-zero status with
                // no file means it never started (permission etc.).
                let tmp_mov = if wants_mp4 { temp_path(&active.output, "mov") } else { active.output.clone() };
                // Give the muxer a moment to flush the moov atom.
                for _ in 0..40 {
                    if file_nonempty(&tmp_mov) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                if !file_nonempty(&tmp_mov) {
                    let _ = std::fs::remove_file(&tmp_mov);
                    let err = child_stderr(child);
                    bail!("screencapture produced no file (status {status}): {err}");
                }
                if wants_mp4 {
                    if let Err(e) = bugle_platform::export_mp4(&tmp_mov, &active.output) {
                        return Err(keep_raw_after_failed_export(&tmp_mov, &active.output, "mov", e));
                    }
                    let _ = std::fs::remove_file(&tmp_mov);
                }
                MediaKind::Video
            }
            Backend::Sck { rec, wants_mov, audio } => {
                let (wants_mov, audio) = (*wants_mov, *audio);
                let rec = rec.take().ok_or_else(|| anyhow!("recorder already stopped"))?;
                // The file AVAssetWriter writes: the output itself, or a
                // temp MP4 when a .mov was asked for.
                let written = if wants_mov { temp_path(&active.output, "mp4") } else { active.output.clone() };
                let warnings = rec.warnings();
                let frames = rec.frames();
                stopped_early = rec.probe().failure();
                if let Err(e) = rec.stop() {
                    let _ = std::fs::remove_file(&written);
                    // Say why capture stopped, unless the error already
                    // does (a failed writer's "recording failed: <cause>").
                    return Err(match &stopped_early {
                        Some(why) if !format!("{e:#}").contains(why.split_once(": ").map_or(why.as_str(), |(_, cause)| cause)) => anyhow!("{e:#} ({why})"),
                        _ => e,
                    });
                }
                if let Some(w) = warnings {
                    tracing::warn!("{w}");
                }
                if frames == 0 {
                    let _ = std::fs::remove_file(&written);
                    match &stopped_early {
                        Some(why) => bail!("no frames were captured ({why})"),
                        None => bail!("no frames were captured"),
                    }
                }
                if let Some(why) = &stopped_early {
                    tracing::warn!("the recording stopped early ({why}); keeping what was captured");
                }
                let (pass, levels) = (audio.map(|(p, _)| p), audio.map(|(_, l)| l).unwrap_or_default());
                let mix = |src: &Path, dst: &Path| pass.unwrap_or(AudioPass::Mix).run(src, dst, &levels);
                finish_stream_file(&written, &active.output, wants_mov, pass, &mix)?;
                MediaKind::Video
            }
        };
        let mut m = MediaItem::new(kind, &active.output);
        m.duration_seconds = Some(if kind == MediaKind::Gif {
            duration
        } else {
            bugle_platform::media_duration(&active.output).ok().filter(|d| d.is_finite() && *d > 0.0).unwrap_or(duration)
        });
        m.label = active.label.take();
        m.source = Some(std::mem::take(&mut active.source));
        m.failure = stopped_early;
        m.warning = active.warning.take();
        if let Some(log) = active.events.take() {
            // The video track's length (an audio track may run longer).
            let video_seconds = bugle_platform::video_info(&active.output).map(|i| i.end()).ok().filter(|d| d.is_finite() && *d > 0.0);
            let track = log.finish(video_seconds.or(m.duration_seconds).unwrap_or(duration), video_ended_at);
            let path = EventTrack::sidecar_path(&active.output);
            match track.save(&path) {
                Ok(()) => m.events = Some(path),
                Err(e) => tracing::warn!("could not write the cursor event track {}: {e:#}", path.display()),
            }
        }
        if kind == MediaKind::Gif {
            if let Ok(d) = image::image_dimensions(&active.output) {
                m.width = Some(d.0);
                m.height = Some(d.1);
            }
        }
        self.history.push(&m)?;
        self.sync_after_save(&mut m);
        Ok(m)
    }
}

#[allow(clippy::too_many_arguments)]
fn gif_loop(
    rect: bugle_core::Rect,
    window_id: Option<u32>,
    fps: u32,
    max_size: u32,
    max_secs: Option<f64>,
    show_cursor: bool,
    stop: Arc<AtomicBool>,
    capture_done: Arc<AtomicBool>,
    capped: Arc<OnceLock<String>>,
    frames_counter: Arc<AtomicU64>,
    frame_times: Option<Arc<Mutex<Vec<f64>>>>,
    output: PathBuf,
) -> Result<u64> {
    let interval = Duration::from_secs_f64(1.0 / fps as f64);
    let start = Instant::now();
    let mut frames: Vec<RgbaImage> = Vec::new();
    let mut bytes: u64 = 0;
    let mut next_tick = start;
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if let Some(m) = max_secs {
            if start.elapsed().as_secs_f64() >= m {
                break;
            }
        }
        if let Some(why) = gif_cap_reason(bytes, start.elapsed().as_secs_f64()) {
            tracing::warn!("GIF recording stopped: {why}");
            let _ = capped.set(why);
            break;
        }
        let now = Instant::now();
        if now < next_tick {
            std::thread::sleep(next_tick - now);
        }
        next_tick += interval;
        let grabbed_at = bugle_platform::host_time_now();
        let grab = match window_id {
            Some(id) => bugle_platform::capture_window(id, false, show_cursor),
            None => bugle_platform::capture_area(rect, show_cursor),
        };
        match grab {
            Ok(img) => {
                let (w, h) = gif_frame_dims(img.width(), img.height(), max_size);
                let img = if (w, h) != img.dimensions() {
                    image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
                } else {
                    img
                };
                bytes += img.as_raw().len() as u64;
                frames.push(img);
                frames_counter.store(frames.len() as u64, Ordering::Relaxed);
                if let Some(t) = &frame_times {
                    t.lock().unwrap().push(grabbed_at);
                }
            }
            Err(e) => tracing::warn!("gif frame grab failed: {e}"),
        }
    }
    capture_done.store(true, Ordering::Relaxed);
    if frames.is_empty() {
        return Ok(0);
    }
    let n = frames.len() as u64;
    write_gif(&output, frames, fps).with_context(|| format!("could not save to {}", output.display()))?;
    Ok(n)
}

fn write_gif(output: &Path, frames: Vec<RgbaImage>, fps: u32) -> Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(output)?);
    let mut enc = GifEncoder::new_with_speed(&mut file, 10);
    enc.set_repeat(Repeat::Infinite)?;
    let delay = Delay::from_numer_denom_ms(1000, fps);
    enc.encode_frames(frames.into_iter().map(move |f| Frame::from_parts(f, 0, 0, delay)))?;
    // Dropping the encoder writes the trailer; the flush after it is what
    // reports a disk that filled up at the end.
    drop(enc);
    std::io::Write::flush(&mut file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bugle_core::Config;

    fn active(backend: Backend, output: PathBuf, max_seconds: Option<f64>) -> Active {
        Active {
            format: RecordingFormat::Gif,
            started: Instant::now(),
            started_at: Utc::now(),
            output,
            _reserved: None,
            label: None,
            source: "test".into(),
            backend,
            frames: Arc::new(AtomicU64::new(0)),
            max_seconds,
            warning: None,
            finished_at: None,
            events: None,
        }
    }

    /// A stand-in for screencapture that stops on SIGINT however the test
    /// binary was started. An ignored SIGINT is inherited across exec, and a
    /// test binary run as a background job has it ignored, so `/bin/sleep`
    /// would ignore the SIGINT that stops it. The real screencapture installs
    /// its own SIGINT handling (a dispatch source) and stops either way, so
    /// only the stand-ins need the default action back.
    fn video(program: &str, args: &[&str]) -> Backend {
        use std::os::unix::process::CommandExt;
        let mut cmd = std::process::Command::new(program);
        cmd.args(args).stderr(std::process::Stdio::piped());
        // SAFETY: runs between fork and exec; signal(2) is async-signal-safe.
        unsafe {
            cmd.pre_exec(|| {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                Ok(())
            });
        }
        Backend::Video { child: cmd.spawn().unwrap(), wants_mp4: false }
    }

    /// A GIF backend whose "frame loop" waits for the stop flag (or for
    /// `release`) and then runs `finish`.
    fn gif<F>(release: Arc<AtomicBool>, finish: F) -> (Backend, Arc<AtomicBool>)
    where
        F: FnOnce() -> Result<u64> + Send + 'static,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let (stop2, done2) = (stop.clone(), done.clone());
        let handle = std::thread::spawn(move || {
            while !stop2.load(Ordering::Relaxed) && !release.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            done2.store(true, Ordering::Relaxed);
            finish()
        });
        (Backend::Gif { stop: stop.clone(), capture_done: done, capped: Default::default(), handle: Some(handle) }, stop)
    }

    fn wait_until(mut f: impl FnMut() -> bool) {
        let t0 = Instant::now();
        while !f() {
            assert!(t0.elapsed() < Duration::from_secs(5), "timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn engine_in(tmp: &Path) -> Engine {
        let mut cfg = Config::default();
        cfg.general.save_dir = tmp.join("save").display().to_string();
        cfg.general.history_path = Some(tmp.join("history.jsonl").display().to_string());
        Engine::new(cfg, false).unwrap()
    }

    #[test]
    fn rect_validation() {
        assert!(validate_record_rect(&Rect::new(-1440.0, 10.5, 2.0, 300.0)).is_ok());
        for r in [
            Rect::new(0.0, 0.0, 0.0, 100.0),
            Rect::new(0.0, 0.0, 100.0, -5.0),
            Rect::new(0.0, 0.0, 1.5, 100.0),
            Rect::new(f64::NAN, 0.0, 100.0, 100.0),
            Rect::new(0.0, 0.0, f64::INFINITY, 100.0),
            Rect::new(0.0, f64::NEG_INFINITY, 100.0, 100.0),
        ] {
            assert!(matches!(validate_record_rect(&r), Err(BugleError::Invalid(_))), "{r:?}");
        }
    }

    #[test]
    fn screencapture_rect_is_integral() {
        assert_eq!(screencapture_rect_arg(&Rect::new(10.5, 20.0, 300.25, 200.0)), "11,20,300,200");
        assert_eq!(screencapture_rect_arg(&Rect::new(0.0, 0.0, 1440.0, 900.0)), "0,0,1440,900");
        assert_eq!(screencapture_rect_arg(&Rect::new(-1440.4, -0.6, 0.3, 0.2)), "-1440,-1,1,1");
    }

    #[test]
    fn gif_dims_never_zero() {
        assert_eq!(gif_frame_dims(800, 600, 1200), (800, 600));
        assert_eq!(gif_frame_dims(2400, 1200, 1200), (1200, 600));
        assert_eq!(gif_frame_dims(5000, 2, 1200), (1200, 1));
        assert_eq!(gif_frame_dims(1, 100_000, 1200), (1, 1200));
        assert_eq!(gif_frame_dims(10, 10, 0), (1, 1));
    }

    #[test]
    fn gif_caps() {
        assert!(gif_cap_reason(0, 0.0).is_none());
        assert!(gif_cap_reason(GIF_MAX_BYTES - 1, GIF_MAX_SECONDS - 0.1).is_none());
        assert!(gif_cap_reason(GIF_MAX_BYTES, 1.0).unwrap().contains("memory"));
        assert!(gif_cap_reason(0, GIF_MAX_SECONDS).unwrap().contains("length"));
        assert_eq!(gif_cap_reason(GIF_MAX_BYTES, 1.0).unwrap(), "the GIF reached its 1 GiB memory limit");
        assert_eq!(gif_cap_reason(0, GIF_MAX_SECONDS).unwrap(), "the GIF reached its 10 minute length limit");
    }

    /// A GIF that hit a limit was reported like one that ran to its end.
    #[test]
    fn a_capped_gif_says_it_stopped_early() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = engine_in(tmp.path());
        for why in [None, gif_cap_reason(GIF_MAX_BYTES, 24.0)] {
            let release = Arc::new(AtomicBool::new(false));
            let out = tmp.path().join("capped.gif");
            let backend = one_frame_gif(&out, release.clone());
            if let (Backend::Gif { capped, .. }, Some(why)) = (&backend, &why) {
                capped.set(why.clone()).unwrap();
            }
            engine.install(engine.idle_recorder().unwrap(), active(backend, out, None));
            release.store(true, Ordering::Relaxed);
            wait_until(|| engine.record_status().state == RecordingState::Finishing);
            assert_eq!(engine.record_status().failure, why);
            assert_eq!(engine.record_stop().unwrap().failure, why);
            assert_eq!(engine.history.all().unwrap().last().unwrap().failure, why, "history keeps it");
        }
    }

    #[test]
    fn write_gif_ends_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("a.gif");
        write_gif(&out, vec![RgbaImage::new(4, 4); 3], 10).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert!(bytes.starts_with(b"GIF89a") && bytes.ends_with(&[0x3b]));
        assert!(write_gif(&tmp.path().join("missing/a.gif"), vec![RgbaImage::new(4, 4)], 10).is_err());
    }

    #[test]
    fn deadline() {
        assert!(!deadline_passed(100.0, None));
        assert!(!deadline_passed(1.9, Some(2.0)));
        assert!(deadline_passed(2.0, Some(2.0)));
    }

    #[test]
    fn exited_child_reports_finishing_with_frozen_elapsed() {
        let mut a = active(video("/usr/bin/true", &[]), PathBuf::from("/nonexistent/x.mov"), None);
        wait_until(|| a.poll() == RecordingState::Finishing);
        let e1 = a.status().elapsed_seconds;
        std::thread::sleep(Duration::from_millis(50));
        let s = a.status();
        assert_eq!(s.state, RecordingState::Finishing);
        assert_eq!(s.elapsed_seconds, e1);
    }

    #[test]
    fn running_child_is_active_and_interrupted_on_drop() {
        let mut a = active(video("/bin/sleep", &["30"]), PathBuf::from("/nonexistent/x.mov"), None);
        let pid = match &a.backend {
            Backend::Video { child, .. } => child.id() as i32,
            _ => unreachable!(),
        };
        assert_eq!(a.poll(), RecordingState::Active);
        let t0 = Instant::now();
        drop(a);
        assert!(t0.elapsed() < Duration::from_secs(5), "child should exit on SIGINT");
        // Reaped: the pid no longer exists.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }

    #[test]
    fn gif_backend_finishing_and_drop_joins() {
        let release = Arc::new(AtomicBool::new(false));
        let ran = Arc::new(AtomicBool::new(false));
        let ran2 = ran.clone();
        let (backend, stop) = gif(release.clone(), move || {
            ran2.store(true, Ordering::Relaxed);
            Ok(0)
        });
        let mut a = active(backend, PathBuf::from("/nonexistent/x.gif"), Some(5.0));
        assert_eq!(a.poll(), RecordingState::Active);
        drop(a);
        assert!(stop.load(Ordering::Relaxed));
        assert!(ran.load(Ordering::Relaxed), "drop must join the thread");

        // Stopping by itself (deadline / cap) shows as Finishing.
        let (backend, _) = gif(release.clone(), || Ok(0));
        let mut a = active(backend, PathBuf::from("/nonexistent/x.gif"), None);
        release.store(true, Ordering::Relaxed);
        wait_until(|| a.poll() == RecordingState::Finishing);
    }

    /// The app tells its own recording from a later one by these two
    /// (`recording_view::still_own`), so stopping by itself must not change
    /// them.
    #[test]
    fn status_keeps_output_and_start_when_it_stops_by_itself() {
        let release = Arc::new(AtomicBool::new(false));
        let (backend, _) = gif(release.clone(), || Ok(0));
        let mut a = active(backend, PathBuf::from("/nonexistent/x.gif"), None);
        let before = a.status();
        assert_eq!(before.state, RecordingState::Active);
        release.store(true, Ordering::Relaxed);
        wait_until(|| a.poll() == RecordingState::Finishing);
        let after = a.status();
        assert_eq!(after.state, RecordingState::Finishing);
        assert_eq!((after.output, after.started_at), (before.output, before.started_at));
        assert!(after.started_at.is_some());
    }

    #[test]
    fn sck_deadline_counts_as_finished_and_elapsed_is_capped() {
        let mut a = active(Backend::Sck { rec: None, wants_mov: false, audio: None }, PathBuf::from("/nonexistent/x.mp4"), Some(0.01));
        a.started -= Duration::from_secs(3);
        assert_eq!(a.poll(), RecordingState::Finishing);
        assert_eq!(a.elapsed_seconds(), 0.01);
    }

    #[test]
    fn start_refuses_running_but_reaps_finished() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = engine_in(tmp.path());
        assert!(engine.idle_recorder().is_ok());

        // Still capturing: refused, and left alone.
        let release = Arc::new(AtomicBool::new(false));
        let (backend, stop) = gif(release.clone(), || Ok(0));
        *engine.recorder_state.inner.lock().unwrap() = Some(active(backend, tmp.path().join("a.gif"), None));
        let err = engine.idle_recorder().err().expect("should refuse");
        assert!(err.to_string().contains("already in progress"));
        assert!(matches!(err.downcast_ref::<BugleError>(), Some(BugleError::Conflict(_))), "{err:#}");
        assert_eq!(engine.record_status().state, RecordingState::Active);
        assert!(!stop.load(Ordering::Relaxed));

        // Stopped by itself: finalised (into the history) and the slot freed.
        let out = tmp.path().join("b.gif");
        let out2 = out.clone();
        let (backend, _) = gif(release.clone(), move || {
            let img = RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
            let file = std::fs::File::create(&out2)?;
            let mut enc = GifEncoder::new(file);
            enc.encode_frames(std::iter::once(Frame::new(img)))?;
            Ok(1)
        });
        // Replacing the slot drops (stops and joins) the first recording.
        *engine.recorder_state.inner.lock().unwrap() = Some(active(backend, out.clone(), None));
        assert!(stop.load(Ordering::Relaxed));
        release.store(true, Ordering::Relaxed);
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        let g = engine.idle_recorder().unwrap();
        assert!(g.is_none());
        drop(g);
        let items = engine.history.all().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path, out);
        assert_eq!(items[0].width, Some(4));
        assert_eq!(engine.record_status().state, RecordingState::Idle);
    }

    /// A GIF is written when it stops: until then its name is taken, and it
    /// is free again when nothing was captured.
    #[test]
    fn a_recordings_name_is_taken_until_it_is_written() {
        let tmp = tempfile::tempdir().unwrap();
        let mut engine = engine_in(tmp.path());
        engine.config.general.filename_template = "clip".into();
        let start = |frames: u64| {
            let (out, reserved) = engine.output_name(None, &HashMap::new()).unwrap().reserve("gif").unwrap();
            let backend = if frames == 0 { gif(Default::default(), || Ok(0)).0 } else { one_frame_gif(&out, Default::default()) };
            let a = Active { _reserved: reserved, ..active(backend, out.clone(), None) };
            engine.install(engine.idle_recorder().unwrap(), a);
            out
        };
        let out = start(1);
        let (other, reserved) = engine.output_name(None, &HashMap::new()).unwrap().reserve("gif").unwrap();
        assert_eq!(other, out.with_file_name("clip 2.gif"));
        drop(reserved);
        assert_eq!(engine.record_stop().unwrap().path, out);
        assert!(file_nonempty(&out) && !other.exists());

        assert_eq!(start(0), other);
        assert!(engine.record_stop().is_err());
        assert!(!other.exists());
    }

    #[test]
    fn a_recording_without_the_system_audio_it_was_to_have_says_so() {
        assert_eq!(system_audio_warning(false, false, true), None);
        assert_eq!(system_audio_warning(true, true, true), None);
        assert!(system_audio_warning(true, false, false).unwrap().contains("macOS 14"));
        let why = system_audio_warning(true, false, true).unwrap();
        assert!(why.contains("backend"), "{why}");

        let tmp = tempfile::tempdir().unwrap();
        let engine = engine_in(tmp.path());
        assert_eq!(engine.recording_warning(), None);
        let out = tmp.path().join("a.gif");
        let a = Active { warning: Some(why.clone()), ..active(one_frame_gif(&out, Default::default()), out, None) };
        engine.install(engine.idle_recorder().unwrap(), a);
        assert_eq!(engine.recording_warning().as_ref(), Some(&why));
        assert_eq!(engine.record_stop().unwrap().warning.as_ref(), Some(&why));
        assert_eq!(engine.history.latest().unwrap().unwrap().warning, Some(why), "history keeps it");
        assert_eq!(engine.recording_warning(), None);
    }

    #[test]
    fn failed_gif_finalise_removes_partial_file() {
        let tmp = tempfile::tempdir().unwrap();
        let engine = engine_in(tmp.path());
        let out = tmp.path().join("partial.gif");
        std::fs::write(&out, b"GIF89a partial").unwrap();
        let (backend, _) = gif(Arc::new(AtomicBool::new(false)), || bail!("encoder failed"));
        *engine.recorder_state.inner.lock().unwrap() = Some(active(backend, out.clone(), None));
        assert!(engine.record_stop().is_err());
        assert!(!out.exists());
        assert!(engine.record_stop().is_err(), "slot is free after a failed stop");
    }

    /// Records what the engine reports to its UI host: the recording state
    /// at each `recording_changed`.
    #[derive(Default)]
    struct Watcher {
        engine: std::sync::OnceLock<std::sync::Weak<Engine>>,
        seen: Mutex<Vec<RecordingState>>,
        /// `recording_finishing` at each of those calls.
        finishing: Mutex<Vec<bool>>,
    }

    impl crate::UiHost for Watcher {
        fn select_area(&self) -> Result<Option<Rect>> {
            Ok(None)
        }
        fn pin(&self, _: Vec<u8>, _: Option<Rect>, _: f64) -> Result<()> {
            Ok(())
        }
        fn recording_changed(&self) {
            // Called without the recorder locked: reading the status here
            // (as the app does, on its main thread) must not deadlock.
            let engine = self.engine.get().and_then(std::sync::Weak::upgrade).expect("engine alive");
            self.seen.lock().unwrap().push(engine.record_status().state);
            self.finishing.lock().unwrap().push(engine.recording_finishing());
        }
    }

    fn watched_engine(tmp: &Path) -> (Arc<Engine>, Arc<Watcher>) {
        let watcher = Arc::new(Watcher::default());
        let mut engine = engine_in(tmp);
        engine.ui_host = Some(watcher.clone());
        let engine = Arc::new(engine);
        watcher.engine.set(Arc::downgrade(&engine)).unwrap();
        (engine, watcher)
    }

    /// A GIF backend that writes one 4×4 frame to `out` once stopped.
    fn one_frame_gif(out: &Path, release: Arc<AtomicBool>) -> Backend {
        let out = out.to_path_buf();
        gif(release, move || {
            let img = RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
            let mut enc = GifEncoder::new(std::fs::File::create(&out)?);
            enc.encode_frames(std::iter::once(Frame::new(img)))?;
            Ok(1)
        })
        .0
    }

    #[test]
    fn start_and_stop_notify_the_ui_host() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, watcher) = watched_engine(tmp.path());
        let seen = || watcher.seen.lock().unwrap().clone();

        // Started (by the menu, the in-process Agent API, anyone): the host
        // hears it with the recording already showing as active.
        let out = tmp.path().join("a.gif");
        let st = engine.install(engine.idle_recorder().unwrap(), active(one_frame_gif(&out, Default::default()), out.clone(), None));
        assert_eq!(st.state, RecordingState::Active);
        assert_eq!(seen(), vec![RecordingState::Active]);

        // Stopped: once when the slot is free, again once finalised.
        let m = engine.record_stop().unwrap();
        assert_eq!(m.path, out);
        assert_eq!(seen(), vec![RecordingState::Active, RecordingState::Idle, RecordingState::Idle]);

        // Nothing to stop: nothing changed, no call.
        assert!(engine.record_stop().is_err());
        assert_eq!(seen().len(), 3);

        // A failed stop still frees the slot, and says so.
        let (backend, _) = gif(Default::default(), || bail!("encoder failed"));
        engine.install(engine.idle_recorder().unwrap(), active(backend, tmp.path().join("b.gif"), None));
        assert!(engine.record_stop().is_err());
        assert_eq!(seen()[3..], [RecordingState::Active, RecordingState::Idle, RecordingState::Idle]);
    }

    /// Quitting between a stop and the end of its save lost the recording:
    /// the status is idle then and nothing else said a save was running.
    #[test]
    fn a_stopped_recording_is_finishing_until_it_is_saved() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, watcher) = watched_engine(tmp.path());
        let slow = |fail: bool| {
            let (gate, wait) = std::sync::mpsc::channel::<()>();
            let out = tmp.path().join("slow.gif");
            let out2 = out.clone();
            let (backend, _) = gif(Default::default(), move || {
                wait.recv()?;
                if fail {
                    bail!("encoder failed");
                }
                RgbaImage::new(4, 4).save(&out2)?;
                Ok(1)
            });
            engine.install(engine.idle_recorder().unwrap(), active(backend, out, None));
            gate
        };
        for fail in [false, true] {
            watcher.finishing.lock().unwrap().clear();
            let gate = slow(fail);
            assert!(!engine.recording_finishing(), "still capturing");
            let e = engine.clone();
            let stop = std::thread::spawn(move || e.record_stop());
            wait_until(|| engine.record_status().state == RecordingState::Idle);
            assert!(engine.recording_finishing(), "out of the slot, not saved yet");
            gate.send(()).unwrap();
            assert_eq!(stop.join().unwrap().is_err(), fail);
            assert!(!engine.recording_finishing());
            assert_eq!(*watcher.finishing.lock().unwrap(), [false, true, false], "the host hears it end");
        }
    }

    #[test]
    fn reaping_a_finished_recording_notifies_the_ui_host() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, watcher) = watched_engine(tmp.path());
        let release = Arc::new(AtomicBool::new(false));
        let out = tmp.path().join("c.gif");
        *engine.recorder_state.inner.lock().unwrap() = Some(active(one_frame_gif(&out, release.clone()), out, None));
        release.store(true, Ordering::Relaxed);
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        drop(engine.idle_recorder().unwrap());
        assert_eq!(*watcher.seen.lock().unwrap(), vec![RecordingState::Idle, RecordingState::Idle]);
        assert_eq!(*watcher.finishing.lock().unwrap(), [true, false]);
    }

    #[test]
    fn record_reap_finalises_an_auto_stopped_recording_for_the_next_stop() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, watcher) = watched_engine(tmp.path());
        assert!(engine.record_reap().is_none(), "idle: nothing to reap");

        // Still capturing: left alone.
        let release = Arc::new(AtomicBool::new(false));
        let out = tmp.path().join("d.gif");
        engine.install(engine.idle_recorder().unwrap(), active(one_frame_gif(&out, release.clone()), out.clone(), Some(1.0)));
        assert!(engine.record_reap().is_none());
        assert_eq!(engine.record_status().state, RecordingState::Active);

        // Stopped by itself (as at max_seconds): finalised, the host told
        // when idle and when done, and the item in the history.
        release.store(true, Ordering::Relaxed);
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        let m = engine.record_reap().unwrap().unwrap();
        assert_eq!(m.path, out);
        assert_eq!(engine.record_status().state, RecordingState::Idle);
        assert_eq!(*watcher.seen.lock().unwrap(), vec![RecordingState::Active, RecordingState::Idle, RecordingState::Idle]);
        assert_eq!(*watcher.finishing.lock().unwrap(), [false, true, false]);
        assert_eq!(engine.history.all().unwrap().len(), 1);
        assert!(engine.record_reap().is_none());

        // The caller that asked for the auto-stop still gets its record, once.
        assert_eq!(engine.record_stop().unwrap().id, m.id);
        assert!(engine.record_stop().is_err());

        // A new start drops an uncollected one.
        let out = tmp.path().join("e.gif");
        engine.install(engine.idle_recorder().unwrap(), active(one_frame_gif(&out, Arc::new(AtomicBool::new(true))), out.clone(), Some(1.0)));
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        assert!(engine.record_reap().unwrap().is_ok());
        let out2 = tmp.path().join("f.gif");
        engine.install(engine.idle_recorder().unwrap(), active(one_frame_gif(&out2, Default::default()), out2.clone(), None));
        assert_eq!(engine.record_stop().unwrap().path, out2, "the running one, not the reaped one");
        assert!(engine.record_stop().is_err());
    }

    #[test]
    fn record_stop_waits_for_a_reap_in_progress() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, _) = watched_engine(tmp.path());
        let out = tmp.path().join("slow.gif");
        let out2 = out.clone();
        // Capturing has ended; writing the file takes a while (an export).
        let (backend, _) = gif(Arc::new(AtomicBool::new(true)), move || {
            std::thread::sleep(Duration::from_millis(400));
            let img = RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
            GifEncoder::new(std::fs::File::create(&out2)?).encode_frames(std::iter::once(Frame::new(img)))?;
            Ok(1)
        });
        engine.install(engine.idle_recorder().unwrap(), active(backend, out.clone(), Some(1.0)));
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        let reaper = {
            let engine = engine.clone();
            std::thread::spawn(move || engine.record_reap())
        };
        // The slot is free (idle) while the reap is still writing...
        wait_until(|| engine.record_status().state == RecordingState::Idle);
        // ...and a stop then (quitting, say) waits for the file.
        let m = engine.record_stop().unwrap();
        assert_eq!(m.path, out);
        assert!(out.exists(), "finalised by the time record_stop returns");
        assert!(reaper.join().unwrap().unwrap().is_ok());
    }

    #[test]
    fn a_reaped_result_expires() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, _) = watched_engine(tmp.path());
        let out = tmp.path().join("old.gif");
        engine.install(engine.idle_recorder().unwrap(), active(one_frame_gif(&out, Arc::new(AtomicBool::new(true))), out, Some(1.0)));
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        assert!(engine.record_reap().unwrap().is_ok());
        let Some(long_ago) = Instant::now().checked_sub(REAPED_KEPT + Duration::from_secs(1)) else { return };
        engine.recorder_state.reaped.lock().unwrap().as_mut().unwrap().0 = long_ago;
        let e = engine.record_stop().unwrap_err();
        assert!(e.to_string().contains("no recording in progress"), "{e}");
    }

    /// A reaped recording whose finalisation failed reports the same typed
    /// error through `record_stop` as a failed explicit stop does.
    #[test]
    fn a_failed_reap_keeps_the_error_type_for_record_stop() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, _) = watched_engine(tmp.path());
        let failing = || gif(Arc::new(AtomicBool::new(true)), || Err(BugleError::Unsupported("the encoder gave up".into()).into())).0;
        let kind = |e: &anyhow::Error| e.chain().find_map(|c| c.downcast_ref::<BugleError>()).map(|k| format!("{k:?}"));

        // Explicit stop of a recording that fails to finalise.
        engine.install(engine.idle_recorder().unwrap(), active(failing(), tmp.path().join("a.gif"), None));
        let explicit = engine.record_stop().unwrap_err();
        assert_eq!(kind(&explicit).as_deref(), Some("Unsupported(\"the encoder gave up\")"), "{explicit:#}");

        // The same failure after a max_seconds auto-stop, reaped.
        engine.install(engine.idle_recorder().unwrap(), active(failing(), tmp.path().join("b.gif"), Some(1.0)));
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        let reap = engine.record_reap().unwrap().unwrap_err();
        assert_eq!(format!("{reap:#}"), format!("{explicit:#}"));
        assert_eq!(engine.record_status().state, RecordingState::Idle, "as after a failed stop");
        let reaped = engine.record_stop().unwrap_err();
        assert_eq!(format!("{reaped:#}"), format!("{explicit:#}"));
        assert_eq!(kind(&reaped), kind(&explicit), "the type survives the reap: {reaped:#}");
        let e = engine.record_stop().unwrap_err();
        assert!(e.to_string().contains("no recording in progress"), "once: {e}");
    }

    /// A start while a reap is still saving answers at once with a
    /// retryable busy error, and starts nothing; once saved it goes ahead.
    #[test]
    fn start_during_a_reap_is_busy_not_blocked() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, _) = watched_engine(tmp.path());
        let out = tmp.path().join("saving.gif");
        let out2 = out.clone();
        let saved = Arc::new(AtomicBool::new(false));
        let saved2 = saved.clone();
        // Capturing has ended; writing the file waits for `saved`.
        let (backend, _) = gif(Arc::new(AtomicBool::new(true)), move || {
            while !saved2.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let img = RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
            GifEncoder::new(std::fs::File::create(&out2)?).encode_frames(std::iter::once(Frame::new(img)))?;
            Ok(1)
        });
        engine.install(engine.idle_recorder().unwrap(), active(backend, out.clone(), Some(1.0)));
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        let reaper = {
            let engine = engine.clone();
            std::thread::spawn(move || engine.record_reap())
        };
        wait_until(|| engine.record_status().state == RecordingState::Idle);

        // The save is blocked, so a start that waited would hang here.
        let t0 = Instant::now();
        let e = engine.idle_recorder().err().expect("busy while saving");
        assert!(t0.elapsed() < Duration::from_secs(1));
        assert!(matches!(e.downcast_ref::<BugleError>(), Some(BugleError::Busy(_))), "{e:#}");
        assert!(e.to_string().contains("still being saved"), "{e}");
        assert!(!reaper.is_finished());
        assert!(engine.recording_saving());

        // The front end's waiting forms (`wait_for_recording_save` before a
        // picker, `record_start_after_save` after it) wait for the save.
        let waiter = {
            let engine = engine.clone();
            std::thread::spawn(move || {
                engine.wait_for_recording_save();
                let free = engine.free_recorder(true).map(|g| g.is_none());
                (engine.recording_saving(), free.unwrap())
            })
        };
        std::thread::sleep(Duration::from_millis(50));
        assert!(!waiter.is_finished(), "waits while the save is blocked");

        // Saved: the start goes ahead, and the reaped record is still there
        // until it installs a recording.
        saved.store(true, Ordering::Relaxed);
        assert_eq!(waiter.join().unwrap(), (false, true));
        assert!(reaper.join().unwrap().unwrap().is_ok());
        assert!(!engine.recording_saving());
        assert!(engine.idle_recorder().unwrap().is_none());
        assert_eq!(engine.record_stop().unwrap().path, out);
    }

    /// The smoke test's hold keeps a reap saving after its file is written,
    /// and the reap finishes as usual once the hold is dropped.
    #[test]
    fn a_held_reap_stays_saving_until_released() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, _) = watched_engine(tmp.path());
        let out = tmp.path().join("held.gif");
        let out2 = out.clone();
        let (backend, _) = gif(Arc::new(AtomicBool::new(true)), move || {
            let img = RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]));
            GifEncoder::new(std::fs::File::create(&out2)?).encode_frames(std::iter::once(Frame::new(img)))?;
            Ok(1)
        });
        engine.install(engine.idle_recorder().unwrap(), active(backend, out.clone(), Some(1.0)));
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        let hold = engine.hold_recording_save();
        let reaper = {
            let engine = engine.clone();
            std::thread::spawn(move || engine.record_reap())
        };
        wait_until(|| out.exists());
        std::thread::sleep(Duration::from_millis(100));
        assert!(engine.recording_saving(), "written but held");
        assert!(!reaper.is_finished());
        assert_eq!(engine.record_status().state, RecordingState::Idle);
        drop(hold);
        assert!(reaper.join().unwrap().unwrap().is_ok());
        assert!(!engine.recording_saving());
        assert_eq!(engine.record_stop().unwrap().path, out);
    }

    /// The smoke test's capture failure makes a stream recording stop by
    /// itself with the failure, as a real stream failure does; with no stream
    /// recording capturing it is an error.
    #[test]
    fn a_smoke_capture_failure_stops_a_stream_recording_early() {
        let tmp = tempfile::tempdir().unwrap();
        let (engine, _) = watched_engine(tmp.path());
        assert!(engine.fail_recording_capture("x").is_err(), "idle");

        let release = Arc::new(AtomicBool::new(false));
        let out = tmp.path().join("a.gif");
        engine.install(engine.idle_recorder().unwrap(), active(one_frame_gif(&out, release.clone()), out, None));
        let e = engine.fail_recording_capture("x").unwrap_err();
        assert!(e.to_string().contains("not made by the stream recorder"), "{e}");
        release.store(true, Ordering::Relaxed);
        drop(engine.record_stop());

        // A fixture recorder: no stream, no writer.
        let mut a = active(Backend::Sck { rec: Some(SckRecorder::fixture()), wants_mov: false, audio: None }, tmp.path().join("b.mp4"), None);
        a.format = RecordingFormat::Mp4;
        engine.install(engine.idle_recorder().unwrap(), a);
        assert_eq!(engine.record_status().state, RecordingState::Active);
        engine.fail_recording_capture("the display went away").unwrap();
        wait_until(|| engine.record_status().state == RecordingState::Finishing);
        assert_eq!(engine.record_status().failure.as_deref(), Some("the capture stream stopped: the display went away"));
        assert!(engine.fail_recording_capture("again").is_err(), "no longer capturing");
        // It captured nothing, so the reap fails, saying why.
        let e = engine.record_reap().unwrap().unwrap_err().to_string();
        assert!(e.contains("no frames were captured") && e.contains("the display went away"), "{e}");
    }

    /// `record_start` checks for a free (not saving) recorder before it
    /// resolves the target, so a busy start never opens a picker.
    #[test]
    fn record_start_checks_the_recorder_before_the_target() {
        let src = include_str!("record.rs");
        let start = src.find("fn start_recording(").unwrap();
        let end = start + src[start..].find("\n    }\n").unwrap();
        let body = &src[start..end];
        let check = body.find("drop(self.free_recorder(wait_for_save)?);").expect("early recorder check");
        assert!(check < body.find("match &req.target").expect("target resolved in start_recording"));
    }

    /// `record_start` must hand its recording to the UI host via `install`
    /// (tested above), not set the slot itself.
    #[test]
    fn record_start_goes_through_install() {
        let src = include_str!("record.rs");
        let start = src.find("fn start_recording(").unwrap();
        let end = start + src[start..].find("\n    }\n").unwrap();
        let body = &src[start..end];
        assert!(body.contains("self.install(g, Active {"), "record_start no longer calls install");
        assert!(!body.contains("*g = Some("), "record_start sets the slot directly");
    }

    #[test]
    fn audio_pass_merges_config_and_request() {
        let mut cfg = RecordingConfig::default();
        let mut req = RecordRequest::default();
        let pass = |cfg: &RecordingConfig, req: &RecordRequest, both| audio_pass(cfg, &cfg.mix, req, both);
        // Default levels, no mixing: the tracks are left as recorded.
        assert_eq!(pass(&cfg, &req, true).unwrap(), None);
        req.mix.ducking_amount_db = Some(20.0);
        assert_eq!(pass(&cfg, &req, true).unwrap(), None, "a duck amount alone changes nothing");
        // Levels without mixing: the separate tracks are leveled.
        cfg.mix.system_audio_gain = 0.5;
        req.mix.microphone_gain = Some(2.0);
        let (p, l) = pass(&cfg, &req, true).unwrap().unwrap();
        assert_eq!(p, AudioPass::Level);
        assert_eq!((l.microphone_gain, l.system_audio_gain, l.ducking), (2.0, 0.5, false));
        // ...but only when the recording has both tracks.
        assert_eq!(pass(&cfg, &req, false).unwrap(), None);
        // The base levels (the menu's) replace the config's.
        let base = AudioMixConfig { system_audio_gain: 0.25, ducking: true, ..Default::default() };
        let (_, l) = audio_pass(&cfg, &base, &req, true).unwrap().unwrap();
        assert_eq!((l.microphone_gain, l.system_audio_gain, l.ducking), (2.0, 0.25, true));
        // Mixing from the request or the config: config levels, request on top.
        req.mix_audio = true;
        let (p, l) = pass(&cfg, &req, true).unwrap().unwrap();
        assert_eq!(p, AudioPass::Mix);
        assert_eq!((l.microphone_gain, l.system_audio_gain, l.ducking), (2.0, 0.5, false));
        assert_eq!(pass(&cfg, &req, false).unwrap().unwrap().0, AudioPass::Mix, "mixing is kept; stop finds one track");
        req.mix_audio = false;
        cfg.mix_audio = true;
        req.mix.ducking = Some(true);
        assert!(pass(&cfg, &req, true).unwrap().unwrap().1.ducking);
        // Mixing runs at default levels too.
        let plain = RecordingConfig { mix_audio: true, ..Default::default() };
        assert_eq!(pass(&plain, &RecordRequest::default(), true).unwrap(), Some((AudioPass::Mix, AudioMixConfig::default())));
        // Out of range is an invalid request when the levels would be used:
        // always for a mix, for leveling when there are two tracks.
        req.mix.microphone_gain = Some(100.0);
        for (mix, both) in [(true, true), (true, false), (false, true)] {
            cfg.mix_audio = mix;
            let e = pass(&cfg, &req, both).unwrap_err();
            assert!(matches!(e.downcast_ref::<BugleError>(), Some(BugleError::Invalid(_))), "{mix} {both}: {e}");
        }
        cfg.mix_audio = false;
        assert_eq!(pass(&cfg, &req, false).unwrap(), None);
    }

    #[test]
    fn bad_config_gain_does_not_block_a_recording_without_both_tracks() {
        // A hand-edited config with an out-of-range gain and no mix_audio:
        // a recording with no audio (or one track) starts as before.
        let cfg = RecordingConfig { mix: AudioMixConfig { microphone_gain: 9.0, ..Default::default() }, ..Default::default() };
        assert!(cfg.mix.validate().is_err());
        assert_eq!(audio_pass(&cfg, &cfg.mix, &RecordRequest::default(), false).unwrap(), None);
    }

    #[test]
    fn recording_levels_default_to_the_config_and_can_be_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let mut engine = engine_in(tmp.path());
        engine.config.recordings.mix.system_audio_gain = 0.5;
        assert_eq!(engine.recording_levels().system_audio_gain, 0.5);
        let set = AudioMixConfig { microphone_gain: 2.0, ducking: true, ..Default::default() };
        engine.set_recording_levels(set);
        assert_eq!(engine.recording_levels(), set);
    }

    use bugle_platform::{audio_track_count, mix_audio_tracks, video_track_count, write_tone_fixture, ToneFixture};

    fn two_tracks_with_video(path: &Path) {
        let f = ToneFixture { tracks: 2, seconds: 1.0, video: true, ..Default::default() };
        write_tone_fixture(path, &f).unwrap();
    }

    fn dir_names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn mixing_in_place_replaces_the_file_and_spares_neighbours() {
        let tmp = tempfile::tempdir().unwrap();
        let rec = tmp.path().join("clip.mp4");
        two_tracks_with_video(&rec);
        // Files that a predictable temp name could have clobbered.
        std::fs::write(tmp.path().join("clip.mix.mp4"), b"keep me").unwrap();
        std::fs::write(tmp.path().join("clip.rec.mix.mp4"), b"keep me too").unwrap();
        assert!(mix_audio_in_place(&rec, AudioPass::Mix, &mix_audio_tracks));
        assert_eq!(audio_track_count(&rec).unwrap(), 1);
        assert_eq!(video_track_count(&rec).unwrap(), 1);
        assert_eq!(std::fs::read(tmp.path().join("clip.mix.mp4")).unwrap(), b"keep me");
        assert_eq!(std::fs::read(tmp.path().join("clip.rec.mix.mp4")).unwrap(), b"keep me too");
        assert_eq!(dir_names(tmp.path()), ["clip.mix.mp4", "clip.mp4", "clip.rec.mix.mp4"]);

        // One track now: nothing to do, file and folder untouched.
        let before = std::fs::read(&rec).unwrap();
        assert!(!mix_audio_in_place(&rec, AudioPass::Mix, &mix_audio_tracks));
        assert_eq!(std::fs::read(&rec).unwrap(), before);
        assert_eq!(dir_names(tmp.path()).len(), 3);
    }

    #[test]
    fn failed_mix_keeps_the_recording() {
        let tmp = tempfile::tempdir().unwrap();
        // A real AVFoundation failure: the track headers are intact but the
        // sample data is cut off (an export has the headers first).
        let rec = tmp.path().join("cut.mp4");
        let source = tempfile::Builder::new().suffix(".mp4").tempfile().unwrap();
        two_tracks_with_video(source.path());
        bugle_platform::export_mp4(source.path(), &rec).unwrap();
        let full = std::fs::read(&rec).unwrap();
        std::fs::write(&rec, &full[..full.len() / 2]).unwrap();
        assert_eq!(audio_track_count(&rec).unwrap(), 2, "fixture must keep its track headers");
        let before = std::fs::read(&rec).unwrap();
        assert!(!mix_audio_in_place(&rec, AudioPass::Mix, &mix_audio_tracks));
        assert_eq!(std::fs::read(&rec).unwrap(), before);
        assert_eq!(dir_names(tmp.path()), ["cut.mp4"]);

        // The mixer reports an error after writing part of its output.
        let rec = tmp.path().join("clip.mp4");
        two_tracks_with_video(&rec);
        let before = std::fs::read(&rec).unwrap();
        let failing = |_: &Path, dst: &Path| -> Result<bool> {
            std::fs::write(dst, b"partial")?;
            bail!("encoder exploded")
        };
        assert!(!mix_audio_in_place(&rec, AudioPass::Mix, &failing));
        assert_eq!(std::fs::read(&rec).unwrap(), before);
        assert_eq!(dir_names(tmp.path()), ["clip.mp4", "cut.mp4"]);

        // The mixer claims success but its output is not a full copy (the
        // video track is missing): rejected before it replaces anything.
        let no_video = |_: &Path, dst: &Path| -> Result<bool> {
            write_tone_fixture(dst, &ToneFixture { tracks: 1, seconds: 1.0, ..Default::default() })?;
            Ok(true)
        };
        assert!(!mix_audio_in_place(&rec, AudioPass::Mix, &no_video));
        assert_eq!(std::fs::read(&rec).unwrap(), before);
        assert_eq!(dir_names(tmp.path()), ["clip.mp4", "cut.mp4"]);
    }

    #[test]
    fn failed_rename_keeps_the_recording() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("rec");
        std::fs::create_dir(&dir).unwrap();
        let rec = dir.join("clip.mp4");
        two_tracks_with_video(&rec);
        let before = std::fs::read(&rec).unwrap();
        // Mix for real, then make the folder read-only so the rename fails.
        let lock = dir.clone();
        let mix_then_lock = move |src: &Path, dst: &Path| -> Result<bool> {
            let r = mix_audio_tracks(src, dst)?;
            std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o555))?;
            Ok(r)
        };
        let replaced = mix_audio_in_place(&rec, AudioPass::Mix, &mix_then_lock);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!replaced);
        assert_eq!(std::fs::read(&rec).unwrap(), before);
        assert_eq!(audio_track_count(&rec).unwrap(), 2);
    }

    #[test]
    fn mov_requests_are_mixed_straight_to_quicktime() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("clip.mov");
        let written = temp_path(&out, "mp4");
        two_tracks_with_video(&written);
        finish_stream_file(&written, &out, true, Some(AudioPass::Mix), &mix_audio_tracks).unwrap();
        assert!(!written.exists());
        assert_eq!(&std::fs::read(&out).unwrap()[4..12], b"ftypqt  ");
        assert_eq!(audio_track_count(&out).unwrap(), 1);
        assert_eq!(video_track_count(&out).unwrap(), 1);

        // A failed mix falls back to the plain remux with both tracks.
        two_tracks_with_video(&written);
        let failing = |_: &Path, _: &Path| -> Result<bool> { bail!("no") };
        finish_stream_file(&written, &out, true, Some(AudioPass::Mix), &failing).unwrap();
        assert!(!written.exists());
        assert_eq!(&std::fs::read(&out).unwrap()[4..12], b"ftypqt  ");
        assert_eq!(audio_track_count(&out).unwrap(), 2);

        // MP4 without mixing: left exactly as written.
        let mp4 = tmp.path().join("plain.mp4");
        two_tracks_with_video(&mp4);
        let before = std::fs::read(&mp4).unwrap();
        finish_stream_file(&mp4, &mp4, false, None, &mix_audio_tracks).unwrap();
        assert_eq!(std::fs::read(&mp4).unwrap(), before);
    }

    #[test]
    fn leveling_keeps_both_tracks_in_mp4_and_mov() {
        let levels = AudioMixConfig { microphone_gain: 0.5, ducking: true, ..Default::default() };
        let level = |src: &Path, dst: &Path| AudioPass::Level.run(src, dst, &levels);
        let tmp = tempfile::tempdir().unwrap();
        let rec = tmp.path().join("clip.mp4");
        two_tracks_with_video(&rec);
        let before = std::fs::read(&rec).unwrap();
        finish_stream_file(&rec, &rec, false, Some(AudioPass::Level), &level).unwrap();
        assert_ne!(std::fs::read(&rec).unwrap(), before, "re-encoded in place");
        assert_eq!(audio_track_count(&rec).unwrap(), 2);
        assert_eq!(video_track_count(&rec).unwrap(), 1);
        assert_eq!(dir_names(tmp.path()), ["clip.mp4"]);

        let out = tmp.path().join("clip.mov");
        let written = temp_path(&out, "mp4");
        two_tracks_with_video(&written);
        finish_stream_file(&written, &out, true, Some(AudioPass::Level), &level).unwrap();
        assert!(!written.exists());
        assert_eq!(&std::fs::read(&out).unwrap()[4..12], b"ftypqt  ");
        assert_eq!(audio_track_count(&out).unwrap(), 2);

        // A leveled copy that lost a track is rejected.
        let before = std::fs::read(&rec).unwrap();
        assert!(!mix_audio_in_place(&rec, AudioPass::Level, &mix_audio_tracks));
        assert_eq!(std::fs::read(&rec).unwrap(), before);
    }

    #[test]
    fn failed_export_keeps_raw_recording_without_temp_name() {
        let tmp = tempfile::tempdir().unwrap();
        let output = tmp.path().join("clip.mp4");
        let raw = temp_path(&output, "mov");
        assert_eq!(raw, tmp.path().join("clip.rec.mov"));
        std::fs::write(&raw, b"movie").unwrap();
        std::fs::write(&output, b"partial").unwrap();
        let e = keep_raw_after_failed_export(&raw, &output, "mov", anyhow!("boom"));
        assert!(format!("{e:#}").contains("clip.mov"));
        assert!(!raw.exists());
        assert!(!output.exists());
        assert_eq!(std::fs::read(tmp.path().join("clip.mov")).unwrap(), b"movie");

        // Another recording of that name is not replaced.
        std::fs::write(&raw, b"second").unwrap();
        let e = keep_raw_after_failed_export(&raw, &output, "mov", anyhow!("boom"));
        assert!(format!("{e:#}").contains("clip 2.mov"), "{e:#}");
        assert_eq!(std::fs::read(tmp.path().join("clip.mov")).unwrap(), b"movie");
        assert_eq!(std::fs::read(tmp.path().join("clip 2.mov")).unwrap(), b"second");

        // An empty temp file is just removed.
        std::fs::remove_file(tmp.path().join("clip.mov")).unwrap();
        std::fs::write(&raw, b"").unwrap();
        keep_raw_after_failed_export(&raw, &output, "mov", anyhow!("boom"));
        assert!(!raw.exists());
        assert!(!tmp.path().join("clip.mov").exists());
    }
}
