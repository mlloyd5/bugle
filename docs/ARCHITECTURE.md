# Architecture

Bugle is a Rust workspace of eight crates (plus `xtask` for packaging), split by subsystem so every feature has
an obvious home.

```
   ┌──────────────┐   ┌──────────────┐   ┌──────────────┐
   │  bugle-app   │   │  bugle-cli   │   │  bugle-api   │  HTTP (axum) + MCP (stdio)
   │ (menu bar)   │   │              │   │              │  (also embedded in bugle-app)
   └──────┬───────┘   └──────┬───────┘   └──────┬───────┘
          └──────────────────┼──────────────────┘
                     ┌──────▼───────┐
                     │ bugle-engine │  Engine: capture, scroll, record, annotate, OCR, AI
                     └┬─────┬─────┬┘
          ┌───────────▼┐  ┌─▼────────┐ ┌▼───────────┐
          │bugle-platform│ │bugle-markup│ │ bugle-ai  │
          │ (ObjC shim) │  │ (renderer) │ │(providers)│
          └───────────┬┘  └─┬────────┘ └┬───────────┘
                      └──────▼───────────▼┘
                          bugle-core  (types, config, history)
```

## Crate by crate

### `bugle-core`
Pure data: `Rect`/`Point`, `CaptureTarget`, `CaptureOptions`, `OcrResult`,
`Transcript` (with SRT/VTT rendering), `MediaItem`/`MediaKind`, the TOML `Config`
(including `SyncConfig`: folder *or* S3 destination, copy/move, kinds, per-kind
`destinations`), filename
templates (`naming`) and the JSON-lines `History`. `Config::load_with_warnings`
also returns a line per unknown section or key (`load_from` logs them), found
with `serde_ignored`; a config Bugle creates is mode 0600. A history line whose id is
already present replaces the earlier record, which is how a moved file or a new
sync URL is stored without rewriting the file. `History::recent`
(the CLI's `bugle history`, the menu, the quick-access panel, the editor's
recent list and the `history` action) hides entries whose file was deleted
outside Bugle, without writing anything, so a file put back from the Trash
reappears with its metadata; `History::all`/`get` (the video editor) still
return them, and a missing file is then reported as such. `History::latest`
(`latest` resolution) is the newest entry whose file exists, or plainly the
newest when none does. Hidden means an absolute path whose parent directory exists (an unmounted
volume keeps its entries), no synced `url`, and older than a minute. Only
`bugle history prune` (the `history_prune` action) tombstones them, also keeping
entries under an empty directory (an offline mount point) and videos whose
subtitle entry stays; it never touches a file, and it re-checks its candidates
under the writer lock. `History::delete` writes a tombstone plus a
`DELETE <id> user <time>` marker (older readers skip it), so a sync that moved
the file meanwhile (`History::record_synced`) leaves a deleted entry deleted,
and removes the moved file when the delete asked for the file, while an entry
pruned mid-move (a plain tombstone) is recorded again. Deleting takes an
explicit id (not `latest`), and never removes a file recorded with a relative
path. Every append first ends a last line that was cut short, and a read skips
a line it cannot parse, bad UTF-8 included. `audio_mix` holds the sample
math for the mixed recording track (per-source gain, ducking, peak limiter),
so it is tested on synthetic buffers without AVFoundation. `events` defines a recording's
pointer/click event track, the `<file>.events.json` sidecar named after the
whole file name (format in the module docs: recorded area in global points,
`move`/`down`/`up` events in points relative to it on the video's timeline,
`cursor_in_video`, `fps`, `area_changed`), with validation, interpolation and
trimming; `MediaItem.events` says where a history item's track is (an effects
edit has none), and `History::delete` removes it with the file.


### `bugle-platform`
A C ABI over an Objective-C shim (`shim/shim.m`, compiled by `build.rs` with the
`cc` crate) plus safe Rust wrappers.

| Function | Framework call |
|---|---|
| `capture_display/area/window` | `SCShareableContent` + `SCScreenshotManager`, fallback `CGDisplayCreateImage` / `CGWindowListCreateImage` |
| `windows`, `displays` | `CGWindowListCopyWindowInfo`, `CGGetActiveDisplayList`; a display's scale is its mode's pixel width over its point width (`CGDisplayModeGetPixelWidth`, `CGDisplayModeGetWidth`) |
| `ocr` | `VNRecognizeTextRequest` (accurate, `usesLanguageCorrection`, `recognitionLanguages`, auto-detect) |
| `register_translation` | `VNTranslationalImageRegistrationRequest` via `VNSequenceRequestHandler` |
| `post_scroll`, `cursor_position` | `CGEventCreateScrollWheelEvent`, `CGEventPost` |
| `mouse_buttons` | `CGEventSourceButtonState` (session state; no permission, nothing posted) |
| `host_time_now`, `SckRecorder::session_start`, `window_frame`, `child_exited` | `CMClockGetHostTimeClock`; the stream recorder's writer session start; `CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow)`; `waitid(WEXITED \| WNOHANG \| WNOWAIT)` (does not reap) |
| `SequentialFrameReader`, `mux_audio` | `AVAssetReader` over a time range (BGRA, presentation order); `AVMutableComposition` (rendered video + source audio range) → passthrough `AVAssetExportSession` |
| `select_rect_blocking`, `select_rect_begin`/`_cancel` | borderless `NSWindow` per screen, dim fill, crosshair, size label; blocking (`[NSApp run]`) or callback-based for a host with its own run loop. `bugle_overlay_window` makes these windows and the picker's from the screen's global frame (`tests/overlay_frames.rs` checks the frames without a second display) |
| `window_pick_begin`/`_highlight`/`_cancel`/`_switch` (`shim/picker.m`) | see-through `NSWindow` per screen with an always-active `NSTrackingArea`; reports pointer moves and the final click/Esc/Space/timeout through a C callback and draws whatever rect the host hands back |
| `select_rect_begin_ex`, `select_rect_switch` | the selection overlay with an optional timeout and a Space "switch" result (not while dragging); a switch from either overlay leaves Bugle active so the other can open at once |
| `pin_image_blocking`, `pin_image_show`, `pin_close_all` | floating borderless window, drag/resize/close; blocking or fire-and-forget; close every open pin. Without a given size: the image's pixels over the screen's scale, made smaller to fit the screen |
| `toast_show`, `toast_hide` | non-activating `NSPanel` with `NSVisualEffectView`, thumbnail + two lines, fades out; taken down at once before a capture or recording |
| `editor_open` (`shim/editor.m`) | markup editor windows, several at once, each named by the `EditorId` `editor_open` returns: toolbar with pull-down menus, canvas in an `NSScrollView` (fit, zoom stops, pinch, ⌘+/⌘−/⌘1/⌘0), multi-line label text field, unsaved-changes sheet; reports input in edited-image pixels through a callback and draws the image (told where the edited image's origin lies in it), overlay primitives and menus it is handed |
| `video_editor_open` (`shim/video_editor.m`) | video editor window: `NSImageView` preview, a timeline view (audio waveform, kept range, in/out handles, struck-out cuts and the cut being marked, playhead, click markers; drags move locally until Rust answers, a click (not a drag) snaps the playhead onto a marker), control bar (play, Set In/Out, Cut/Restore, zoom, click-zoom and preset pop-ups, smoothing check box, Export); reports input as times in seconds through a callback and shows the frame, control state, markers and waveform it is handed (the waveform and the track's place can be read back, for the smoke test) |
| `panel_show` (`shim/panel.m`) | quick-access panels: non-activating, never-key `NSPanel`s, thumbnail, title, a subtitle on one line or wrapped onto two (a long file name keeps its extension; a line break in it sets a message apart from a detail: the message is never cut in the middle, only at its end when two lines are not enough, and the detail is cut or left out first), buttons, close, each named by an id the caller picks; several stack in the corner (newest nearest it) and close up when one goes; `panel_hide_all` / `panel_show_all` take them off screen during a capture; reports clicks through a callback |
| `clipboard_*` | `NSPasteboard` |
| `SckRecorder` (`bugle_sck_record_*`) | `SCStream` (`capturesAudio`, `excludesCurrentProcessAudio`, `showMouseClicks`) → `AVAssetWriter` H.264 + AAC .mp4; `AVCaptureSession` microphone as a second AAC track |
| `export_audio_m4a`, `export_mp4`, `export_mov`, `video_frame`, `media_duration` | `AVAssetExportSession`, `AVAssetImageGenerator` |
| `audio_peaks` | one `AVAssetReaderAudioMixOutput` over every enabled audio track (mono float PCM at 8 kHz), the loudest sample per equal time bucket, stopping at the given duration or when a cancel flag is set (the video editor's waveform; the window sets it on close) |
| `mix_audio_tracks(_with)`, `level_audio_tracks`, `audio_track_count`, `video_track_count` | one `AVAssetReaderAudioMixOutput` per audio track (float PCM) → Rust mix callback (`bugle_core::audio_mix`) → `AVAssetWriter` (one AAC track, or one per source when leveling), video samples copied on their own timescale |
| `export_video`, `video_info`, `video_sync_at`, `VideoFrameReader`, `VideoFrameWriter` | `AVAssetExportSession` with `timeRange`/preset, an `AVMutableVideoComposition` on every re-encode (`frameDuration` + `sourceTrackIDForFrameTiming = kCMPersistentTrackID_Invalid` for a new frame rate), bounded wait + `cancelExport`; `AVSampleCursor` (stored samples, sync sample at a cut); one reusable `AVAssetImageGenerator` (`maximumSize` for scaled previews); `AVAssetWriter` + pixel-buffer adaptor (H.264 or HEVC) |
| `screen_access_*`, `accessibility_trusted` | `CGPreflightScreenCaptureAccess`, `AXIsProcessTrusted` |
| `login_item::{in_app_bundle, status, set_enabled}` | `SMAppService.mainAppService` (`shim/login_item.m`, ServiceManagement) |
| `prompt_text`, `prompt_active`, `prompt_answer` | A non-modal `NSPanel` with a text field and OK/Cancel (`shim/prompt.m`): returns at once and reports the answer through a callback, one prompt at a time (a second open brings the first to the front); the panel maps ⌘A/C/V/X/Z itself (no Edit menu) and hands the focus on like the editors (`bugle_editor_window_closed`) when it closes |
| `notify::{start, state, refresh, post}` | `UNUserNotificationCenter` (`shim/notify.m`, UserNotifications): delegate (banner while active, click opens the file), `requestAuthorizationWithOptions` or `getNotificationSettings`, `addNotificationRequest` with an optional `UNNotificationAttachment` (a PNG copy it consumes); nothing is called outside an app bundle |

Staged writes: every shim writer (the exports, remuxes, audio mix/level,
`mux_audio`, `VideoFrameWriter`) writes into a new hidden
`.bugle-export.XXXXXX` folder (`mkdtemp`) next to its output and renames the
finished file out of it; a failed or cancelled write removes the folder. While
the folder exists the shim holds an exclusive `flock` on a close-on-exec
descriptor of it (tried again for up to ~300 ms if busy), which the kernel
drops when the process exits. A process killed mid-write leaves the folder
behind, and `staging::sweep` removes it: only names matching the pattern
exactly, directly in the swept folder, real directories (never a symlink,
opened `O_NOFOLLOW`) at least a minute old by their own modification time
(younger ones are not even probed, so a sweep cannot take the lock of a
folder whose writer has not locked it yet), whose lock it can take, that the
path still names (device and inode of the locked descriptor, checked before
the contents are read and again just before removal), and which, with
everything directly in them, were untouched for the idle floor. The floor is
15 minutes on a local volume where the lock was taken. A flock only reaches
processes on the same Mac, so on a volume that is not local (`MNT_LOCAL`
unset: a file share another Mac may write to) or that has no flock support,
liveness cannot be checked and the floor is 24 hours; an export there that
stays idle that long could be removed by another Mac's sweep. A lock call
that fails any other way (`ENOLCK`, ...) keeps the folder. A writer that does
not lock (an older build) is protected by the idle floor alone. Every staged
write first sweeps its output's folder (at most once per folder every 10
minutes per process), and `bugle-app`, `bugle serve` and `bugle mcp` sweep
the save folder on a background thread at start. Sweeping never fails a
caller.

Edit leftovers: the video editor (`edit.rs`) works in plain temporary files
beside its output, `.bugle-edit-XXXXXX.<ext>` (`<ext>` is `gif`, `mp4` or
`mov`) and, for a render with effects, `.bugle-edit-XXXXXX.video.<ext>`
(`mp4` or `mov` only) (`tempfile`: six ASCII letters or digits). The edit
reserves each name and removes the empty file at once; a video writer stages
its file and renames it onto the name when done, so it does not exist while
being written, and a GIF is written straight into its name, its time
advancing as it grows. They are removed or renamed when the edit ends. A killed edit
leaves them behind, and `staging::sweep_edits` removes them. The writers
replace these files by renaming over them, so the lock is on the folder:
every edit holds a `staging::EditGuard` (`staging::guard_edit`), which takes
a shared `flock` on its output's folder, from before it creates its first
temporary file until the last is gone. A sweep takes the folder's exclusive lock without
waiting and keeps it while it removes anything, so nothing is removed while
an edit on this Mac that holds the lock works there, and no edit starts
halfway through a sweep. An edit waits up to 2 s for the lock and then goes
ahead without it, protected by its files' times alone: until its guard is
dropped (also on failure or panic), a keep-alive thread sets the time of each
of its temporary files to now once 10 minutes have passed by the wall clock,
checking every 30 s. While the Mac is awake no live edit's file is ever idle
for anywhere near a floor; after a sleep longer than a floor its files look
idle until the keep-alive's next check, at most 30 s after waking, and a sweep
in that window can still remove them. Once the edit is gone (ended, or its
process killed) nothing touches them and they age out as any leftover. The lock is on the
user's folder itself (the save folder, `~/Desktop`, ...) for the length of
the edit: another program's exclusive `flock` on that folder makes edits
wait 2 s and run unlocked, and another program's shared one keeps sweeps
from removing anything there. A sweep removes only names matching the
pattern exactly, directly in the swept folder, that are regular files with a
single link (never a folder, a symlink or a hard-linked file), looked at and
removed relative to the locked folder's descriptor (`fstatat`/`unlinkat`, no
symlink followed), still the same device and inode, still single-link and
still stale just before removal, and untouched for 1 hour on a local volume
where the lock was taken (which also covers an edit by a build that does not
lock), or 24 hours on a volume that is not local or has no flock support.
"Local" is the volume, not whether the folder is mirrored: a folder that a
sync service mirrors to other Macs is a local volume, so an edit on another
Mac is protected there only by the 1 hour floor (as for the export sweep).
The keep-alive matters most for the finished silent render, which the audio
mux only reads, for what can be hours; a locked edit only sets its time once,
when the render is done. The two patterns never overlap: the export sweep ignores edit files
and the edit sweep ignores staging folders. Edit leftovers are swept wherever
export staging folders are (every staged write, the start-up sweep of the
save folder) and before every edit, in its output's folder.

Window shadows: ScreenCaptureKit clips single-window screenshots to the window
bounds, so the shadow path uses `CGWindowListCreateImage` (deprecated but
functional on macOS 26).

Both AppKit overlays must run on the main thread. The CLI calls the blocking
variants directly (each spins `[NSApp run]` and stops it with `[NSApp stop:]`);
the stand-alone servers spawn `bugle select --json` / `bugle pin` helper
processes; `bugle-app` installs an engine `UiHost` that marshals requests from
worker threads onto its already-running loop and uses the `_begin`/`_show`
variants, which never nest a run loop.

### `bugle-markup`
`Annotation` documents (serde) and a renderer. Shapes are rasterised from signed
distance functions so strokes are anti-aliased without a vector library; text uses
`ab_glyph` with a system font (Arial Bold → Helvetica → Geneva), one line per
`text_lines` entry (`\n`, `\r\n`, a lone `\r`, U+2028/U+2029). A label with
characters that font lacks is drawn in Arial Unicode instead (CJK, symbols; no
emoji). The canvas
shadow blurs a one-channel mask with three box blurs (running sums), so its
cost does not grow with the blur radius. `Shape::translate` and
`Annotation::source_origin` (where source pixel (0, 0) lands after crop and
canvas) let an editor keep shapes in original-image pixels.


### `bugle-ai`
`Registry` of named `Provider`s built from `[ai.providers.*]`. Each provider is one
HTTP endpoint (or a local command) and implements the roles its kind supports:

| kind | vision | text | transcribe | wire format |
|---|---|---|---|---|
| `openai` | ✓ | ✓ | ✓ | `/chat/completions`, `/audio/transcriptions` |
| `ollama` | ✓ | ✓ |  | `/api/chat` |
| `anthropic` | ✓ | ✓ |  | `/v1/messages` |
| `whisper_cpp` |  |  | ✓ | `/inference` |
| `command` | ✓ | ✓ | ✓ | a local program's `{output}` file or stdout |

The `openai` kind talks to many servers. Only OpenAI's own host
(`*.api.openai.com`) gets `max_completion_tokens` and the whisper-only check
for transcription; every other server gets `max_tokens` and whatever model
name is configured. A reply that ran out of tokens is an error naming the key
to raise when it holds no text; one that was only cut short is returned with
`truncated = true` and logged. The providers of a config file add to the five
built-in ones, and one of the same name replaces the built-in one as a whole.
`system_prompt` goes with images only.

Adding a provider kind means implementing one of the three traits
(`VisionModel`, `TextModel`, `Transcriber`) in `providers.rs`.

### `bugle-engine`
The orchestration layer. `Engine` owns the config, history, AI registry and the
recorder state machine, and exposes one method per user-facing action:

* `capture` — delay → `grab` (per target) → optional Retina downscale → encode →
  history → clipboard. Images are encoded beside the target and renamed into
  place, as PNG when the size is too large for WebP or JPEG; a capture that
  cannot be saved goes to the clipboard instead. `Engine::output_name` makes
  every recorded path absolute, and `OutputName::reserve` takes a generated name
  with an empty file created in one step, so two captures in the same second
  never share one. The file is freed, if it is still that one, when nothing gets
  written; a recording holds its name from the start, so a crash can leave the
  empty file behind. A path the caller gives replaces what is there.
* `scroll_capture` — grab, post scroll, settle, grab, measure shift (Vision
  registration; row-profile correlation fallback for sticky headers), append the
  new strip, repeat until the frame stops changing.
* `record_start/stop` — GIF: a thread grabbing frames at N fps, encoded on stop;
  at 1 GiB of frames or 10 minutes it stops by itself, with that as
  `MediaItem::failure`.
  Video: `screencapture -v` as a child process, stopped with SIGINT, remuxed to MP4
  with `AVAssetExportSession` passthrough — or, when system audio, `hide_cursor`
  or `cursor_events` is requested (`recordings.backend = "auto"`) or always
  (`"stream"`), the in-process
  ScreenCaptureKit recorder: one `SCStream` delivers screen and system-audio
  sample buffers, `AVAssetWriter` encodes them to H.264 + AAC straight into the
  `.mp4` (a `.mov` request is remuxed afterwards), with a movie fragment every
  10 s, so what a crash leaves plays up to the last one; a finished file is a
  plain MP4 with its index at the end. The microphone is an
  `AVCaptureSession` audio tap written as a second AAC track, retimed to the host
  clock; `export_audio_m4a` mixes both tracks when transcribing. With
  `mix_audio` (`[recordings]`, `--mix-audio`, action argument) a post-pass on the
  finished file folds all audio tracks into one AAC track (a `.mov` request is
  mixed straight to QuickTime); mixing after capture keeps the real-time path
  unchanged (no cross-clock resampling or buffering between two live sources).
  Each track is decoded to 48 kHz stereo float by its own reader and the
  tracks are lined up by presentation time (late starts and gaps become
  silence); `bugle_core::audio_mix::Mixer` then mixes each block. Each of the
  n sources gets a base share of 1/n, so at the default levels the sum cannot
  clip; `microphone_gain` and `system_audio_gain` are linear factors on those
  shares, 1.0 being the default share (track 0 is system audio, track 1 the
  microphone, the order the recorder writes them). With `ducking`, a peak
  detector on the microphone as recorded (before its gain; instant rise,
  60 ms release) decides when it is active, above `ducking_threshold_db`, and
  the system-audio gain follows towards `-ducking_amount_db` with
  `ducking_attack_ms` and back with `ducking_release_ms`; a microphone at gain
  0 never ducks. With every gain at 1 or below the sum is passed through
  untouched; with any gain above 1 a stereo-linked peak limiter (instant
  attack, 100 ms release, ceiling -0.3 dBFS, headroom because decoded AAC can
  overshoot slightly) catches what the gains push past full scale. Levels come
  from `[recordings]` with per-recording overrides (`--mic-gain`,
  `--system-gain`, `--duck` / `--no-duck`, `--duck-amount`; the same names as
  action arguments). Without `mix_audio` the same levels apply to the two
  separate tracks (`AudioPass::Level`): when they change the sources (a gain
  other than 1, or ducking with an audible microphone) the same post-pass
  runs with `separate`, `bugle_core::audio_mix::Leveler` scales each track on
  its own (gain 1 = as recorded, no `1/n` share), ducks track 0 under track 1
  and limits any track above gain 1 on its own, and the shim encodes one AAC
  track per source in order; the checked copy must keep every audio track.
  The audio pumps share one serial queue and pull from per-track queues that
  `process` fills one block at a time. At the default levels the recording
  is left as written. Out-of-range
  `[recordings]` levels are logged when the engine loads the config; starting
  a recording that would use out-of-range levels (config or request) is an
  invalid request: always with `mix_audio`, and for leveling only when the
  recording gets both tracks (`audio_pass` decides after the backend, so a
  bad gain does not block a recording without audio). The levels a recording
  starts from are `Engine::recording_levels`: `[recordings]`, or whatever
  `Engine::set_recording_levels` set since launch. While the stream recorder
  runs, each audio buffer (system audio on the stream's queue, the microphone
  on its capture queue) is also measured before it is written: its peak and
  mean square update a per-source meter in the shim (peak falling at 20 dB/s,
  mean square averaged with a 0.3 s time constant; a buffer's samples count
  for its own duration, so the average decays only over time no buffer
  covers), read without resetting it, so the menu bar and API callers see the
  same values. The ballistics (`bugle_level_add`/`bugle_level_at`) are plain C
  functions that tests drive with explicit times, and a test checks their
  constants against `bugle_core::audio_level`'s. A source whose buffers the
  meter cannot read (big-endian, 24-bit packed, unsigned) is reported absent,
  not silent.
  `SckRecorder::audio_levels` turns them into `bugle_core::audio_level`
  (dBFS, floored at -100), and `record_status` reports them as
  `audio_levels` while the recording is active. The audio is
  re-encoded (a second AAC generation) while video samples and frame times are
  copied. The mix runs during stop, writes a uniquely named hidden copy next to
  the recording (so it needs free space equal to the recording) and replaces the
  file only after checking the copy's tracks and duration; a failed mix logs a
  warning and keeps the two tracks. Asking for it without both sources on the
  stream recorder warns at start. Click highlighting
  uses `screencapture -k` or, on the stream recorder, `SCStreamConfiguration.showMouseClicks`
  (macOS 15+). Timing details live in the shim's
  recorder comment: the writer session opens before the stream starts, a static
  screen's stale first-frame timestamp is clamped, and the last frame is
  re-appended at the stop time so the video track covers the whole recording.
  With `cursor_events` (`event_log.rs`) a thread polls the pointer and the
  button state at 60 Hz from just before the recorder starts and logs changes,
  stamped on the host clock. On stop they are placed on the video's timeline
  by where its time 0 is: the stream recorder's writer session start (the
  same clock), the GIF loop's per-frame grab times (frame `k` shown at
  `k / fps`, so grabs that fall behind are accounted for), or for the system
  recorder (used for event tracks only with `backend = "system"` or without
  ScreenCaptureKit, since `auto` picks the stream recorder for them) an
  estimate: the moment it was interrupted, or exited by itself at its `-V`
  deadline (watched with `waitid(WNOWAIT)`; a child already reaped by its
  owner counts as exited), minus the video track's length. The log stops
  before the file is finalised, and none of it depends on how long that
  takes. Measured against a window flashing at known host times, changes
  appear in the frames this long after the time the track gives them
  (display latency plus up to one frame): stream recorder 19–68 ms (5 runs),
  system recorder stopping itself at `-V` 36–70 ms (10 runs), GIF −27 to
  +11 ms. For a window recording the pointer is logged relative to
  the window's current origin (the recorders follow the window), a resize
  sets `area_changed`, and the system recorder is given `-o` so its frames
  are the window frame without the shadow. `hide_cursor` sets
  `showsCursor = NO` on the stream recorder (chosen for it in `auto`) and the
  GIF grabs, and implies the track; the system recorder cannot hide the
  pointer (it draws it without `-C`), so the track then says
  `cursor_in_video`.
* `edit` (`edit.rs`) — trims a recording (`start`/`end` seconds, negative from
  the end, measured on the video track), removes `cuts` inside that range and
  exports it with a preset. `resolve_segments` turns range and cuts into the
  kept parts (sorted, merged, parts under 10 ms dropped, at least 0.05 s in
  all); every pipeline plays them back to back. Video → video is one
  `AVAssetExportSession` over the time range, audio kept; several parts are
  first spliced into an `AVMutableComposition` (video and each enabled audio
  track, range by range), which is exported whole.
  `original` copies samples only when every part starts on a sync sample
  (checked with an `AVSampleCursor`); otherwise it re-encodes, because a
  copied cut between keyframes keeps the frames back to the previous keyframe in the file
  behind an edit list. `lossless` always copies and says so. Every re-encode
  renders through a video composition, which stores only frames inside the
  range (an export without one also starts at the earlier keyframe) and is how
  `fps` resamples. `high`/`hevc` keep the source size, `1080p`/`720p`/`540p`
  fit a box (never upscaling). Exports are cancelled after 120 s + 10 s per
  second of output, and an engine runs at most two edits at once. Video → GIF
  decodes frames exactly (zero tolerance, so the cut never bleeds to a keyframe
  outside it) in the middle of each output frame interval, holding the last
  frame if the track ends early. Resampling lays the output frames over the
  joined parts (`segment_samples`) and maps each back to the source time it
  shows. GIF sources are streamed twice (timeline, then
  frames) under decoder size/allocation limits, never held whole: GIF → GIF is
  a frame-exact cut (edge delays shortened; a frame a cut splits is written
  once per part it shows in) unless a rate is given; GIF → video
  resamples to a constant rate for `AVAssetWriter` (HEVC for `hevc`). GIF delays
  are written in centiseconds with the rounding error carried forward (minimum
  2 cs), and the recorded duration is what was written. The `gif` preset uses
  `recordings.gif_frame_rate` for video sources and keeps a GIF source's timing;
  both are scaled to `gif_max_size`. Output is written to a temp file beside the
  target (extension corrected to the container) and renamed, then added to
  history, with the source as `parent` when it is a history item.
  `zoom` and `smooth_cursor` (`cursor_fx.rs`) use the source's event track:
  clicks inside the recorded area (8 pt margin), except one in the last 0.3 s
  (the click that stopped the recording), become zoom segments (ease in so the view is fully zoomed at the
  click, hold 1.5 s past the last click of a run, ease out; a click before
  the view is back at 1x joins the run and the view pans to it, arriving as
  it happens), the visible rect keeps the frame's aspect and stays inside it,
  `click_zooms` set single clicks' levels by their time (nearest click within
  0.05 s, else refused; 1 leaves a click out; without `zoom` only these
  clicks zoom) and the level changes along with each pan within a run,
  and frames are cropped and scaled with a fixed-point bilinear sampler
  (taps computed once per row and column; frames with nothing to apply pass
  through without a copy). Smoothing
  resamples the pointer path at 120 Hz and convolves it with a centred
  Gaussian (σ 0.1 s, so no lag), blending back to the raw path around each
  click; the pointer is drawn as an anti-aliased signed-distance arrow,
  scaled with the zoom. Positions map to pixels by the frame size over the
  area size, so any preset works. Video → video renders through
  `SequentialFrameReader` → effects → `VideoFrameWriter` (each output frame
  shows the source frame on screen at its midpoint; one reader per kept
  part) at the requested rate, else the recording's (`fps` in the track), else the nominal rate but at
  least 30 and at most 60 (variable-rate stream recordings of a still screen
  store a few frames a second); `original`/`high` encode H.264, `hevc` HEVC.
  Reader and writer are tagged BT.709 so small frames do not shift colour
  from one generation to the next. Rendering is cancelled on the export
  deadline, and `mux_audio_ranges` copies the source's audio tracks over the
  same parts back in untouched; the GIF pipelines apply the effects to the
  frames they already decode. Effects are computed on the source timeline, so
  a cut changes no zoom or pointer frame it keeps. A plain edit of a
  recording with a track writes the trimmed track (`EventTrack::spliced` over
  the parts) next to its output; an effects edit removes any stale track of
  its output's name. A track whose window was resized is refused.
  `Engine::edit_source` opens a video or GIF for the menu-bar app's video
  editor: its `VideoInfo` (for a GIF: canvas, mean rate and length from the
  frame headers, without decoding pixels), its track, `check` (the edit's own range, cut and option
  checks) and `effects` (the `Effects` the edit would build, from the same function),
  and `PreviewFrames`, an exact-time frame reader that decodes scaled-down
  frames and applies those effects, so the preview is the export's code. A
  GIF's preview frames are decoded once on the preview thread, scaled to the
  preview box, and looked up by start time; to stay within 256 MB they are
  scaled down to a 640 px long edge at most, then thinned to every n-th frame.
* `ocr` (Apple Vision or an AI provider, per request or `[ocr] engine`), `describe` (images or sampled video frames), `transcribe`
  (extracts the audio track first), `subtitles`, `annotate`, `pin`, `select_area`.
* `sync` (`sync.rs`) — runs after every successful save (`save_image`, so
  screenshots, scrolling captures and annotation output; `record_stop`) for the
  kinds listed in `[sync]` (or given their own `[sync.destinations.<kind>]`),
  right after the item is written to history (which the step then updates), on
  the caller's thread. The destination and mode are resolved
  per kind, falling back to the default. A folder destination copies or moves
  the file (unique name on collision; a move updates the item's path), by way of
  a hidden `.bugle-sync-*` file beside it and a rename, so a failed copy leaves
  nothing under the real name. An S3
  destination takes the credentials from the named environment variables, or
  from `access_key` / `secret_key` in its table when those are not both set,
  hand-rolls an AWS SigV4 `Authorization` header with `ring` (HMAC-SHA256,
  verified against the AWS test vectors) and talks path-style through `reqwest`
  on a throw-away single-thread runtime, so it works from the CLI's runtime, the
  servers' blocking pool and the app's worker thread alike. Bodies stream from
  disk in 256 KiB reads with a signed `Content-Length`: one `PUT` below
  `multipart_threshold_mb`, otherwise create / upload-part / complete, each
  request signed afresh, with a deadline scaled to its body, and retried with
  capped jittered backoff (5xx, 429, `RequestTimeout`, transport errors, a 200
  carrying `<Error>`; `Retry-After` honoured). A retried complete that meets
  `NoSuchUpload` checks the object with `HEAD`; a failure, or a file that changed
  size, aborts the upload. Error bodies are cut down to `Code` / `Message`. The
  name the copy got is kept in `MediaItem.synced_as`; a video's `.srt` / `.vtt`
  sidecars go to the video's destination (or the `subtitle` entry) under that
  stem (`clip 2.mp4` → `clip 2.srt`), replacing only a sidecar Bugle wrote for
  that video, and `subtitles` written later follow a synced video. A video's
  cursor event track goes along under `<synced name>.events.json` (a move
  updates `MediaItem.events`). Tests check
  the signer against the published AWS vectors and drive the S3 path against an
  in-process axum mock that checks signatures, part order and sizes, ETags and
  aborts. The object URL lands in `MediaItem.url` and on the clipboard when
  `general.copy_to_clipboard` is off. A failed sync is logged and never fails the
  capture; `sync_media` (CLI `bugle sync`, action `sync`, menu *Sync Latest*)
  syncs on demand regardless of `enabled`/`kinds` and updates history.

### `bugle-api`
`actions::catalog()` is the single list of tools with JSON schemas;
`actions::run()` dispatches by name. `http.rs` maps them to `POST /v1/actions/{name}`
plus REST aliases and serves `/v1/openapi.json`; `mcp.rs` is a newline-delimited
JSON-RPC server implementing `initialize`, `ping`, `tools/list`, `tools/call`.
Both protocols need an object as the result, so an action that returns a list
(`list_windows`, `history`…) goes out as `{"result": [...]}`
(`actions::into_object`): in the HTTP body and in MCP's `structuredContent`.
MCP's text block keeps the bare JSON.

### `bugle-cli`
Clap front end. Runs the tokio runtime on the main thread so AppKit overlays work.
The non-blocking overlays (window picker, switchable area selection) need an
event loop that the caller can step out of, so `pick::run_blocking` bootstraps
`NSApplication` once (`app_bootstrap`: accessory policy, `finishLaunching`)
and pumps `run_loop_once` in 50 ms slices until the session answers. That is
what `pick_window` targets (`bugle capture pick-window`) and, with
`[screenshots] window_picker`, the Space toggle of every interactive selection
(`Engine::select_area_or_window`: `bugle capture`, `bugle scroll`, `bugle
record start`) use; off the main thread it refuses with `NoUiHost`.

### `bugle-app`
The menu-bar app. `tao` owns the main thread and the AppKit run loop (activation
policy *accessory*, so no Dock icon); `tray-icon`/`muda` build the `NSStatusItem`
and its `NSMenu`; `global-hotkey` registers Carbon `RegisterEventHotKey` bindings
from `[hotkeys]`. A second copy of the bundle, from wherever it runs, says that
Bugle is already running and ends (`instance.rs`; the smoke test and unbundled
binaries skip this); opening the running copy again shows where its icon is
(`Event::Reopen`). One table (`commands::MENU`) lists every menu row; the menu is
built by walking it and `[hotkeys]` keys are resolved against its names, so every
item is bindable and the two cannot drift. Unknown keys, unparsable or duplicate
combinations and bindings the OS refuses are logged, summarised in one toast and
skipped. Menu and hotkey events are forwarded to the loop as user events.
*Recent Captures* is rebuilt when the history file changes or when
`recent_probe.rs` finds a row stale: every 2 s a background thread checks each
file on show, on any volume, on a thread of its own, so a hung external or
network volume delays only its own files. Stale means `looks_deleted` (the
rebuild hides it) or existence differing from the row's enabled state (an
uploaded item deleted locally, a drive unplugged or back). A drive unplugged
together with its mount point leaves its files listed, disabled.
*Capture Window* and *Record Window* open the window picker (`picker.rs`): the main thread snapshots
the on-screen window list, shows the shim's overlay and, on every pointer move,
asks `window_at` — a pure function over the z-ordered list that skips Bugle's
own windows, non-zero layers, fully transparent (alpha 0), off-screen and
sub-50-point windows — which window to highlight. A click captures that window
by id after a 150 ms settle; Esc, a right click, Bugle losing active status (Esc
only arrives while it is active) or the 30-second timeout cancel. A request the
main thread reaches more than 3 s late is refused, and every refusal reaches
the worker with its reason (a typed `BugleError::Busy`, HTTP 409, when retrying
can help). The picker and the area selection refuse to open over each other,
and one gate (`picker.rs`) is held for a whole pick session and by
`UiHost::select_area`: a second pick is refused rather than queued, and nothing
can open in the gap between two overlays of a session. API picks are also
refused for 3 s after the user dismissed one. Space switches between them: a pick *session* is a small
state machine (`picker::Session`, unit-tested without a screen) that starts in
either mode, flips on each switch and answers with a window or a rect; the
main thread opens the next overlay from the previous one's final callback.
*Capture Area*, *Capture Window* and the three *Record* items run through it;
each picker turn keeps the 30 s timeout and a whole session closes after two
minutes (an area phase never times out mid-drag). A switch leaves Bugle active
for the next overlay; if none follows, the session deactivates Bugle itself. `[screenshots] window_picker = false` restores the immediate
front-most capture (and plain area selection). *Scrolling Capture* runs
through the same session (starting in the area selection); a picked window
scrolls the part of its frame on the display it overlaps most
(`pick::picked_rect`); a pick does not raise the window, so `pick::scroll_rect`
refuses one that another window partly covers. The session itself (`Session`, `window_at`, `begin`)
lives in `bugle_engine::pick`, so the CLI can run it too; `picker.rs` keeps the
app's side (the gate, the cool-down and the worker's `pick`).
`UiHost::pick_window` offers the picker (without the switch) to API callers:
the `pick_window` target kind of `capture` and `record_start` goes through it,
and an engine with neither a host nor in-process overlays (`bugle serve`,
`bugle mcp`) refuses that target up front with
`BugleError::NoUiHost` (HTTP 503) before any permission prompt.
Engine actions run on one worker thread so the menu never blocks; when an action
needs the crosshair overlay or a pin window, the engine's `UiHost` (implemented
here) sends a request to the main thread and blocks the worker on a channel until
the overlay calls back. The agent API can be started from the menu on a tokio
runtime thread (`http::serve_with_shutdown`; each start is numbered, so an old
server that ends late does not take a new one down) and shares the same `Engine`, so API
callers get the in-app overlay too. Feedback is a transient toast (`toast_show`)
plus the shutter sound; the status item title shows `● m:ss` while recording,
in the system font with monospaced digits (`status_item_mono_digits`, which
changes only the button's font, so its colouring is the system's and the
item keeps one width as the seconds count; the button's own font is back
when the recording ends).
With audio levels in the record status, `level_meter.rs` appends one block
glyph per source to that title (`▁`..`▇`, which the system font draws at one
advance; the wider full block `█` is left out so a peak does not widen the
item) and inserts a disabled line per source under
*Stop Recording*: the source's name in the menu font, then a gauge
(`audio_level::meter_gauge`: bar, `!` near full scale, peak dB or `silent`)
of a fixed number of characters in Menlo at the same size, set as an
attributed title with no colour of its own, so AppKit colours it for the
disabled item (`menu_title_mono_tail`, `shim/status_menu.m`). Menlo rather
than the monospaced system font, which has no `▮`/`▯`: with it CoreText
would draw the bar cells from a fallback font of its own choosing (the
monospaced system font is used only if Menlo is missing). The menu font's
digits are proportional and `silent` is narrower than a dB value, so plain
text would resize the open menu as the level moves; the monospaced gauge
draws at one width at every level (a `bugle-platform` unit test measures
it). While a recording reports levels, the event
loop wakes every 100 ms instead of every second to redraw them, and the title
and recording entries are set only when they change. The redraw goes on while
the status menu is open. That rests on tao 0.37's source: its wake-up timer,
its run-loop observers and its event-proxy source are all registered in
`kCFRunLoopCommonModes`, which includes the `NSEventTrackingRunLoopMode` the
menu tracks in, and a click on the status item opens the menu from
NSApplication's event dispatch, outside the event-loop handler, so the
handler keeps running during tracking. `--smoke-test` measures something
consistent with it on a real recording (`meter_smoke.rs`, run next to last): about
2 s of a 320×200 corner of the main display with system audio, a quiet
`afplay` sound for the meter to show, and the record status polled for
levels in -100..0 dBFS. Once the app shows the recording, the status menu is
opened as a click opens it (`status_menu_probe`, `shim/status_menu.m`) for
1.5 s. The probe reads the open menu once and then closes it, so its own
timers wake the run loop only twice. The app logs each meter redraw
(`level_meter::watch`), and the step requires more redraws while the menu is
open than the probe's wake-ups, meter lines and title glyphs that move with
the sound, and an open menu that shows what the app last set. It then checks
that the stopped file has video and audio and that no temporary file is left
beside it. The step is skipped when `[sync]` would copy or upload a video,
records the microphone only with `BUGLE_SMOKE_MICROPHONE=1`, and removes the
recording even after a failure. A recording started or stopped behind the
app's back through the app's own Agent API shows in the menu bar straight
away: the engine calls `UiHost::recording_changed` on every start and stop
(twice for a stop: once the slot is free, again once the file is
finalised), which `bugle-app` turns into a `RecordingChanged` event on its
loop. The step requires that event to be handled and the status item to
switch by 500 ms after the call that starts the recording returns, and
likewise for the stop (both usually happen during the call). `bugle mcp`, `bugle serve` and
`bugle record` are separate processes with their own engine and no UI host; their recordings reach
the app through recording-state files (`bugle_engine::record::marker`). On the same
`recording_changed` path, every engine writes `<pid>.json` (pid, the process's start time from
`proc_pidinfo`, recording start, format, output, `max_seconds`) into `live-recordings/` next to
the history file while a recording is in its slot and capturing, by writing a temp file and
renaming it, and removes it once the slot is free. A recording that stops by itself keeps its slot
until someone stops or reaps it, and `bugle serve` / `bugle mcp` have no reaper (they wait for the
client's `record_stop`), so each published file gets a watchdog thread that checks once a second
(`marker::WATCH_INTERVAL`) the signals `Backend::stopped_by_itself` uses that work without the
recorder lock (the `max_seconds` deadline, the GIF loop's capture-done flag, which its length and
memory caps set, the system recorder's exit via `child_exited`, and the stream recorder's
`SckStopProbe`) and removes the file once the recorder stopped; the next sync cancels it, so an
old watchdog never removes a newer recording's file. The stream recorder's probe is a small
`BugleSckStopState` object the recorder owns and a probe retains, so it is read without the
recorder: it is set when capture stops at the `max_seconds` auto-stop, when the `SCStream`
delegate's `didStopWithError` reports a stop nobody asked for (permission revoked, display or
window gone; `SCStreamErrorUserStopped`, the system's own screen-sharing control, is worded as
stopped by the user), and when the `AVAssetWriter` is seen to have failed (checked at the top of
every sample buffer, so an idle static screen or inputs that stay not-ready still notice it), the
last two with a reason. Those two also fix the recording's end at the failure and `dispatch_async`
a teardown (`stopCapture`, weak like the `max_seconds` timer) onto a global queue, never on the
sample or delegate queue, where it would block under the recorder's lock: the microphone session
stops at once, a stream that stopped by itself is not stopped again, and a later stop finds
capture already ended, so the last frame is padded only up to the failure. The engine's own status
then turns `Finishing` with that reason in `RecordingStatus::failure`, the app reaps it as it does
an auto-stop (logged as a warning, with a *Recording stopped early* notice that gives the reason and
opens the file, also when a Stop from the menu took it first; a reap that could not finalise it toasts
the error), and `bugle record
start` stops waiting and finalises it. After
a stream stop the file keeps what was captured and the media record carries the reason in
`MediaItem::failure` (so a `record_stop` after the app's reap still sees it, and history keeps it);
with nothing captured the error says "no frames were captured (<why>)". After a writer failure
the shim's stop fails with "recording failed: <cause>" and the file is removed, as before. Tests
drive these paths with a shim fixture recorder that has no stream (`SckRecorder::fixture`): a
simulated `didStopWithError` (also with the user-stopped code), and a writer that failed to
start plus an idle screen buffer. Each process only writes and removes its own file, so two recording processes never
overwrite each other. On each housekeeping tick (about once a second, already running for the
timer) the app lists that folder (`marker::scan`): it skips its own pid, shows the oldest recording
whose owner is still running (pid alive *and* the same process start time, so a reused pid does
not count; a running pid whose start time the app may not read, such as root's under `sudo bugle
record`, is trusted), and removes files whose process is gone (crashed or killed). A start, stop,
self-stop or crash therefore shows within about one to two seconds (a tick, plus a watchdog
interval for a self-stop). A file that does not parse is skipped, and removed only once its pid is
gone. `recording_view::view` maps the app's own status and those
files to the status item and menu: its own recording wins; another process's shows `● m:ss`
(wall-clock time since its start, the only clock processes share, clamped to its `max_seconds`) with the Stop entry disabled and labelled *Recording in another
Bugle process (pid N)*, since the app cannot stop it safely (a signal would quit `bugle serve` or
`bugle mcp`); the Stop hotkey then says so in a toast. A polling tick was chosen over a
distributed notification or a file watch: the app already wakes once a second, one directory
listing is negligible, and nothing new runs in the shim or listens. The smoke test's
"other process recording" step writes such a file for a stand-in `sleep` process, checks the
app finds it and shows another process's recording within 3 s, kills the process and checks the
app drops it and the file goes. Unless the config names a `history_path`, the smoke run keeps its
history and recording-state folder in a folder of its own under `$TMPDIR`, removed at exit. A recording that stops by itself at an Agent API request's
`max_seconds` is noticed on the housekeeping tick (about once a second):
the app finalises it on a short-lived thread with `Engine::record_reap`,
which announces it like a stop, and the next `record_stop` still returns
its media record, or its finalisation error unchanged (typed, so the API
maps it as for a failed stop), until another recording starts, for up to
10 minutes. `Engine::recording_finishing` is true for any recording that has
left the recorder but is not saved, added to history and synced yet, however
it was stopped. Quitting while that (or a reap's `recording_saving`) is so
says it in a toast and goes on once it is saved (`App::quit_once_saved`). A
logout, restart or quit from outside, which reaches only `LoopDestroyed`,
stops and saves a running recording there and waits up to a minute for that
and for a save under way (`App::finish_recordings`). Quit is refused while a
markup editor has unsaved annotations, a video editor has changes that were not
exported, or a video export runs. A *Record* chosen while the app's own Stop is
still saving is held (`App::record_next`) and sent once that is done and any
waiting settings are in effect; Quit drops it. A recording that lacks something
it was to have (system audio, a refused microphone) says so in
`Engine::recording_warning` and `MediaItem::warning`, and the app shows it
(`recording_view::missing_notice`). An API
`record_start` while a recording that stopped by itself is being saved
(`Engine::record_reap`) fails at once with `BugleError::Busy` (HTTP 409); after
a normal Stop it starts at once, alongside the save, and a held *Record* then
gives way with a toast. The menu's
own Record items instead wait for the save before opening the picker
(`Engine::wait_for_recording_save`) and start with
`Engine::record_start_after_save`, so a selection is never discarded.
While the engine saves a recording, stopped by the user or by itself
(`Engine::recording_finishing`, `Engine::recording_saving`; its status reads
idle meanwhile) `recording_view::view` shows *Saving…* as the status item's title
and *Saving the previous recording…* in the disabled Stop entry; once a
Record waits for that save (the app's `record_running`, set when it hands a
Record to the worker and cleared on its `Done`, whether it started, failed or
was cancelled), the entry reads *Saving, then the new recording…* and the
three Record entries are disabled (`RecordingView::saving_label`). A Record
hotkey toasts *Saving the previous recording; the new one starts once it is
saved* (`RecordingView::saving_note`) only when a Record already waits, and
is not queued (one Record at a time waits); during a plain save it is
accepted and becomes the waiting Record. A Stop hotkey toasts *Saving the
previous recording…* during a plain save, the longer sentence while a Record
waits. `recording_view::command` makes these choices, from the view. The
reap thread sends a `RecordingChanged` once `record_reap` returns (the
engine's own announcements come while it still saves), so the state clears
as soon as the file is written or failed.
`recording_view::reaped` decides what the user hears about it, and about a
recording stopped from the menu: a *Recording stopped early* notice (the
reason without the title's "the capture stream stopped", then the file name,
which the panel leaves out when the reason needs both lines; clicking opens the file) when `MediaItem::failure`
is set; otherwise the usual *Recording saved* notice for a recording the
app's own worker started (a menu GIF at its cap, or a system-recorder video
that exited), and nothing for an Agent API caller's recording that stopped
at its `max_seconds` (that caller collects it). Both go to the quick-access
panel or a toast, as a Stop's notice does. With `AppEvent::RecordStarted`,
sent before the Record action's `Done`, the worker tells the app which
recording it started: its file and start time
(`recording_view::OwnRecording`, from the status the start returned). The
app keeps it while the engine's status shows that same file and start
(`recording_view::still_own`, checked on each recording change and tick and
when a reap begins, before the reap, so a `[sync]` that moves the saved file
does not matter), and forgets it once the engine no longer holds it (the
app's own Stop or an Agent API `record_stop` took it, or a `record_start`
finalised it and started another, even one to the same file), when it
begins to reap it, and in any case when its Stop action finishes.
A reap that could not finalise the recording gets an error toast
(`recording_view::reap_failed`: *Recording failed: <why>*, unless the error
already says "recording failed"). The
app's own recording wins over its save, and its save over another process's
recording (the app never waits for those). (The
busy answer covers the reap only: a start that finds an auto-stopped
recording not yet reaped still finalises it itself first.) The smoke test's
"saving" step (`saving_smoke.rs`, run after the level-meter step) records a
320×200 corner without audio with a `max_seconds` of 1.5 s, lets the app reap
it, and holds the save open once the file is written
(`Engine::hold_recording_save`, a lock only the smoke test takes, which the
reap reads before `saving` clears; uncontended otherwise): the status item
must read *Saving…* with the Stop entry disabled and the Record entries
enabled; after *Record Video* from the menu, the longer entry text with the
Record entries disabled; once released, the waiting Record opens its
selection (cancelled by the step), and the status item and menu go back to
idle (no title in the button's own font, *Stop Recording* disabled, Record
enabled). The recording is checked to be a readable movie and removed.
The "reap notices" step after it (`reap_smoke.rs`) makes the three notices
show, each checked against what `App::on_reaped` notes it showed (how, title
and subtitle) and found on screen (a window of the panel or toast that was
not on screen before the case; a hidden panel is not), then closed or waited
out: *Recording saved (Ns)* for the app's own recording (a 1.5 s
`max_seconds` recording that the step then reports as started by the worker,
with the `RecordStarted` and `Done` the worker sends after *Record Video*; the app's own
recordings stop by themselves only at a GIF's cap, which takes ten minutes);
*Recording stopped early* for one whose capture fails after a second
(`Engine::fail_recording_capture`, used only by the smoke test: it stops the
running stream and hands the recorder the error, as ScreenCaptureKit does
when the display goes away), with what was captured kept as a readable movie;
and the *Recording failed: no frames were captured* error toast for a GIF
with a `max_seconds` of 0, which stops before its first frame (also what
`record_stop` then returns). The notices are noted for the step only while
it runs.
Quick-access panels, like toasts, are let into screen captures while the
smoke test takes screenshots (`smoke_shots.rs`). Each shot lists this app's
toasts and panels on screen as it is taken, told by the window numbers the
shim noted when it showed them (`bugle_notice_windows`; level and size
would also match the status item's own window on macOS 15 and earlier), and
one that is not the notice the shot is about fails the run. The markup
editor, video editor and input steps save or export (and so show a panel)
only with `BUGLE_SMOKE_SAVE`; in every smoke run, with or without
screenshots, each of them ends with `quick_panel::smoke_clear`, which closes
the panels left up (again every half second while anything is up) and waits
until no toast or panel of the app is on screen, failing the run if one is
still there after 7 s, rather than leaving them up for their timeout. The
reap-notice step takes its own notices down (each panel closed, each toast
waited out, the last one too), so the pictures of the *Open at Login* step
after it show none. The run ends by quitting while a recording's save is held
(`saving_smoke::quit_while_saving`): the app must still be there 1.5 s later,
quit by itself once the save is let go, and leave a readable movie
(`saving_smoke::on_exit`, which removes it).
A Record that started shows no notice (the status item counts, and the notice
could be in the picture), unless `[recordings] microphone` is on and macOS
refuses the microphone (`recording_view::microphone_notice`). A command dropped
because the worker is busy gets a toast (`recording_view::busy_note`), except
right after the first press, during a scrolling capture and while a recording
starts.
When the process runs from `Bugle.app`, an *Open at Login* check item
(`login.rs`) registers the bundle with `SMAppService`. Its check mark is
re-read on the periodic tick (every 5 s) and set only for an enabled item; a
pending approval is shown in the title, and clicking it then opens System
Settings → Login Items. From a disk image or a translocated path
(`login_item::in_temporary_location`) a click only asks to move the app
first, since the login item would point there. The smoke test's last step
before it quits (`login_smoke.rs`) registers and
unregisters it, only with `BUGLE_SMOKE_LOGIN_ITEM=1` (set by the `smoke-vm`
guest script), only in a virtual machine (`login_item::virtual_machine`,
`sysctl kern.hv_vmm_present`; never on a physical Mac, even with the variable
set), from a bundle, and when macOS reports the bundle `NotRegistered` or
`NotFound` (`login_smoke::gate`, unit-tested). It asks the main thread (an
`AppEvent::LoginItem`) to run `LoginMenu::toggle`, as a click does but without
the menu event (no toast, no flip of the mark by the menu), after re-reading
that the status still says not registered, and reads back the status and the
item's check mark and title from one read; a status still `RequiresApproval` is re-read for up to
3 s, and either `Enabled` or `RequiresApproval` passes (the log says which).
It then opens the status menu with the probe, whose sample also lists each
item's check mark, and checks the entry there. Unregistering is a second
toggle when enabled, else `login_item::set_enabled(false)` (a click on an
item awaiting approval only opens System Settings), followed by the same
checks for `NotRegistered` or `NotFound`. After a failed check or a panic the
step unregisters before it returns, or reports that it could not. A request
the step stopped waiting for (10 s) is marked cancelled and dropped by the
main thread; and while the step may have registered, the event loop's
`LoopDestroyed` unregisters (`login_smoke::on_exit`), which covers a quit
during the step. A process killed outright leaves the item registered.
`smoke-vm` fails a run whose log shows the step skipped or not
registering. In the macOS 26 guest an ad-hoc signed bundle goes from `NotFound`
to `Enabled` on the first toggle and back to `NotRegistered`. The *Audio Levels* submenu (`audio_menu.rs`) offers
level presets for the microphone and system audio, a ducking toggle and
ducking-amount presets in dB, each list ending in *Custom…*, which asks for a
free-form value in a prompt (`bugle_platform::prompt_text`, a small panel
with a text field in `shim/prompt.m`; percent 0 to 800 or dB 0 to 60, kept
to one decimal, anything else refused with a toast); a value that is not a
preset checks *Custom (value)…*. The prompt is not modal: `on_menu` opens it
and returns, and the answer arrives later as an `AppEvent::AudioPrompt`, so
hotkeys (Stop Recording too), menu clicks and worker results go on while it
is open; clicking *Custom…* again brings the open prompt to the front.
`--smoke-test` clicks the microphone's *Custom…* twice, checks one prompt
opened, cancels it (nothing is saved) and checks Bugle let go of the focus;
its input pass (below) also types into a prompt of its own, whose answer goes
nowhere. Return in the field answers OK through the field's delegate
(`insertNewline:`), a hardening: a synthetic Return key-down sent while the
field is editing goes to the field editor, which only ends editing, and the
default button is never pressed (observed with synthetic delivery and
reproduced on a bare panel; a hardware Return was not checked). A
change applies to the next recordings, from the menu, hotkeys or the in-app
API alike (`Engine::set_recording_levels`), and is written back to
`[recordings]` by the shared config writer (below). Levels need both a microphone and a system-audio
track; when `[recordings]` (microphone, system_audio, backend) or the macOS
version rule that out, a disabled first line says what is missing. With `[general] system_notifications`,
`notifications.rs` also posts to Notification Center from `App::toast` /
`toast_error` and from `on_done` when the quick-access panel takes the
toast's place (direct `toast_show` feedback to panel and editor clicks does
not post). Authorization is requested once at launch from the bundle; the
shim always takes the state from `getNotificationSettings` (a refusal often
arrives as an error, not a plain "no"), and until it is "authorized" (or
when unbundled or switched off) only the in-app feedback shows. While not
authorized, the 1 s tick re-reads the setting every 5 s without prompting.
`--smoke-test` with the switch on only reads the setting and never prompts;
with it off it does not touch the framework; test binaries are never bundles.
A notice with a thumbnail (the toast's PNG, already downscaled to 112 px)
carries it as a `UNNotificationAttachment`. The notification center moves an
attachment's file into its own store, so `notifications::post` writes a
throwaway copy into `$TMPDIR/bugle-notification-thumbnails/` and hands that
over, and only once authorized. The shim removes the copy when the request
completes, delivered or not (a no-op when the center moved it), or as soon as
the attachment fails; `post` removes it when the shim skips the post. As a
backstop each post sweeps copies older than 10 minutes, and every launch sweeps
all of them, whatever the switch.

**Settings and first run.** *Settings…* opens one native window whose
content is data: `settings.rs` turns the config and what macOS reports
(permissions, login item, enabled system shortcuts) into JSON, the shim
(`shim/settings.m`) draws it with standard controls and reports what the user
does as (row id, value) pairs, and `settings.rs` maps those to edits of config
keys. Neither side keeps settings of its own: the file is written, read back and
shown. All writes (this window, *Audio Levels*, the Agent API token) go through
`config_edit::set`: only the given keys change, comments stay, the result must
load as a `Config` before it replaces the file (through a temp file and a
rename, following a symlink), a missing file starts as `config.example.toml`,
and a file Bugle creates, or puts a token in, is readable by its owner only.
`settings_window.rs` puts a changed config into effect, whether the window
or a text editor changed it (the 1 s tick compares the file's time and size,
and reads it once two ticks saw the same, not halfway through a save):
it builds a new `Engine` and swaps it in, together with what the app had taken
from the old config. The worker gets the engine with each action. While the
old engine holds a recording, a save or a capture, or serves the Agent API, the
swap waits and the window says what for; hotkeys never wait. *Relaunch Bugle*
starts a shell that waits for this process to end and opens the app again
(`relaunch.rs`), by its bundle identifier when it was moved meanwhile; it is
refused, with the reason, during a recording, save, capture or export and while
an editor or video editor has unsaved changes. `--relaunched` makes the new
process show the welcome view once more after a relaunch from there. Unknown
keys and a `[sync]` that cannot work are told in a toast at launch and after an
outside edit (`settings_window::config_problems`).

A shortcut field takes the next key press itself: Bugle's own hotkeys are let
go meanwhile (`shortcuts.rs`). Clashes are marked with two bindings on the same
keys and with the enabled system shortcuts (`CopySymbolicHotKeys`, read only).

The welcome view is a section of the same window without a toolbar. It opens on
the first launch (no config, no history and no `welcome-shown` marker beside the
history) and whenever Screen Recording is missing at launch. Nothing is requested
at launch; the view's buttons do that. `App::permitted` checks the permission
before each capture and recording (and Accessibility before a scrolling capture),
ahead of any picker, and opens the view when it is missing. A running process
may keep getting the old answer about Screen Recording after the user allows it;
other apps' window titles becoming readable is taken as the sign that only a
relaunch is missing.

A config that does not load shows an alert with the parse error (*Open Config
File*, *Quit*, *Use Defaults This Time*). From the bundle, `applog.rs` also
logs to `~/Library/Logs/Bugle/bugle.log` (owner only, 1 MB, one older file
`bugle.previous.log`), panics included; tokens and keys are not logged, and a
mistake in the config is logged by its line number, without quoting the line.
Starting the Agent API from the app with no `[api] token` makes a random one,
saves it (taking the token out of the file gets a new one at the next start) and offers *Copy Agent API Token* while the API runs (`api_token.rs`).
The *Agent API running* toast follows `AppEvent::ApiStarted`, sent once the port
is bound, and is left out when a launch warning is on show.

The settings step of `--smoke-test` (`settings_smoke.rs`) uses a config of its
own and made-up permission states: it operates the window's controls, checks the
file, the window and the config in effect after each, and checks and photographs
every section and the welcome view in both appearances. It registers no hotkey,
opens no System Settings pane and requests no permission.

The status-bar glyph is a signed distance field (`icon/glyph.rs`) that scales
its stroke widths with the render size, so the same drawing serves the 36 px
template image and the application icon.

### `xtask` (packaging)
`cargo xtask bundle` (alias in `.cargo/config.toml`) builds `bugle-app` and
`bugle` in release mode, taking the executable paths from
`cargo build --message-format=json` and the target directory from
`cargo metadata`, and assembles the bundle in `dist/.staging`. The bundle id
is read from `[workspace.metadata.bugle] bundle_id` in the root `Cargo.toml`
(its only definition; `--bundle-id` overrides it and is validated):

```
Bugle.app/Contents/
  Info.plist          generated (plist.rs): bundle id, workspace version, LSUIElement,
                      NSMicrophoneUsageDescription (Screen Recording and
                      Accessibility have no usage key)
  PkgInfo
  MacOS/bugle-app     CFBundleExecutable
  MacOS/bugle         the CLI, signed as <bundle id>.cli
  Resources/Bugle.icns  icns.rs: packaging/Bugle-icon-1024.png (embedded) masked to a
                        rounded square, scaled per size and written as PNG elements,
                        reproducibly
  Resources/LICENSE.txt, THIRD-PARTY-NOTICES.txt
```

Signing is inside-out (CLI, then the bundle) with `--options runtime` and
`packaging/Bugle.entitlements` (`device.audio-input`, which the hardened runtime
requires for the microphone); ad-hoc by default, a Developer ID identity from
`--sign`/`BUGLE_SIGN_IDENTITY` adds a secure timestamp. Verification runs
`plutil -lint` on Info.plist, `codesign --verify --deep --strict`, checks the
runtime flag and lints the entitlements embedded in both signatures (app and
CLI), round-trips the icon through `iconutil` and runs both binaries with
`--version`. `--notarize` needs a Developer ID identity and a keychain profile
or an App Store Connect API key file (never a password in argv) and fails up
front without them; it submits a temporary `ditto` zip to `notarytool`,
staples, and requires `spctl --assess` to pass. Only then is the staged bundle
renamed over `dist/Bugle.app` and the final zip written.

`--universal` checks up front (`rustc --print target-libdir`) that both
`aarch64-apple-darwin` and `x86_64-apple-darwin` have a standard library,
naming the `rustup target add` command otherwise, then runs one
`cargo build --target` per triple and `lipo -create`s each executable into
`<target dir>/xtask/universal` before assembly. Every xtask build (host or
cross) sets `MACOSX_DEPLOYMENT_TARGET` to the shim's minimum, so both modes
produce the same `LC_BUILD_VERSION` and consecutive host runs still reuse
`target/release`. Verification checks `lipo -archs` of both executables (a
host build only prints them) and runs `--version` on every slice: the
native one directly, x86_64 on Apple silicon through `arch -x86_64` when
Rosetta is installed, otherwise it reports the slice as not executed.
`--dmg` / `cargo xtask dmg` `ditto`s the staged (notarized) bundle next to an
`Applications → /Applications` symlink, `hdiutil create -format UDZO`s it in
the staging directory, signs (Developer ID) and notarizes/staples it when the
bundle was, runs `hdiutil verify`, attaches it read-only with `-nobrowse` at a
mount point under the target directory (force-detaching anything an
interrupted run left there; a guard detaches on any error), checks the link,
the bundle's signature and architectures, and detaches. `release_steps`
fixes the order: all of that happens before `dist/Bugle.app` is replaced, and
the new image is renamed over the old one (never deleted first).

`cargo xtask check` runs `cargo clippy --workspace --all-targets -- -D
warnings` and `cargo test --workspace`, compares
`packaging/THIRD-PARTY-NOTICES.txt` with `Cargo.lock` and builds the web site,
which fails on a broken link. CI (`.github/workflows/ci.yml`) runs
it on a GitHub-hosted `macos-26` arm64 runner for pull requests and pushes to
`main`, with the toolchain pinned in the workflow (`RUST_TOOLCHAIN`; bumps
are reviewed edits that fix the new clippy's lints), after `cargo fetch
--locked`. GitHub's macOS image pre-grants the runner's shell Screen
Recording, Accessibility and microphone access and runs a GUI session with
one virtual display (1024x768 on the runs so far), so the whole suite runs
there, real captures included. Because that is the image's doing and could
change, a step first runs `bugle-platform`'s `ci_probe` example with
`--require-screen`. The example prints the Screen Recording preflight,
Accessibility trust, microphone status and display list without prompting,
and takes one small capture only when access is already granted. With that
flag it fails if access is missing, there is no display or the capture
fails, because the capture test would otherwise skip its capture part (when
`screen_access_preflight()` is false) and still pass.

`cargo xtask smoke-vm` (`smoke_vm.rs`) runs the smoke test in a throwaway
Tart VM. `--prepare` `tart clone`s an already pulled Cirrus Labs image to the
golden image `bugle-smoke-base`, boots it, and through `tart exec` (gRPC to
the Tart guest agent, a LaunchAgent in the auto-logged-in `admin` session, so
commands run in the GUI session with the window server) reads `csrutil
status` and `sw_vers -productVersion` and decides on the host (`parse_sip`,
`grant_plan`, unit-tested on captured output): SIP disabled, or a custom
configuration with Filesystem Protections off, passes; enabled, custom with
them on, or unrecognised output stops with the fix (`csrutil disable` from the
guest's recovery). The old in-guest `grep -q disabled` would have passed a
custom configuration with Filesystem Protections on and then failed in
`sqlite3`. Guests outside macOS 14–27 stop too (the user-database location is
only known for those; `BUGLE_SMOKE_VM_UNTESTED_GUEST=1` tries the 27 layout),
and a Cirrus Labs image named for a macOS newer than the host is refused
before cloning (Virtualization.framework cannot boot it; an early `tart run`
exit quotes its log for other images). The script then
`INSERT OR REPLACE`s `kTCCServiceScreenCapture`,
`Microphone`, `Accessibility` and `PostEvent` rows for the bundle id
(`client_type` 0) and the fixed guest executable path (`client_type` 1), with
no code requirement so ad-hoc rebuilds still match, into the system and the
user `TCC.db` (macOS 27: the user database is found through `tccd`'s open
files), the same way the image build grants its guest agent; a `sqlite3`
failure exits 6 and is reported with its error. It then records the
screen-capture approvals (`approve_capture_lines`, below). Writing TCC.db
needs SIP off, which those images already are in the guest (their build runs
`csrutil disable` from guest recovery); the host is never asked to change SIP.
A run (`VmSmoke`; `bundle --smoke-vm` and `verify --smoke-vm` make one before
building or verifying; `bundle` runs it on the staged, signed bundle as the
first release step, before notarization, the disk image, the zip and
replacing `dist/`, and `verify` on the bundle it checked) checks
for `tart` (and `tart exec`), the time limits and the golden image, removes
stale clones, assembles a bundle with
`bundle` into its own `target/xtask/smoke-vm/<run>/dist`, writes
`smoke_config` for the guest path `/Users/admin/bugle-smoke/run` and the guest
script, clones the golden image, and `tart run --no-graphics --no-audio
--no-clipboard --dir=app:<dist>:ro --dir=run:<share>`. `--no-graphics` only
skips the host window: Tart always configures a `VZMacGraphicsDeviceConfiguration`,
so the guest has a display for the windows and ScreenCaptureKit (VNC is not
needed). `--no-audio` leaves the guest a null speaker, so system audio is
still a device to record while nothing plays on the host and the host
microphone is not attached. Readiness is `tart exec <vm> test -e
"/Volumes/My Shared Files/run/run.sh"` (agent up, user logged in, shares
mounted). The script copies the bundle off the share, records the
screen-capture approvals, quits apps macOS reopened at login, runs the app,
tees the log into the share and `ditto`s the run directory back; the host
enforces the time limit and a `Vm` guard stops and deletes the clone on every
exit path. The approvals
(`approve_capture_lines`, in the run script and in `--prepare`): a process
`tart exec` starts has the guest agent as its responsible process, so
`replayd` attributes Bugle's captures to `tart-guest-agent` and, with no
approval on record for it, shows its "bypass the system private window
picker" alert over the screen the smoke test photographs. The step finds the
script's parent executable with `lsof -d txt` (a warning unless it is
`tart-guest-agent`), writes dict entries dated 2100 for it and Bugle's guest
executable into `ScreenCaptureApprovals.plist` with PlistBuddy (merged from
XML: PlistBuddy reads a date typed on its command line by the locale and
ignores one it cannot parse), and restarts `replayd` with `launchctl
kickstart -k` (it keeps the approvals in memory and writes them back, and a
SIGTERM waits for its open transactions). It runs only on guests from macOS
26, the format checked; failures print `warning:` lines and never stop the
run. Next, in the run script only and on any guest version (it has been run
on macOS 26 only), `quit_restored_apps_lines` ends the apps in
`RESTORED_APPS` (Terminal) that macOS reopened at login: the base image was
shut down with a Terminal window open, and every login of the golden image
reopens it. It waits about 30 s at most for Finder (in every boot looked at,
Terminal's pid preceded Finder's and launchd was its parent), sends each
running app SIGTERM (no AppleScript `quit`: the guest agent has no Automation
grant, and its prompt could land in the pictures), prints a line per app
(quit, or not running) and warns if one is still running about 3 s later.
`--prepare` does not try to stop the reopening: on a clone, ending Terminal
with SIGTERM before a clean `tart stop`, with or without loginwindow's
`TALLogoutSavesState` set to false, did not stop it. Terminal's saved state
is in `~/Library/Daemon Containers/<uuid>/Data/Library/Saved Application
State/` (`ApplicationMapping.plist` there names it); removing that entry in
`--prepare` has not been tried. The run script tees both steps' output to
`approve.log` in the share, and the host repeats their warnings.

Signals (`interrupt.rs`): commands that own a VM or run the host smoke test
install SIGINT, SIGTERM, SIGHUP and SIGQUIT handlers that only record the
signal (a signal inherited as ignored stays ignored, so `nohup` works). Every
child process `bundle`, `verify` and `smoke-vm` start goes through
`interrupt::{status, output}` or `isolate`, which then put it in its own
process group with a null stdin (a background group reading the terminal
would stop on SIGTTIN), so a terminal's Ctrl-C reaches xtask alone.
`--smoke-test` (on `bundle` and `verify`) installs the handlers too: the app
runs in its own group with a throwaway `--config` and `TMPDIR` in a temp
directory (`smoke_config`, `smoke_command`), and its wait is interruptible
and limited to `BUGLE_SMOKE_TIMEOUT` (180 s by default,
`SMOKE_TIMEOUT_DEFAULT`). A time-out or Ctrl-C stops the app's whole group
(an app that exits by itself is not swept), and the directory is removed
however the run ends (`SmokeDir`). Every wait polls
(`Wait`): interruptible waits (the build, codesign, notarytool, the boot
probes, the test's `tart exec`, the sleeps between probes) notice the signal,
SIGTERM (then SIGKILL after 5 s) the child's whole group and return
`Interrupted`; unwinding drops the `Vm` guard, which runs `tart stop` and
`tart delete` with `Wait::teardown`, not cut short by a second Ctrl-C. Every
Tart wait also has a limit (`TimedOut`): queries 60 s, a boot probe 30 s and
never past the boot limit, `tart clone` 120 s, `tart stop` its timeout plus
60 s, `tart delete` 60 s, the grant script 300 s; a teardown step that times
out says what may be left and how to remove it. `tart clone` is always
waited for (bounded) and the signal checked after it, so no half-made clone is
left; the guard exists before the clone and deletes it only if `tart list`
shows it. A VM about to be deleted is stopped with a 5 s timeout; the
prepared image is shut down with 120 s, and a failed `tart stop` there deletes
it instead of keeping a possibly unflushed image. `main` exits with 128 + the
signal, also for one that arrived after the last interruptible wait. All of
xtask prints through `outln!`/`errln!`, which drop output that cannot be
written: once the terminal has closed (EIO, the SIGHUP case) or a pipe's
reader has quit (EPIPE), `println!` would panic, and a panic in `Vm`'s drop
skipped the teardown (exit 101, clone left). `--prepare --image` refuses a
name that parses as a run clone's, which the stale cleanup would delete.
Without the handlers (plain `bundle`, `verify`), the helpers are the
plain `std::process` calls. A SIGKILLed run leaves its clone (still running,
with an orphaned `tart run`); `cleanup_stale`, run first by every run and by
`--cleanup`, parses run names strictly (local VMs only). New names are
`bugle-smoke-run-<millis>-p<pid>-s<start µs>`, the start time being the
owner's own `proc_pidinfo` start time: the clone is stale only when that pid
does not exist or now has another start time (equality, so clock steps cannot
make a live run look stale). Older `<millis>-<pid>` names are stale only when
the pid does not exist or belongs to a process not named `xtask`. A process
that cannot be inspected counts as alive. A running stale clone is stopped
first, which ends its orphaned `tart run` and `tart exec`. In a run's
preflight a leftover that cannot be deleted is a warning (two runs may race
to remove it, so the list is read again); with `--cleanup` it is an error.

After a capture the app shows the quick-access panel instead of the toast
(`[quick_access]`, on by default). `quick_access.rs` is the platform-free part:
which buttons a media kind gets, the panels up (captures in a row stack up to
`MAX_PANELS`, the oldest pushed out past it; each panel's generation is its
id in the shim, and clicks on an ended one are ignored), each panel's timeout
(held for the whole stack while any panel is hovered, checked on the loop
tick) and
`perform`, which maps each button onto the engine through a `Backend` trait —
Copy → `Engine::copy_media`, Pin → `Engine::pin`, Sync → `Engine::sync_media`,
Annotate → the markup editor (or open in `annotate_app`), Reveal → Finder. `quick_panel.rs` is the glue:
it shows the panels, hides them while a capture or recording runs and brings
them back once it is done (`quick_before_action` / `quick_after_action`),
turns clicks into `AppEvent::QuickAccess`, runs blocking
actions on a short-lived thread (Pin must, since its `UiHost` request
round-trips through the main thread) and swaps in a sharper thumbnail rendered
off the main thread.

The markup editor follows the same split. `markup_editor.rs` is the
platform-free part: `Editor::handle` turns the window's events (pointer in
image pixels, tool, colour, size, menu picks, commands, typed text) into edits
of the shapes, the crop and the canvas choice, with snapshot undo over all
three, and answers with `Effects` saying what to refresh. Shapes and the crop
stay in original-image pixels; `Editor::document` translates the shapes by the
crop for the renderer and adds the canvas, except while the crop tool is
picked, when the whole image is shown with the crop as an overlay.
`Editor::menus` describes the toolbar's style menu (arrow or redaction styles,
for the tool or the selected shape) and canvas menu (padding, background).
`editor_window.rs` is the glue: it renders `Editor::document` with
`Engine::render_annotations` on a per-window preview thread (only the newest
waiting document is rendered, stale results are dropped) and hands the pixels
and `Annotation::source_origin` to the window, so the preview is the
renderer's output. Only the shape being dragged (and the selection or crop
marks) go to the window as overlay primitives; a shape being moved is left out
of the render meanwhile. After an edit that moves something from the overlay
into the image (a shape released or finished, the crop tool left) the overlay
waits for that render, until the next pointer input; while dragging it never
waits. Renders, saves and copies run under `catch_unwind`, and every preview
job answers, so a renderer failure is a toast rather than a frozen picture or
a window stuck busy. Each picture travels with its own size and
`source_origin`, so a click maps onto what is on screen; what can lag by one
render is the edit state Rust applies it to (tool, crop), and image pixels
per point lag by one main-loop turn: the window owns the zoom and reports it
on a later turn, so nothing it does in reply to Rust calls back into Rust.
Zoomed in, a new picture of another size or origin is scrolled so the image
stays put under the pointer, and the zoom is capped so the canvas stays
within 8192 points.
Several editors can be open at once. Each `Session` lives in its window's
handler and knows its `EditorId`; a thread-local registry maps editor
generations to sessions (weakly, so a closed window drops out by itself) and
routes preview and save results to their own window. Opening a capture that
already has a window brings that one forward.
Save runs `Engine::apply_annotations` on a thread and the window closes only
once it succeeded; `shim/editor.m` frees the Rust handler on a later
main-loop turn, so closing from inside the callback is safe. `--smoke-test`
drives it through `editor_inject` and `editor_zoom`.

The video editor follows the same split. `video_editor.rs` is the
platform-free part: `VideoEditor::handle` turns the window's events into the
in and out points (a minimum clip apart; a mark that passes the other end
resets it), the cuts (*Cut* marks a start at the playhead and the next *Cut*
ends it there; touching cuts merge; *Restore* removes the one under the
playhead), the playhead, the zoom, the zoom of the click at the playhead
(the last whose ease-in has begun, until its zoom is over; the request
carries only the clicks that differ from the zoom menu), smoothing and
preset choices (a GIF's menu has no lossless preset), and answers
with `Effects` (refresh the controls, a frame to show, an `EditRequest` to
export). Playback is a chain of frame requests: each shown frame asks for the
next at the time real time has reached, at most `PLAY_FPS` a second, due at
its wall-clock time; a frame due inside a cut jumps to the cut's end and
restarts the real-time clock there, and the out point stops it.
`video_editor_window.rs` is the glue: it opens `Engine::edit_source`, decodes frames on a per-window
preview thread (only the newest waiting job; a job due later waits unless a
newer one replaces it; effects rebuilt only when the options change) and
sends each result back by sequence number, so a stale frame is dropped.
A second thread reads `EditSource::audio_peaks` once (4096 buckets) and
sends them back by window generation; the window draws them scaled to the
loudest bucket (`waveform_levels`) across the timeline track; closing the
window sets the thread's cancel flag, which stops the decode.
The click pop-up edits the click whose marker the playhead is on (within
half a frame), else the one the view zooms for at the playhead, so the first
press of a double-click can be chosen too.
Export checks the request with `EditSource::check`, then runs
`Engine::edit` on a thread with the window's controls disabled; success
closes the window and shows the quick-access panel for the new file, and a
failure re-enables it. Closing the window with changes that were not exported
(`VideoEditor::has_unsaved`, also `documentEdited`) asks first, in a sheet;
`bugle_video_editor_close` never asks. The panel's **Edit** button (videos and GIFs) and
*Edit Latest Recording* (`edit_latest`) open it; `--smoke-test` writes a synthetic
recording with an event track and two tone bursts as its audio, reads the
timeline's levels back (`video_editor_waveform`) to check their shape, scale
and match with a second read of the file, measures the drawn waveform in a
capture of the window (`video_editor_track_frame` locates the track), and
drives it through `video_editor_inject`.

`--smoke-test` then drives the windows through AppKit as well
(`smoke_input.rs` in the app, `bugle_platform::smoke_input` over
`shim/smoke_input.m`). The mouse and key events are built in the process
(`+[NSEvent mouseEventWithType:…]`, `+[NSEvent keyEventWithType:…]`) and
handed to Bugle's own window: mouse events through `-[NSWindow sendEvent:]`,
which hit-tests the mouse-down and sends the drags and mouse-up to the view
that took it. A key event is posted at the head of the queue and taken off
it again (so it is `NSApp.currentEvent`, which the markup label's Return
handler reads for Shift and Option), then sent through
`-[NSApplication sendEvent:]` when the window is key (key equivalents, then
the first responder), else the same two steps on the window by hand; the
route is printed with each check. A click queues its mouse-up at the head
of the queue before sending the mouse-down, so a control with a tracking
loop of its own would take it from there instead of blocking; on macOS 26
`NSButton` runs none and acts on the mouse-up the window sends it, so that
path has not run. A pop-up button is clicked (found by the window's
hit-testing; the check requires its menu to have opened) and, since an open
menu runs a modal tracking session of its own, the menu is closed again
without a choice and the item is then chosen with
`-[NSMenu performActionForItemAtIndex:]`. Read-backs give the aim
(`bugle_video_editor_smoke_rect`: the timeline track and each control in
window coordinates; `bugle_editor_smoke_point`: an image pixel of the newest
markup editor) and the result (the session's state and shapes, the prompt's
field and answer, read on the main thread through `smoke_input::on_main`).
A step that cannot run or panics counts as a failed check, and
`smoke_input::smoke` returns whether all passed. The ⌘V step is opt-in
(`BUGLE_SMOKE_CLIPBOARD=1`) because it uses the general pasteboard: in one
main-thread turn it stands down unless the pasteboard holds only plain text,
copies that, writes its text, presses ⌘V, and puts the copy back only if the
change count is still its own. Nothing goes through the window server: the
real pointer does not move, no Accessibility permission is involved, and
other apps see none of the events (only the opt-in paste step touches
something they share, the pasteboard). That is also what these checks leave
out: pointer-to-window routing, activation by a click, the keyboard layout
and input method.

## Feature ideas

Bugle is a standalone app; this is the backlog, roughly in the order it would
earn its keep.

* **Packaging extras** — the final bundle id.
