//! The Bugle engine. One [`Engine`] per process; every front end (CLI, HTTP,
//! MCP) calls the same methods so behaviour cannot drift between them.
//!
//! Blocking methods talk to the window server and may take a few hundred
//! milliseconds; async front ends wrap them in `spawn_blocking`.

pub mod capture;
pub mod cursor_fx;
pub mod edit;
mod event_log;
pub mod pick;
pub mod record;
pub mod scroll;
pub mod stitch;
pub mod sync;

use anyhow::{anyhow, bail, Context, Result};
use bugle_ai::{ImageInput, Registry, Reply, Role, TextModel, Transcriber, VisionModel};
use bugle_markup::{Annotation, Renderer, Style};
use bugle_core::naming;
use bugle_core::{
    BugleError, Config, DescribeRequest, DescribeResult, History, ImageFormat, MediaItem, MediaKind, OcrOptions, OcrResult,
    Rect, SubtitleFormat, Transcript, WindowInfo,
};
use image::{DynamicImage, RgbaImage};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub use capture::CaptureOutcome;
pub use cursor_fx::ClickZoom;
pub use edit::{Cut, EditRequest, EditSource, ExportPreset, PreviewFrames};
pub use record::RecorderState;
pub use sync::SyncReport;

/// Hook for front ends that own the process main thread and an AppKit run
/// loop (the menu-bar app). When installed, interactive selection and pin
/// windows go through it instead of spawning helper processes. Implementations
/// marshal to the main thread; the engine calls them from worker threads.
pub trait UiHost: Send + Sync {
    /// Show the crosshair overlay; `None` when the user cancels.
    fn select_area(&self) -> Result<Option<Rect>>;
    /// Float a PNG above all windows and return without waiting.
    fn pin(&self, png: Vec<u8>, frame: Option<Rect>, opacity: f64) -> Result<()>;
    /// Show the hover-highlight window picker; `None` when the user cancels.
    /// Hosts without a picker keep the default, which refuses.
    fn pick_window(&self) -> Result<Option<WindowInfo>> {
        Err(BugleError::NoUiHost("this UI host has no window picker".into()).into())
    }
    /// A recording started or stopped through this engine, whoever asked (the
    /// host's own menu, the agent API it runs in-process), so the host can
    /// redraw its recording state now rather than on its next poll. Called
    /// from the thread that changed it, without the recorder locked; it must
    /// not block. Every stop calls it twice, whether by `record_stop`, by
    /// [`Engine::record_reap`] or before a new start: once the slot is free
    /// (the status reads idle) and again once the file is finalised (and in
    /// the history, unless that failed).
    fn recording_changed(&self) {}
}

/// Where [`Engine::output_name`] puts a new file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OutputName {
    /// The file the request named; one already there is replaced.
    Given(PathBuf),
    /// A file named by the template, numbered when the name is taken.
    New { dir: PathBuf, stem: String },
}

impl OutputName {
    pub(crate) fn dir(&self) -> &Path {
        match self {
            OutputName::Given(p) => p.parent().unwrap_or(Path::new("/")),
            OutputName::New { dir, .. } => dir,
        }
    }

    /// The path to write. A new name is taken with an empty file until the
    /// real one replaces it, and freed when the guard is dropped before that.
    pub(crate) fn reserve(self, ext: &str) -> Result<(PathBuf, Option<naming::Reserved>)> {
        match self {
            OutputName::Given(p) => Ok((p, None)),
            OutputName::New { dir, stem } => {
                let r = naming::reserve_path(&dir, &stem, ext)
                    .with_context(|| format!("could not save to {}", dir.join(format!("{stem}.{ext}")).display()))?;
                Ok((r.path().to_path_buf(), Some(r)))
            }
        }
    }
}

/// Why a `pick_window` target fails outside the menu-bar app.
pub const NO_UI_HOST_PICK: &str = "target kind=pick_window needs the Bugle menu-bar app or a terminal: start the Agent API \
     from its menu (or `bugle-app --serve`) instead of `bugle serve` / `bugle mcp`, run `bugle capture pick-window`, or pass \
     a window id from list_windows";

pub struct Engine {
    pub config: Config,
    /// The file `config` came from when it is not the default one, absolute:
    /// helper processes must read the same, and errors name it.
    pub config_path: Option<PathBuf>,
    pub history: History,
    pub ai: Registry,
    pub recorder_state: RecorderState,
    /// Whether the caller runs on the process main thread, so AppKit overlays
    /// (area selection, pin) can be shown in-process instead of via a helper.
    pub main_thread_ui: bool,
    /// In-process overlay host, see [`UiHost`]. Takes precedence over the
    /// helper-process fallback when `main_thread_ui` is false.
    pub ui_host: Option<Arc<dyn UiHost>>,
    renderer: Mutex<Option<Renderer>>,
    edit_slots: edit::EditSlots,
}

impl Engine {
    pub fn new(config: Config, main_thread_ui: bool) -> Result<Self> {
        let history = History::open(config.history_path())?;
        let ai = Registry::from_config(&config.ai);
        std::fs::create_dir_all(config.save_dir()).ok();
        if let Err(e) = config.sync.validate() {
            tracing::warn!("{e:#}; media that would sync there is not synced until the config is fixed");
        }
        if let Err(e) = config.recordings.mix.validate() {
            tracing::warn!("[recordings] {e}; mixed recordings are refused until the config is fixed");
        }
        for w in config.sync.warnings() {
            tracing::warn!("{w}");
        }
        Ok(Self { config, config_path: None, history, ai, recorder_state: RecorderState::default(), main_thread_ui, ui_host: None, renderer: Mutex::new(None), edit_slots: Default::default() })
    }

    pub fn from_default_config(main_thread_ui: bool) -> Result<Self> {
        Self::new(Config::load()?, main_thread_ui)
    }

    // -----------------------------------------------------------------------
    // MediaItem resolution
    // -----------------------------------------------------------------------

    /// Resolve `source` to a history item or a file on disk. Accepts a media
    /// id (or prefix), `latest`/`last`, or a path.
    ///
    /// A bare name is looked up in history first, so a file in the working
    /// directory cannot shadow a media id. Anything that is unambiguously a
    /// path (absolute, `~/…`, or containing `/`) only ever means a file.
    pub fn resolve_media(&self, source: &str) -> Result<MediaItem> {
        if source.is_empty() || source == "latest" || source == "last" {
            return self.history.latest()?.ok_or_else(|| BugleError::MediaNotFound("history is empty".into()).into());
        }
        let p = bugle_core::config::expand_tilde(source);
        if !is_explicit_path(source) {
            match self.history.get(source) {
                Ok(Some(m)) => return Ok(m),
                Ok(None) => {}
                // Too short or ambiguous as an id: still fine as a file name.
                Err(e) if !p.exists() => return Err(e),
                Err(_) => {}
            }
        }
        if p.exists() {
            return Ok(media_from_file(&absolute(&p)?));
        }
        Err(BugleError::MediaNotFound(source.to_string()).into())
    }

    pub fn load_image(&self, source: &str) -> Result<(MediaItem, RgbaImage)> {
        let m = self.resolve_media(source)?;
        // A history entry outlives its file when that is moved or deleted
        // outside Bugle. Say so instead of handing the decoder a missing path
        // (AVFoundation only answers "The operation could not be completed").
        match std::fs::metadata(&m.path) {
            Ok(md) if md.is_dir() => {
                return Err(BugleError::Invalid(format!("{} is a directory, not an image or video", m.path.display())).into())
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(BugleError::MediaNotFound(format!("{}: file not found at {}", m.id, m.path.display())).into())
            }
            Err(e) => return Err(anyhow::Error::new(e).context(format!("reading {}", m.path.display()))),
        }
        if m.kind == MediaKind::Video {
            // First frame of a video is a fine stand-in for image operations.
            let img = bugle_platform::video_frame(&m.path, 0.0)?;
            return Ok((m, img));
        }
        // Images, and GIFs (their first frame): AVFoundation cannot open a GIF.
        let img = image::open(&m.path).with_context(|| format!("opening {}", m.path.display()))?.to_rgba8();
        Ok((m, img))
    }

    /// Where a new file should go, honouring an explicit output path; its
    /// folder is created. Always absolute: the path is recorded in history,
    /// where a relative one would name another file from another directory.
    pub(crate) fn output_name(&self, output: Option<&str>, vars: &HashMap<&str, String>) -> Result<OutputName> {
        let create = |dir: &Path| std::fs::create_dir_all(dir).with_context(|| format!("could not create the folder {}", dir.display()));
        let dir = match output {
            Some(o) => {
                let p = absolute(&bugle_core::config::expand_tilde(o))?;
                if !p.is_dir() {
                    if let Some(parent) = p.parent() {
                        create(parent)?;
                    }
                    return Ok(OutputName::Given(p));
                }
                p
            }
            None => absolute(&self.config.save_dir())?,
        };
        let (sub, stem) = naming::render_relative(&self.config.general.filename_template, vars)?;
        let dir = dir.join(sub);
        create(&dir)?;
        Ok(OutputName::New { dir, stem })
    }

    /// Encode and save an image, sync it (see `[sync]`), record it in history.
    ///
    /// `format` is the format the request asked for (`None` = not given).
    /// Without one, a recognised image extension on `output` decides, then
    /// the configured default. An explicit format that disagrees with the
    /// extension wins and the extension is corrected. An image larger than
    /// the format allows is saved as PNG.
    // Three internal callers, each passing different values; a struct would only rename these positions.
    #[allow(clippy::too_many_arguments)]
    pub fn save_image(
        &self,
        img: &RgbaImage,
        kind: MediaKind,
        format: impl Into<Option<ImageFormat>>,
        quality: u8,
        output: Option<&str>,
        vars: &HashMap<&str, String>,
        label: Option<String>,
        source: Option<String>,
        parent: Option<String>,
    ) -> Result<MediaItem> {
        let asked = choose_image_format(format.into(), self.config.screenshots.format, output);
        let format = format_that_fits(asked, img.width(), img.height());
        let name = match self.output_name(output, vars)? {
            // The request named `x.webp`: an `x.png` already there may be the
            // very image this one was made from, so it is not replaced.
            OutputName::Given(p) if format != asked && format_from_extension(&p) == Some(asked) => OutputName::New {
                dir: p.parent().unwrap_or(Path::new("/")).to_path_buf(),
                stem: p.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            },
            OutputName::Given(p) => OutputName::Given(match_extension(p, format)),
            new => new,
        };
        let (path, _reserved) = name.reserve(format.extension())?;
        encode_to_path(img, format, quality, &path).with_context(|| format!("could not save to {}", path.display()))?;
        let mut m = MediaItem::new(kind, &path).with_size(img.width(), img.height());
        m.label = label;
        m.source = source;
        m.parent = parent;
        self.history.push(&m).with_context(|| NotRecorded(path))?;
        self.sync_after_save(&mut m);
        Ok(m)
    }

    /// The error to report for a capture that [`Engine::save_image`] could
    /// not save: the image exists nowhere else, so it is put on the clipboard
    /// (unless the request said not to copy) and the error says so.
    fn rescue_unsaved(&self, e: anyhow::Error, img: &RgbaImage, copy: Option<bool>) -> anyhow::Error {
        rescue_unsaved_with(e, copy, || self.copy_to_clipboard(Path::new(""), Some(img)))
    }

    pub fn copy_to_clipboard(&self, path: &Path, img: Option<&RgbaImage>) -> Result<()> {
        match img {
            Some(img) => {
                let mut buf = std::io::Cursor::new(Vec::new());
                DynamicImage::ImageRgba8(img.clone()).write_to(&mut buf, image::ImageFormat::Png)?;
                bugle_platform::clipboard_write_png(buf.get_ref())
            }
            None => bugle_platform::clipboard_write_file(path),
        }
    }

    /// Put a media item on the clipboard: image data for images, a file
    /// reference for everything else.
    pub fn copy_media(&self, source: &str) -> Result<MediaItem> {
        let m = self.resolve_media(source)?;
        if m.is_image() {
            let (_, img) = self.load_image(source)?;
            self.copy_to_clipboard(&m.path, Some(&img))?;
        } else {
            self.copy_to_clipboard(&m.path, None)?;
        }
        Ok(m)
    }

    // -----------------------------------------------------------------------
    // OCR
    // -----------------------------------------------------------------------

    /// The OCR engine for a request: its `engine`, else `[ocr] engine`.
    pub fn ocr_engine(&self, opts: &OcrOptions) -> OcrEngine {
        select_ocr_engine(opts.engine.as_deref(), &self.config.ocr.engine)
    }

    /// OCR with whichever engine [`Engine::ocr_engine`] picks. Every front
    /// end goes through this (or [`Engine::run_ocr`]).
    pub async fn ocr_image_any(self: &Arc<Self>, img: RgbaImage, opts: &OcrOptions) -> Result<OcrResult> {
        match self.ocr_engine(opts) {
            OcrEngine::Vision => {
                let e = self.clone();
                let opts = opts.clone();
                tokio::task::spawn_blocking(move || e.ocr_image(&img, &opts)).await?
            }
            OcrEngine::Ai(provider) => self.ocr_image_ai(&img, opts, &provider).await,
        }
    }

    /// Load `source` and OCR it with the selected engine.
    pub async fn run_ocr(self: &Arc<Self>, source: &str, opts: &OcrOptions) -> Result<(MediaItem, OcrResult)> {
        let e = self.clone();
        let s = source.to_string();
        let (m, img) = tokio::task::spawn_blocking(move || e.load_image(&s)).await??;
        let r = self.ocr_image_any(img, opts).await?;
        Ok((m, r))
    }

    /// Apple Vision OCR (blocking). Fails when the selected engine is an AI
    /// provider; [`Engine::ocr_image_any`] routes automatically.
    pub fn ocr_image(&self, img: &RgbaImage, opts: &OcrOptions) -> Result<OcrResult> {
        if let OcrEngine::Ai(engine) = self.ocr_engine(opts) {
            bail!("OCR engine '{engine}' is an AI provider; use the async `ocr_image_any`/`run_ocr` path");
        }
        let (img, offset) = crop_region(img, opts.region)?;
        let langs = opts.languages.clone().unwrap_or_else(|| self.config.ocr.languages.clone());
        let params = bugle_platform::OcrParams {
            languages: &langs,
            accurate: !opts.fast.unwrap_or(!self.config.ocr.accurate),
            language_correction: self.config.ocr.language_correction,
        };
        let mut lines = bugle_platform::ocr(&img, &params)?;
        for l in &mut lines {
            l.bbox.x += offset.0;
            l.bbox.y += offset.1;
        }
        let text = join_lines(&lines);
        Ok(OcrResult { text, lines, engine: "vision".into(), truncated: false })
    }

    /// Blocking OCR of `source` with the selected engine, for callers outside
    /// an async context (the menu-bar app). An AI engine runs on a private
    /// runtime on a scoped thread, so this is safe from any thread.
    pub fn ocr(&self, source: &str, opts: &OcrOptions) -> Result<(MediaItem, OcrResult)> {
        let (m, img) = self.load_image(source)?;
        let r = match self.ocr_engine(opts) {
            OcrEngine::Vision => self.ocr_image(&img, opts)?,
            OcrEngine::Ai(provider) => std::thread::scope(|s| {
                s.spawn(|| {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?
                        .block_on(self.ocr_image_ai(&img, opts, &provider))
                })
                .join()
                .map_err(|_| anyhow!("OCR thread panicked"))?
            })?,
        };
        Ok((m, r))
    }

    /// OCR through a vision model instead of Apple Vision (no boxes).
    async fn ocr_image_ai(&self, img: &RgbaImage, opts: &OcrOptions, provider: &str) -> Result<OcrResult> {
        let (img, _) = crop_region(img, opts.region)?;
        let p = self.ai.resolve(Some(provider), Role::Vision)?;
        let png = encode_png_bounded(&img, 2000)?;
        let r = p
            .describe(
                &[ImageInput::png(png)],
                "Transcribe every piece of visible text in this image exactly, preserving line breaks and reading order. Output only the text.",
                Some("You are an OCR engine."),
            )
            .await?;
        Ok(OcrResult { text: r.text, lines: vec![], engine: provider.to_string(), truncated: r.truncated })
    }

    // -----------------------------------------------------------------------
    // Annotation
    // -----------------------------------------------------------------------

    fn with_renderer<T>(&self, f: impl FnOnce(&Renderer) -> Result<T>) -> Result<T> {
        let mut guard = self.renderer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_none() {
            let a = &self.config.markup;
            let defaults = Style {
                color: Some(a.stroke_color.parse().map_err(|e: String| anyhow!(e))?),
                stroke_width: Some(a.stroke_width),
                font_size: Some(a.font_size),
                fill: None,
                opacity: None,
            };
            let font = a.font_path.as_ref().map(|p| bugle_core::config::expand_tilde(p));
            *guard = Some(Renderer::new(font.as_deref(), defaults)?);
        }
        f(guard.as_ref().unwrap())
    }

    /// Render `doc` over `img` with the configured `[markup]` defaults, without
    /// saving anything (the editor's live preview).
    pub fn render_annotations(&self, img: &RgbaImage, doc: &Annotation) -> Result<RgbaImage> {
        self.with_renderer(|r| r.render(img, doc))
    }

    pub fn apply_annotations(&self, source: &str, mut doc: Annotation, output: Option<&str>, copy: bool) -> Result<(MediaItem, RgbaImage)> {
        let (parent, img) = self.load_image(source)?;
        if let Some(c) = doc.canvas.as_mut() {
            if matches!(&c.background, bugle_markup::Background::Named(n) if n == "auto") {
                c.background = bugle_markup::Background::Named(self.config.markup.background.clone());
            }
        }
        let out = self.with_renderer(|r| r.render(&img, &doc))?;
        let mut vars = HashMap::new();
        vars.insert("kind", "annotated".to_string());
        let m = self.save_image(
            &out,
            MediaKind::Annotated,
            None,
            self.config.screenshots.jpeg_quality,
            output,
            &vars,
            None,
            Some(format!("annotate: {}", doc.summary())),
            Some(parent.id.clone()),
        )?;
        if copy || self.config.general.copy_to_clipboard {
            self.copy_to_clipboard(&m.path, Some(&out))?;
        }
        Ok((m, out))
    }

    // -----------------------------------------------------------------------
    // AI actions
    // -----------------------------------------------------------------------

    pub async fn describe(&self, req: &DescribeRequest) -> Result<DescribeResult> {
        let (media, img) = self.load_image(&req.source)?;
        let provider = self.ai.resolve(req.provider.as_deref(), Role::Vision)?;
        let mut prompt = req.prompt.clone().unwrap_or_else(|| {
            "Describe this screenshot: which application is shown, what the user is doing, and any notable text or state. Be specific and concise.".into()
        });
        let mut ocr = None;
        if req.with_ocr && media.is_image() {
            // Grounding text always comes from Apple Vision: the vision model
            // already sees the image, so a second AI pass adds nothing.
            let vision = OcrOptions { engine: Some("vision".into()), ..Default::default() };
            if let Ok(r) = self.ocr_image(&img, &vision) {
                if !r.text.trim().is_empty() {
                    prompt.push_str("\n\nText recognised by OCR (may contain errors):\n");
                    prompt.push_str(&r.text);
                }
                ocr = Some(r);
            }
        }
        let images = match media.kind {
            MediaKind::Video => sample_video_frames(&media.path, 4)?,
            MediaKind::Gif => {
                edit::sample_gif_frames(&media.path, 4)?.iter().map(|f| Ok(ImageInput::png(encode_png_bounded(f, 1280)?))).collect::<Result<_>>()?
            }
            _ => vec![ImageInput::png(encode_png_bounded(&img, 1600)?)],
        };
        let r = provider.describe(&images, &prompt, None).await?;
        Ok(DescribeResult { description: r.text, truncated: r.truncated, provider: provider.name().to_string(), model: provider.model(), ocr })
    }

    pub async fn complete_text(&self, prompt: &str, provider: Option<&str>, system: Option<&str>) -> Result<Reply> {
        let p = self.ai.resolve(provider, Role::Text)?;
        p.complete(prompt, system).await
    }

    /// Transcribe a recording (or audio file). Video sources get their audio
    /// track extracted to a temporary AAC file first.
    pub async fn transcribe(&self, source: &str, provider: Option<&str>, language: Option<&str>) -> Result<(MediaItem, Transcript)> {
        let media = self.resolve_media(source)?;
        let p = self.ai.resolve(provider, Role::Transcribe)?;
        let ext = media.path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let is_audio = matches!(ext.as_str(), "m4a" | "mp3" | "wav" | "aac" | "flac" | "ogg" | "caf");
        let tmp;
        let audio_path: PathBuf = if is_audio {
            media.path.clone()
        } else {
            tmp = tempfile::Builder::new().prefix("bugle-audio-").suffix(".m4a").tempfile()?;
            let input = media.path.clone();
            let out = tmp.path().to_path_buf();
            tokio::task::spawn_blocking(move || bugle_platform::export_audio_m4a(&input, &out)).await??;
            tmp.path().to_path_buf()
        };
        let mut t = p.transcribe(&audio_path, language).await?;
        if t.provider.is_empty() {
            t.provider = p.name().to_string();
        }
        Ok((media, t))
    }

    /// Transcribe and write a sidecar subtitle file next to the recording.
    pub async fn subtitles(
        &self,
        source: &str,
        format: SubtitleFormat,
        provider: Option<&str>,
        language: Option<&str>,
        output: Option<&str>,
    ) -> Result<(MediaItem, Transcript, PathBuf)> {
        let (media, transcript) = self.transcribe(source, provider, language).await?;
        let ext = match format {
            SubtitleFormat::Srt => "srt",
            SubtitleFormat::Vtt => "vtt",
        };
        let path = match output {
            Some(o) => {
                let p = absolute(&bugle_core::config::expand_tilde(o))?;
                if let Some(dir) = p.parent() {
                    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
                }
                p
            }
            None => media.path.with_extension(ext),
        };
        std::fs::write(&path, transcript.render(format)).with_context(|| format!("writing {}", path.display()))?;
        let source = format!("subtitles via {}", transcript.provider);
        // The sync may move the file; report where it is now.
        let m = self.save_subtitle_item(&media, &path, source, output.is_some())?;
        Ok((media, transcript, m.path))
    }

    // -----------------------------------------------------------------------
    // Pin / helpers
    // -----------------------------------------------------------------------

    /// Float an image above everything. Runs in-process on the main thread,
    /// otherwise spawns a detached helper process.
    pub fn pin(&self, source: &str, frame: Option<Rect>, opacity: f64, blocking: bool) -> Result<MediaItem> {
        let (media, img) = self.load_image(source)?;
        if self.main_thread_ui && blocking {
            let mut buf = std::io::Cursor::new(Vec::new());
            DynamicImage::ImageRgba8(img).write_to(&mut buf, image::ImageFormat::Png)?;
            bugle_platform::pin_image_blocking(buf.get_ref(), frame, opacity);
            return Ok(media);
        }
        if let Some(host) = &self.ui_host {
            let mut buf = std::io::Cursor::new(Vec::new());
            DynamicImage::ImageRgba8(img).write_to(&mut buf, image::ImageFormat::Png)?;
            host.pin(buf.into_inner(), frame, opacity)?;
            return Ok(media);
        }
        let mut cmd = self.helper_command("pin")?;
        cmd.arg(&media.path).arg("--opacity").arg(opacity.to_string());
        if let Some(f) = frame {
            cmd.arg("--at").arg(f.to_string());
        }
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        let mut child = cmd.spawn().context("spawning pin helper")?;
        if blocking {
            child.wait()?;
        } else {
            // Reap the helper when it exits so a long-running server does not
            // accumulate zombie processes.
            std::thread::Builder::new()
                .name("bugle-pin-reaper".into())
                .spawn(move || {
                    let _ = child.wait();
                })
                .context("spawning pin reaper thread")?;
        }
        Ok(media)
    }

    /// This program again, to run `subcommand` in a process of its own with
    /// the same config.
    fn helper_command(&self, subcommand: &str) -> Result<std::process::Command> {
        let mut cmd = std::process::Command::new(std::env::current_exe()?);
        if let Some(p) = &self.config_path {
            cmd.arg("--config").arg(p);
        }
        cmd.arg(subcommand);
        Ok(cmd)
    }

    /// Let the user click a window with the UI host's picker (the menu-bar
    /// app), or, on the main thread of a process that shows its overlays
    /// in-process (the CLI), with a picker that runs its own event loop.
    /// Fails with [`BugleError::NoUiHost`] when neither is available,
    /// [`BugleError::Cancelled`] when the user cancels.
    pub fn pick_window(&self) -> Result<WindowInfo> {
        let picked = if let Some(host) = &self.ui_host {
            host.pick_window()?
        } else if self.main_thread_ui {
            match pick::run_blocking(pick::Mode::Window, false, pick::PICK_TIMEOUT)? {
                Some(pick::Picked::Window(w)) => Some(w),
                // Without the switch the session never shows the area overlay.
                Some(pick::Picked::Area(_)) | None => None,
            }
        } else {
            return Err(BugleError::NoUiHost(NO_UI_HOST_PICK.into()).into());
        };
        picked.ok_or_else(|| BugleError::Cancelled.into())
    }

    /// Refuse a `pick_window` target up front when there is no picker, so
    /// the caller hears why before any permission prompt or delay.
    pub fn check_target_host(&self, target: &bugle_core::CaptureTarget) -> Result<()> {
        let in_process = self.main_thread_ui && bugle_platform::is_main_thread();
        if *target == bugle_core::CaptureTarget::PickWindow && self.ui_host.is_none() && !in_process {
            return Err(BugleError::NoUiHost(NO_UI_HOST_PICK.into()).into());
        }
        Ok(())
    }

    /// Whether interactive selections offer the Space toggle to the window
    /// picker in this process: `[screenshots] window_picker` is on and the
    /// overlays run in-process on this (main) thread. The menu-bar app runs
    /// its sessions through its own host instead.
    fn in_process_picker(&self) -> bool {
        self.main_thread_ui && self.ui_host.is_none() && self.config.screenshots.window_picker && bugle_platform::is_main_thread()
    }

    /// Interactive selection of an area, or of a window after Space, where
    /// [`Engine::in_process_picker`] allows it; otherwise plain
    /// [`Engine::select_area`]. `None` when the user cancels.
    pub fn select_area_or_window(&self) -> Result<Option<pick::Picked>> {
        if self.in_process_picker() {
            return pick::run_blocking(pick::Mode::Area, true, pick::PICK_TIMEOUT);
        }
        Ok(self.select_area()?.map(pick::Picked::Area))
    }

    /// Interactive rectangle selection.
    pub fn select_area(&self) -> Result<Option<Rect>> {
        if self.main_thread_ui {
            return Ok(bugle_platform::select_rect_blocking());
        }
        if let Some(host) = &self.ui_host {
            return host.select_area();
        }
        let out = self.helper_command("select")?.arg("--json").output().context("spawning select helper")?;
        // With --json a cancelled selection is a `null`, not a failure.
        if !out.status.success() {
            bail!("the selection helper failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
        }
        let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
        if v.is_null() {
            return Ok(None);
        }
        Ok(Some(serde_json::from_value(v)?))
    }

    pub fn permissions(&self) -> serde_json::Value {
        serde_json::json!({
            "screen_recording": bugle_platform::screen_access_preflight(),
            "accessibility": bugle_platform::accessibility_trusted(false),
            "microphone": bugle_platform::microphone_access(),
        })
    }
}

// ---------------------------------------------------------------------------
// Free helpers
// ---------------------------------------------------------------------------

/// Which OCR implementation handles a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrEngine {
    /// Apple Vision (text plus per-line boxes).
    Vision,
    /// A vision-capable AI provider by name (text only, no boxes).
    Ai(String),
}

/// The one rule for choosing an OCR engine: the request's value, else the
/// configured default. `vision` (or nothing) means Apple Vision; any other
/// name is an AI provider.
pub fn select_ocr_engine(requested: Option<&str>, config_default: &str) -> OcrEngine {
    let name = requested.map(str::trim).filter(|s| !s.is_empty()).unwrap_or_else(|| config_default.trim());
    if name.is_empty() || name.eq_ignore_ascii_case("vision") {
        OcrEngine::Vision
    } else {
        OcrEngine::Ai(name.to_string())
    }
}

/// Crop to an OCR region (pixels); returns the image and the crop offset.
fn crop_region(img: &RgbaImage, region: Option<Rect>) -> Result<(RgbaImage, (f64, f64))> {
    let Some(r) = region else {
        return Ok((img.clone(), (0.0, 0.0)));
    };
    if ![r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) {
        return Err(BugleError::Invalid("OCR region must be finite numbers".into()).into());
    }
    let x0 = r.x.max(0.0) as u32;
    let y0 = r.y.max(0.0) as u32;
    let w = (r.w.max(0.0) as u32).min(img.width().saturating_sub(x0));
    let h = (r.h.max(0.0) as u32).min(img.height().saturating_sub(y0));
    if w == 0 || h == 0 {
        return Err(BugleError::Invalid("OCR region is outside the image".into()).into());
    }
    Ok((image::imageops::crop_imm(img, x0, y0, w, h).to_image(), (x0 as f64, y0 as f64)))
}

/// True when `source` can only mean a file: absolute, `~`-relative, or
/// containing a path separator.
fn is_explicit_path(source: &str) -> bool {
    source.starts_with('/') || source.starts_with('~') || source.contains('/')
}

/// `p` from the working directory, without touching the file system.
fn absolute(p: &Path) -> Result<PathBuf> {
    std::path::absolute(p).map_err(|e| BugleError::Invalid(format!("bad path {:?}: {e}", p.display().to_string())).into())
}

/// The context of an error met after the file was written: nothing is lost.
#[derive(Debug)]
struct NotRecorded(PathBuf);

impl std::fmt::Display for NotRecorded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "saved to {}, but not added to the history", self.0.display())
    }
}

fn rescue_unsaved_with(e: anyhow::Error, copy: Option<bool>, put: impl FnOnce() -> Result<()>) -> anyhow::Error {
    if copy == Some(false) || e.downcast_ref::<NotRecorded>().is_some() {
        return e;
    }
    match put() {
        Ok(()) => e.context("not saved, but copied to the clipboard"),
        Err(c) => e.context(format!("not saved, nor copied to the clipboard ({c:#})")),
    }
}

fn media_from_file(p: &Path) -> MediaItem {
    let mut m = MediaItem::new(kind_from_path(p), p);
    if m.is_image() {
        if let Ok(dim) = image::image_dimensions(p) {
            m.width = Some(dim.0);
            m.height = Some(dim.1);
        }
    }
    m
}

/// Image format implied by a path's extension, if it is one we can write.
pub fn format_from_extension(p: &Path) -> Option<ImageFormat> {
    p.extension().and_then(|e| e.to_str()).and_then(|e| e.parse().ok())
}

/// Decide the encode format: an explicit request wins, then a recognised
/// image extension on the output path, then the configured default.
pub fn choose_image_format(explicit: Option<ImageFormat>, default: ImageFormat, output: Option<&str>) -> ImageFormat {
    if let Some(f) = explicit {
        return f;
    }
    output.and_then(|o| format_from_extension(Path::new(o))).unwrap_or(default)
}

/// Make a recognised image extension agree with `format` (an explicit
/// `--format png` with `-o shot.jpg` writes `shot.png`). A missing extension
/// is left alone, and so is an unrecognised one, with a warning.
pub fn match_extension(path: PathBuf, format: ImageFormat) -> PathBuf {
    match format_from_extension(&path) {
        Some(f) if f != format => {
            let fixed = path.with_extension(format.extension());
            tracing::warn!("output {} does not match format {}; writing {}", path.display(), format.extension(), fixed.display());
            fixed
        }
        None if path.extension().is_some() => {
            tracing::warn!("{} is not an image extension Bugle writes; the file is {} data", path.display(), format.extension());
            path
        }
        _ => path,
    }
}

/// `format`, or PNG when a side of the image is longer than `format` can
/// store (a long scrolling capture).
pub fn format_that_fits(format: ImageFormat, width: u32, height: u32) -> ImageFormat {
    let limit = match format {
        ImageFormat::Webp => 16_383,
        ImageFormat::Jpeg => 65_535,
        ImageFormat::Png | ImageFormat::Tiff => return format,
    };
    if width.max(height) <= limit {
        return format;
    }
    tracing::warn!("{width}x{height} is too large for {} (at most {limit} pixels per side); saving a PNG", format.extension());
    ImageFormat::Png
}

/// Smallest and largest long edge [`encode_png_bounded`] accepts; requests
/// outside the range are clamped.
pub const MIN_MAX_EDGE: u32 = 16;
pub const MAX_MAX_EDGE: u32 = 8192;

/// Size that brings `(w, h)` down to a long edge of at most `max_edge`
/// (clamped to `MIN_MAX_EDGE..=MAX_MAX_EDGE`), keeping the aspect ratio and
/// never producing a zero side. `None` when the image already fits.
pub fn bounded_size(w: u32, h: u32, max_edge: u32) -> Option<(u32, u32)> {
    let max_edge = max_edge.clamp(MIN_MAX_EDGE, MAX_MAX_EDGE);
    if w.max(h) <= max_edge {
        return None;
    }
    let s = max_edge as f64 / w.max(h) as f64;
    let side = |v: u32| (((v as f64) * s).round() as u32).clamp(1, max_edge);
    Some((side(w), side(h)))
}

pub fn kind_from_path(p: &Path) -> MediaKind {
    match p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("mov") | Some("mp4") | Some("m4v") => MediaKind::Video,
        Some("gif") => MediaKind::Gif,
        Some("m4a") | Some("mp3") | Some("wav") | Some("aac") => MediaKind::Audio,
        Some("srt") | Some("vtt") => MediaKind::Subtitle,
        Some("txt") | Some("md") => MediaKind::Text,
        _ => MediaKind::Screenshot,
    }
}

/// Encode `img` into the file at `path`. It is written beside it and renamed
/// into place once whole, so a full disk or a failed encode leaves neither a
/// cut-off file nor a damaged original (annotating a file onto itself). A
/// symlink stays, with the file it points to replaced, and an existing file
/// keeps its permissions.
pub fn encode_to_path(img: &RgbaImage, format: ImageFormat, quality: u8, path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let old = std::fs::metadata(&target).ok();
    if old.as_ref().is_some_and(|m| !m.is_file()) {
        // A device or a pipe: nothing to replace.
        return encode_into(img, format, quality, &mut std::fs::File::create(&target)?);
    }
    if old.is_some() {
        // A rename only needs the folder to be writable; a file its owner
        // made read-only or locked is still refused.
        std::fs::OpenOptions::new().write(true).open(&target)?;
    }
    let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".bugle-save-")
        // Less the umask, as for any new file (tempfile's own are 0600).
        .permissions(std::fs::Permissions::from_mode(0o666))
        .tempfile_in(dir)?;
    encode_into(img, format, quality, tmp.as_file_mut())?;
    if let Some(old) = old {
        // Best effort: not every volume has permissions to set.
        let _ = tmp.as_file().set_permissions(old.permissions());
    }
    tmp.persist(&target).map_err(|e| e.error)?;
    Ok(())
}

fn encode_into(img: &RgbaImage, format: ImageFormat, quality: u8, file: &mut std::fs::File) -> Result<()> {
    let mut w = std::io::BufWriter::new(file);
    match format {
        ImageFormat::Png => img.write_to(&mut w, image::ImageFormat::Png)?,
        ImageFormat::Jpeg => {
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w, quality.clamp(1, 100));
            on_white(img).write_with_encoder(enc)?;
        }
        ImageFormat::Webp => img.write_to(&mut w, image::ImageFormat::WebP)?,
        ImageFormat::Tiff => img.write_to(&mut w, image::ImageFormat::Tiff)?,
    }
    // A buffer that is only dropped hides an error in the last write.
    std::io::Write::flush(&mut w)?;
    Ok(())
}

/// `img` over white, for a format without transparency: dropping the alpha
/// alone shows the color behind it, black around a shadow or rounded corners.
fn on_white(img: &RgbaImage) -> image::RgbImage {
    image::RgbImage::from_fn(img.width(), img.height(), |x, y| {
        let [r, g, b, a] = img.get_pixel(x, y).0;
        let over = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8;
        image::Rgb([over(r), over(g), over(b)])
    })
}

/// PNG-encode, downscaling so the long edge is at most `max_edge` pixels
/// (vision models neither need nor want 5K screenshots).
/// `max_edge` is clamped to [`MIN_MAX_EDGE`]`..=`[`MAX_MAX_EDGE`].
pub fn encode_png_bounded(img: &RgbaImage, max_edge: u32) -> Result<Vec<u8>> {
    let scaled;
    let src = if let Some((w, h)) = bounded_size(img.width(), img.height(), max_edge) {
        scaled = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
        &scaled
    } else {
        img
    };
    let mut buf = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(src.clone()).write_to(&mut buf, image::ImageFormat::Png)?;
    Ok(buf.into_inner())
}

pub fn sample_video_frames(path: &Path, n: usize) -> Result<Vec<ImageInput>> {
    let dur = bugle_platform::media_duration(path)?;
    let mut out = vec![];
    for i in 0..n.max(1) {
        let t = if n <= 1 { dur / 2.0 } else { dur * (i as f64 + 0.5) / n as f64 };
        if let Ok(f) = bugle_platform::video_frame(path, t) {
            out.push(ImageInput::png(encode_png_bounded(&f, 1280)?));
        }
    }
    if out.is_empty() {
        bail!("could not extract any frames from {}", path.display());
    }
    Ok(out)
}

/// Join OCR lines into text, inserting blank lines where the vertical gap is
/// clearly bigger than a line (paragraph breaks).
fn join_lines(lines: &[bugle_core::OcrLine]) -> String {
    let mut out = String::new();
    let mut prev: Option<&bugle_core::OcrLine> = None;
    for l in lines {
        if let Some(p) = prev {
            let same_row = (l.bbox.y - p.bbox.y).abs() < p.bbox.h * 0.5;
            if same_row {
                out.push_str("    ");
            } else {
                let gap = l.bbox.y - p.bbox.bottom();
                out.push('\n');
                if gap > p.bbox.h * 1.2 {
                    out.push('\n');
                }
            }
        }
        out.push_str(&l.text);
        prev = Some(l);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ocr_engine_selection() {
        assert_eq!(select_ocr_engine(None, "vision"), OcrEngine::Vision);
        assert_eq!(select_ocr_engine(None, ""), OcrEngine::Vision);
        assert_eq!(select_ocr_engine(None, "openai"), OcrEngine::Ai("openai".into()));
        assert_eq!(select_ocr_engine(Some("vision"), "openai"), OcrEngine::Vision);
        assert_eq!(select_ocr_engine(Some("Vision"), "openai"), OcrEngine::Vision);
        assert_eq!(select_ocr_engine(Some("ollama"), "vision"), OcrEngine::Ai("ollama".into()));
        assert_eq!(select_ocr_engine(Some(""), "ollama"), OcrEngine::Ai("ollama".into()));
    }

    #[test]
    fn format_inference() {
        use ImageFormat::*;
        assert_eq!(choose_image_format(None, Png, Some("shot.jpg")), Jpeg);
        assert_eq!(choose_image_format(None, Png, Some("~/x/shot.JPEG")), Jpeg);
        assert_eq!(choose_image_format(None, Png, Some("shot.webp")), Webp);
        assert_eq!(choose_image_format(None, Jpeg, Some("shot.tif")), Tiff);
        assert_eq!(choose_image_format(None, Jpeg, Some("shot")), Jpeg);
        assert_eq!(choose_image_format(None, Jpeg, Some("shot.bmp")), Jpeg);
        assert_eq!(choose_image_format(None, Webp, None), Webp);
        assert_eq!(choose_image_format(Some(Png), Jpeg, Some("shot.jpg")), Png);

        assert_eq!(match_extension(PathBuf::from("/t/shot.jpg"), Png), PathBuf::from("/t/shot.png"));
        assert_eq!(match_extension(PathBuf::from("/t/shot.jpeg"), Jpeg), PathBuf::from("/t/shot.jpeg"));
        assert_eq!(match_extension(PathBuf::from("/t/shot.TIF"), Tiff), PathBuf::from("/t/shot.TIF"));
        assert_eq!(match_extension(PathBuf::from("/t/shot"), Png), PathBuf::from("/t/shot"));
        assert_eq!(match_extension(PathBuf::from("/t/shot.dat"), Png), PathBuf::from("/t/shot.dat"));
    }

    #[test]
    fn oversized_images_fall_back_to_png() {
        use ImageFormat::*;
        assert_eq!(format_that_fits(Webp, 16_383, 16_383), Webp);
        assert_eq!(format_that_fits(Webp, 400, 16_384), Png);
        assert_eq!(format_that_fits(Jpeg, 65_535, 10), Jpeg);
        assert_eq!(format_that_fits(Jpeg, 65_536, 10), Png);
        assert_eq!(format_that_fits(Tiff, 100_000, 10), Tiff);

        let (dir, mut engine) = temp_engine();
        engine.config.screenshots.format = Webp;
        let tall = RgbaImage::new(2, 17_000);
        let save = |output: Option<&str>| save_plain(&engine, &tall, output).unwrap();
        let m = save(None);
        assert_eq!(m.path.extension().unwrap(), "png");
        assert_eq!(image::image_dimensions(&m.path).unwrap(), (2, 17_000));
        let asked = dir.path().join("asked.webp");
        assert_eq!(save(asked.to_str()).path, dir.path().join("asked.png"));
        assert!(!asked.exists(), "no empty file left behind");
        // Again: the PNG nobody named is not replaced.
        assert_eq!(save(asked.to_str()).path, dir.path().join("asked 2.png"));
        // One that was named is.
        assert_eq!(save(dir.path().join("asked.png").to_str()).path, dir.path().join("asked.png"));
    }

    fn save_plain(engine: &Engine, img: &RgbaImage, output: Option<&str>) -> Result<MediaItem> {
        engine.save_image(img, MediaKind::Screenshot, None, 90, output, &HashMap::new(), None, None, None)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    #[test]
    fn encoding_replaces_the_file_whole_or_not_at_all() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let img = RgbaImage::from_pixel(36, 36, image::Rgba([1, 2, 3, 255]));
        for f in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Webp, ImageFormat::Tiff] {
            let p = at(&format!("a.{}", f.extension()));
            encode_to_path(&img, f, 90, &p).unwrap();
            assert_eq!(image::open(&p).unwrap().to_rgba8().dimensions(), (36, 36), "{f:?}");
            std::fs::remove_file(&p).unwrap();
        }
        // The permissions any new file gets.
        std::fs::write(at("plain"), b"").unwrap();
        encode_to_path(&img, ImageFormat::Png, 90, &at("a.png")).unwrap();
        assert_eq!(mode(&at("a.png")), mode(&at("plain")));

        // A failed encode leaves the original, and nothing else.
        let before = std::fs::read(at("a.png")).unwrap();
        assert!(encode_to_path(&RgbaImage::new(1, 17_000), ImageFormat::Webp, 90, &at("a.png")).is_err());
        assert_eq!(std::fs::read(at("a.png")).unwrap(), before);
        assert!(encode_to_path(&RgbaImage::new(1, 17_000), ImageFormat::Webp, 90, &at("new.webp")).is_err());
        assert_eq!(names(dir.path()), ["a.png", "plain"]);

        // A read-only file is refused, although its folder is writable.
        std::fs::set_permissions(at("a.png"), std::fs::Permissions::from_mode(0o444)).unwrap();
        assert!(encode_to_path(&img, ImageFormat::Png, 90, &at("a.png")).is_err());
        assert_eq!(std::fs::read(at("a.png")).unwrap(), before);

        // Through a symlink, keeping the link and the file's own mode.
        std::fs::set_permissions(at("a.png"), std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink("a.png", at("link.png")).unwrap();
        encode_to_path(&RgbaImage::new(5, 5), ImageFormat::Png, 90, &at("link.png")).unwrap();
        assert!(std::fs::symlink_metadata(at("link.png")).unwrap().is_symlink());
        assert_eq!((image::image_dimensions(at("a.png")).unwrap(), mode(&at("a.png"))), ((5, 5), 0o640));
    }

    #[test]
    fn transparency_is_white_in_a_jpeg() {
        let px = |a| RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, a]));
        assert_eq!(on_white(&px(0)).get_pixel(0, 0).0, [255; 3]);
        assert_eq!(on_white(&px(255)).get_pixel(0, 0).0, [0; 3]);
        assert_eq!(on_white(&px(102)).get_pixel(0, 0).0, [153; 3]);
        assert_eq!(on_white(&RgbaImage::from_pixel(1, 1, image::Rgba([10, 20, 30, 255]))).get_pixel(0, 0).0, [10, 20, 30]);

        let dir = tempfile::tempdir().unwrap();
        let (jpg, png) = (dir.path().join("a.jpg"), dir.path().join("a.png"));
        encode_to_path(&RgbaImage::new(16, 16), ImageFormat::Jpeg, 90, &jpg).unwrap();
        assert!(image::open(&jpg).unwrap().to_rgb8().pixels().all(|p| p.0.iter().all(|c| *c > 250)));
        encode_to_path(&RgbaImage::new(16, 16), ImageFormat::Png, 90, &png).unwrap();
        assert_eq!(image::open(&png).unwrap().to_rgba8().get_pixel(0, 0).0[3], 0);
    }

    #[test]
    fn output_paths_are_absolute_and_their_folders_exist() {
        let (dir, mut engine) = temp_engine();
        let vars = HashMap::new();
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(engine.output_name(Some("rel.png"), &vars).unwrap(), OutputName::Given(cwd.join("rel.png")));
        assert_eq!(engine.output_name(Some("./rel.png"), &vars).unwrap(), OutputName::Given(cwd.join("rel.png")));
        assert!(engine.output_name(Some(""), &vars).is_err());

        engine.config.general.filename_template = "{year}/{nope}/shot".into();
        let year = chrono::Local::now().format("%Y").to_string();
        let out = dir.path().join("out");
        let shot = |dir: &Path| OutputName::New { dir: dir.join(&year), stem: "shot".into() };
        assert_eq!(engine.output_name(None, &vars).unwrap(), shot(&out));
        assert!(out.join(&year).is_dir());
        let other = dir.path().join("other");
        std::fs::create_dir(&other).unwrap();
        assert_eq!(engine.output_name(other.to_str(), &vars).unwrap(), shot(&other));
        let m = save_plain(&engine, &RgbaImage::new(2, 2), None).unwrap();
        assert_eq!(m.path, out.join(&year).join("shot.png"));

        engine.config.general.filename_template = "../shot".into();
        let e = save_plain(&engine, &RgbaImage::new(2, 2), None).unwrap_err();
        assert!(matches!(e.downcast_ref::<BugleError>(), Some(BugleError::Invalid(_))), "{e:#}");
    }

    /// The template's time has whole seconds, so captures in the same second
    /// want the same name: each must still get a file of its own.
    #[test]
    fn captures_at_the_same_time_do_not_share_a_file() {
        let (dir, mut engine) = temp_engine();
        engine.config.general.filename_template = "shot".into();
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        for output in [None, folder.to_str()] {
            let saved: Vec<MediaItem> = std::thread::scope(|s| {
                let saves: Vec<_> = (1..=12u32).map(|w| (w, &engine)).map(|(w, e)| s.spawn(move || save_plain(e, &RgbaImage::new(w, 1), output).unwrap())).collect();
                saves.into_iter().map(|t| t.join().unwrap()).collect()
            });
            for m in &saved {
                assert_eq!(image::image_dimensions(&m.path).unwrap().0, m.width.unwrap(), "{} holds another capture", m.path.display());
            }
            let in_dir = saved[0].path.parent().unwrap();
            assert_eq!(names(in_dir).iter().filter(|n| n.ends_with(".png")).count(), 12);
        }

        // A save that fails gives its name back.
        let before = names(&folder);
        let e = engine.save_image(&RgbaImage::new(0, 0), MediaKind::Screenshot, ImageFormat::Png, 90, folder.to_str(), &HashMap::new(), None, None, None);
        assert!(e.is_err());
        assert_eq!(names(&folder), before);
    }

    #[test]
    fn save_errors_name_the_path() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, mut engine) = temp_engine();
        let out = engine.config.save_dir();
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o500)).unwrap();
        let e = format!("{:#}", save_plain(&engine, &RgbaImage::new(2, 2), None).unwrap_err());
        assert!(e.contains("could not save to") && e.contains(out.to_str().unwrap()) && e.contains("denied"), "{e}");
        engine.config.general.save_dir = out.join("sub").display().to_string();
        let e = format!("{:#}", save_plain(&engine, &RgbaImage::new(2, 2), None).unwrap_err());
        assert!(e.contains("could not create the folder") && e.contains("denied"), "{e}");
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o700)).unwrap();

        // Written but not recorded: the error says where the file is.
        engine.history = History::open(dir.path().join("gone/history.jsonl")).unwrap();
        std::fs::remove_dir_all(dir.path().join("gone")).unwrap();
        let shot = dir.path().join("shot.png");
        let e = save_plain(&engine, &RgbaImage::new(2, 2), shot.to_str()).unwrap_err();
        assert!(format!("{e:#}").contains("shot.png, but not added to the history") && shot.exists(), "{e:#}");
        let e = rescue_unsaved_with(e, None, || panic!("the file is there; the clipboard is left alone"));
        assert!(!format!("{e:#}").contains("clipboard"), "{e:#}");
    }

    #[test]
    fn a_capture_that_cannot_be_saved_goes_to_the_clipboard() {
        let unsaved = || anyhow::Error::new(BugleError::Invalid("bad template".into())).context("could not save to /x.png");
        for copy in [None, Some(true)] {
            let mut copied = false;
            let e = rescue_unsaved_with(unsaved(), copy, || {
                copied = true;
                Ok(())
            });
            assert!(copied);
            let msg = format!("{e:#}");
            assert!(msg.starts_with("not saved, but copied to the clipboard: could not save to /x.png"), "{msg}");
            assert!(matches!(e.downcast_ref::<BugleError>(), Some(BugleError::Invalid(_))), "the type survives");
        }
        let e = rescue_unsaved_with(unsaved(), Some(false), || panic!("asked not to copy"));
        assert!(format!("{e:#}").starts_with("could not save to"));
        let e = format!("{:#}", rescue_unsaved_with(unsaved(), None, || bail!("no pasteboard")));
        assert!(e.contains("nor copied to the clipboard (no pasteboard)") && e.contains("/x.png"), "{e}");
    }

    #[test]
    fn files_given_by_relative_path_are_recorded_absolute() {
        let (_dir, engine) = temp_engine();
        let local = tempfile::Builder::new().prefix("bugle-relative-test-").suffix(".png").tempfile_in(".").unwrap();
        RgbaImage::new(3, 3).save(local.path()).unwrap();
        let name = local.path().file_name().unwrap().to_str().unwrap();
        let m = engine.resolve_media(name).unwrap();
        assert_eq!(m.path, std::env::current_dir().unwrap().join(name));
        assert_eq!(m.width, Some(3));
    }

    #[test]
    fn bounded_encode_never_zero() {
        assert_eq!(bounded_size(100, 50, 1600), None);
        assert_eq!(bounded_size(3200, 1600, 1600), Some((1600, 800)));
        // max_edge 0 is clamped up, extreme aspect ratios keep a 1px side.
        assert_eq!(bounded_size(4000, 2, 0), Some((MIN_MAX_EDGE, 1)));
        assert_eq!(bounded_size(1, 100_000, 1600), Some((1, 1600)));
        assert_eq!(bounded_size(20_000, 10_000, u32::MAX), Some((MAX_MAX_EDGE, 4096)));

        let img = RgbaImage::new(5000, 3);
        let png = encode_png_bounded(&img, 0).unwrap();
        let decoded = image::load_from_memory(&png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (MIN_MAX_EDGE, 1));
    }

    #[test]
    fn crop_region_rejects_bad_regions() {
        let img = RgbaImage::new(100, 100);
        assert!(crop_region(&img, Some(Rect::new(f64::NAN, 0.0, 10.0, 10.0))).is_err());
        assert!(crop_region(&img, Some(Rect::new(200.0, 0.0, 10.0, 10.0))).is_err());
        let (c, off) = crop_region(&img, Some(Rect::new(90.0, 10.0, 50.0, 20.0))).unwrap();
        assert_eq!((c.width(), c.height(), off), (10, 20, (90.0, 10.0)));
    }

    fn temp_engine() -> (tempfile::TempDir, Engine) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.general.save_dir = dir.path().join("out").display().to_string();
        config.general.history_path = Some(dir.path().join("history.jsonl").display().to_string());
        let engine = Engine::new(config, false).unwrap();
        (dir, engine)
    }

    #[test]
    fn helper_processes_get_the_same_config() {
        let (_dir, mut engine) = temp_engine();
        let args = |e: &Engine| e.helper_command("select").unwrap().get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(args(&engine), ["select"]);
        engine.config_path = Some("/my configs/bugle.toml".into());
        assert_eq!(args(&engine), ["--config", "/my configs/bugle.toml", "select"]);
        // Errors that send the user to the config name that one.
        let m = save_plain(&engine, &RgbaImage::new(1, 1), None).unwrap();
        let e = engine.sync_media(&m.id).unwrap_err().to_string();
        assert!(e.contains("/my configs/bugle.toml"), "{e}");
    }

    /// A host that answers the picker with a fixed result.
    struct FakeHost(Option<WindowInfo>);

    impl UiHost for FakeHost {
        fn select_area(&self) -> Result<Option<Rect>> {
            Ok(None)
        }
        fn pin(&self, _: Vec<u8>, _: Option<Rect>, _: f64) -> Result<()> {
            Ok(())
        }
        fn pick_window(&self) -> Result<Option<WindowInfo>> {
            Ok(self.0.clone())
        }
    }

    /// A host whose area selection answers with a fixed rect.
    struct AreaHost(Rect);

    impl UiHost for AreaHost {
        fn select_area(&self) -> Result<Option<Rect>> {
            Ok(Some(self.0))
        }
        fn pin(&self, _: Vec<u8>, _: Option<Rect>, _: f64) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn select_area_or_window_falls_back_to_the_plain_selection() {
        let (_dir, mut engine) = temp_engine();
        let r = Rect::new(10.0, 20.0, 300.0, 200.0);
        engine.ui_host = Some(Arc::new(AreaHost(r)));
        // A host runs its own sessions: no in-process Space toggle.
        assert!(engine.config.screenshots.window_picker);
        assert!(matches!(engine.select_area_or_window().unwrap(), Some(pick::Picked::Area(a)) if a == r));
        engine.config.screenshots.window_picker = false;
        assert!(matches!(engine.select_area_or_window().unwrap(), Some(pick::Picked::Area(a)) if a == r));
        // The host cancelling is `None`.
        engine.ui_host = Some(Arc::new(FakeHost(None)));
        assert!(engine.select_area_or_window().unwrap().is_none());
    }

    /// A host that only implements the required methods.
    struct OldHost;

    impl UiHost for OldHost {
        fn select_area(&self) -> Result<Option<Rect>> {
            Ok(None)
        }
        fn pin(&self, _: Vec<u8>, _: Option<Rect>, _: f64) -> Result<()> {
            Ok(())
        }
    }

    fn is_no_host(e: &anyhow::Error) -> bool {
        matches!(e.downcast_ref::<BugleError>(), Some(BugleError::NoUiHost(_)))
    }

    /// The menu-bar app's *Pin Latest* and the smoke test's old pin step met
    /// a history entry whose file had been deleted as "frame extraction
    /// failed: The operation could not be completed".
    #[test]
    fn load_image_reports_a_missing_file() {
        let (dir, engine) = temp_engine();
        engine.history.push(&MediaItem::new(MediaKind::Video, dir.path().join("gone.mp4"))).unwrap();
        let e = engine.load_image("latest").unwrap_err();
        assert!(matches!(e.downcast_ref::<BugleError>(), Some(BugleError::MediaNotFound(_))), "{e:#}");
        let msg = format!("{e:#}");
        assert!(msg.contains("file not found at") && msg.contains("gone.mp4"), "{msg}");
    }

    #[test]
    fn load_image_refuses_a_directory() {
        let (dir, engine) = temp_engine();
        let e = engine.load_image(&dir.path().display().to_string()).unwrap_err();
        assert!(matches!(e.downcast_ref::<BugleError>(), Some(BugleError::Invalid(_))), "{e:#}");
        assert!(format!("{e:#}").contains("is a directory"), "{e:#}");
        // A directory in history (a path that was a file once) is no different.
        engine.history.push(&MediaItem::new(MediaKind::Screenshot, dir.path())).unwrap();
        let e = engine.load_image("latest").unwrap_err();
        assert!(matches!(e.downcast_ref::<BugleError>(), Some(BugleError::Invalid(_))), "{e:#}");
    }

    #[test]
    fn load_image_reads_a_gif_with_the_image_decoder() {
        // AVFoundation cannot open a GIF ("Cannot Open").
        let (dir, engine) = temp_engine();
        let gif = dir.path().join("clip.gif");
        RgbaImage::from_pixel(30, 20, image::Rgba([200, 40, 40, 255])).save(&gif).unwrap();
        engine.history.push(&MediaItem::new(MediaKind::Gif, &gif)).unwrap();
        let (m, img) = engine.load_image("latest").unwrap();
        assert_eq!((m.kind, img.dimensions()), (MediaKind::Gif, (30, 20)));
    }

    #[test]
    fn load_image_reads_the_first_frame_of_a_video() {
        let (dir, engine) = temp_engine();
        let mp4 = dir.path().join("clip.mp4");
        let fixture = bugle_platform::ToneFixture { tracks: 1, seconds: 1.0, video: true, ..Default::default() };
        bugle_platform::write_tone_fixture(&mp4, &fixture).unwrap();
        let (m, img) = engine.load_image(&mp4.display().to_string()).unwrap();
        assert_eq!((m.kind, img.dimensions()), (MediaKind::Video, (64, 64)));
    }

    #[tokio::test]
    async fn describe_samples_a_gif_with_the_image_decoder() {
        // Describing a GIF went through AVFoundation and failed with "could
        // not extract any frames" before any provider was asked.
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.general.save_dir = dir.path().join("out").display().to_string();
        config.general.history_path = Some(dir.path().join("history.jsonl").display().to_string());
        // A `command` provider is handed the first sampled frame as a PNG.
        let provider = bugle_core::config::ProviderConfig {
            kind: "command".into(),
            command: vec!["/usr/bin/file".into(), "-b".into(), "{input}".into()],
            ..Default::default()
        };
        config.ai.providers.insert("file".into(), provider);
        config.ai.default_vision = Some("file".into());
        let engine = Engine::new(config, false).unwrap();
        let gif = dir.path().join("clip.gif");
        RgbaImage::from_pixel(30, 20, image::Rgba([200, 40, 40, 255])).save(&gif).unwrap();
        let req = DescribeRequest { source: gif.display().to_string(), prompt: None, provider: None, with_ocr: true };
        let r = engine.describe(&req).await.unwrap();
        assert!(r.description.starts_with("PNG image data, 30 x 20"), "{}", r.description);
        assert!(r.ocr.is_none(), "OCR grounding is for images only");
    }

    #[test]
    fn pick_window_without_a_host_says_what_to_do() {
        let (_dir, engine) = temp_engine();
        let e = engine.pick_window().unwrap_err();
        assert!(is_no_host(&e), "{e:#}");
        let msg = format!("{e:#}");
        assert!(msg.contains("menu-bar app") && msg.contains("list_windows"), "{msg}");
    }

    #[test]
    fn in_process_overlays_offer_the_picker_on_the_main_thread_only() {
        let (_dir, mut engine) = temp_engine();
        let target = bugle_core::CaptureTarget::PickWindow;
        assert!(is_no_host(&engine.check_target_host(&target).unwrap_err()));
        // The CLI shows its overlays in-process, but on the main thread
        // only: off it (tests run on worker threads) the target is refused
        // up front and the picker refuses without showing anything.
        engine.main_thread_ui = true;
        assert!(is_no_host(&engine.check_target_host(&target).unwrap_err()));
        assert!(is_no_host(&engine.pick_window().unwrap_err()));
        assert!(!engine.in_process_picker(), "no Space toggle off the main thread");
    }

    #[test]
    fn pick_window_goes_through_the_host() {
        let (_dir, mut engine) = temp_engine();
        let w = WindowInfo {
            id: 42,
            pid: 7,
            owner: "App".into(),
            title: "Doc".into(),
            frame: Rect::new(0.0, 0.0, 400.0, 300.0),
            layer: 0,
            on_screen: true,
            alpha: 1.0,
        };
        engine.ui_host = Some(Arc::new(FakeHost(Some(w))));
        assert_eq!(engine.pick_window().unwrap().id, 42);

        engine.ui_host = Some(Arc::new(FakeHost(None)));
        let e = engine.pick_window().unwrap_err();
        assert!(matches!(e.downcast_ref::<BugleError>(), Some(BugleError::Cancelled)), "{e:#}");

        engine.ui_host = Some(Arc::new(OldHost));
        assert!(is_no_host(&engine.pick_window().unwrap_err()));
    }

    #[test]
    fn history_id_beats_relative_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.general.save_dir = dir.path().join("out").display().to_string();
        config.general.history_path = Some(dir.path().join("history.jsonl").display().to_string());
        let engine = Engine::new(config, false).unwrap();

        // A file in the working directory whose name equals a media id.
        let local = tempfile::Builder::new().prefix("bugle-resolve-test-").tempfile_in(".").unwrap();
        let name = local.path().file_name().unwrap().to_str().unwrap().to_string();
        let stored = dir.path().join("stored.png");
        RgbaImage::new(2, 2).save(&stored).unwrap();
        let mut item = MediaItem::new(MediaKind::Screenshot, &stored);
        item.id = name.clone();
        engine.history.push(&item).unwrap();

        assert_eq!(engine.resolve_media(&name).unwrap().path, stored);
        // With a separator it is a path again.
        let explicit = format!("./{name}");
        assert_eq!(engine.resolve_media(&explicit).unwrap().path, std::env::current_dir().unwrap().join(&name));
        // Absolute paths resolve to files; unknown names are not found.
        assert_eq!(engine.resolve_media(stored.to_str().unwrap()).unwrap().path, stored);
        let missing = engine.resolve_media("no-such-id-or-file").unwrap_err();
        assert!(matches!(missing.downcast_ref::<BugleError>(), Some(BugleError::MediaNotFound(_))));
    }
}
