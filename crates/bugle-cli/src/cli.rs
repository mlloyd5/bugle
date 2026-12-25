use anyhow::{anyhow, bail, Context, Result};
use bugle_core::audio_mix::AudioMixOverrides;
use bugle_markup::{Annotation, Shape, Style};
use bugle_core::{
    BugleError, CaptureOptions, CaptureRequest, CaptureTarget, Config, DescribeRequest, ImageFormat, OcrOptions, Point, RecordRequest,
    RecordingFormat, RecordingState, Rect, ScrollCaptureRequest, SubtitleFormat,
};
use bugle_engine::Engine;
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Heading of the options every command takes, so a command's own come first.
const GLOBAL: &str = "Global options";

const EXAMPLES: &str = "\
Examples:
  bugle capture                       drag over an area to capture it
  bugle capture window --app Safari   capture Safari's front window
  bugle record start --seconds 10     record for ten seconds
  bugle ocr                           print the text in the latest capture
  bugle annotate --box 40,60,200,30   outline part of the latest capture
  bugle mcp                           let an AI agent use Bugle

Commands that take a SOURCE accept `latest` (the default), an id from
`bugle history` or its first characters, or a file path.

macOS asks for Screen Recording access the first time; see `bugle permissions`.
Settings are in the file `bugle config path` prints.";

#[derive(Parser, Debug)]
#[command(name = "bugle", version, about = "Screenshots, recordings, OCR and AI actions for macOS.", long_about = None)]
#[command(after_help = EXAMPLES)]
pub struct Cli {
    /// Print JSON instead of text, for commands that have a result to print.
    #[arg(long, global = true, help_heading = GLOBAL)]
    pub json: bool,
    /// Log debugging details to stderr.
    #[arg(short, long, global = true, help_heading = GLOBAL)]
    pub verbose: bool,
    /// Config file to use instead of `~/Library/Application Support/bugle/config.toml`; it must exist.
    #[arg(long, global = true, env = "BUGLE_CONFIG", value_name = "FILE", hide_env_values = true, help_heading = GLOBAL)]
    pub config: Option<PathBuf>,
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Take a screenshot of a screen, window or area.
    Capture(CaptureArgs),
    /// Scroll through a long page and save it as one tall image.
    Scroll(ScrollArgs),
    /// Record the screen to a video or GIF.
    Record {
        #[command(subcommand)]
        cmd: RecordCmd,
    },
    /// Print the text in an image.
    Ocr(OcrArgs),
    /// Describe an image or recording with an AI vision model.
    Describe(DescribeArgs),
    /// Print what is said in a recording, as SRT subtitles.
    Transcribe(TranscribeArgs),
    /// Transcribe a recording into a subtitle file next to it.
    Subtitles(SubtitlesArgs),
    /// Trim, cut, zoom or convert a recording; the original is kept.
    Edit(EditArgs),
    /// Draw arrows, boxes, text, redactions or a background onto a copy of an image.
    #[command(name = "annotate")]
    Markup(MarkupArgs),
    /// Float an image above all windows until Esc or a double-click.
    Pin(PinArgs),
    /// Drag a rectangle on screen and print it as `x,y,w,h`, for --rect.
    Select,
    /// List displays with their ids, sizes and scale factors.
    Displays,
    /// List open windows with their ids, front-most first.
    Windows {
        /// Include off-screen and system windows.
        #[arg(long)]
        all: bool,
    },
    /// List recent captures and recordings, newest first.
    ///
    /// Entries whose file was deleted are hidden.
    History {
        /// How many entries to show.
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
        #[command(subcommand)]
        cmd: Option<HistoryCmd>,
    },
    /// Remove a capture from history, and with --file from the disk.
    Delete {
        /// Id from `bugle history`, or its first characters.
        id: String,
        /// Also delete the file on disk.
        #[arg(long)]
        file: bool,
    },
    /// Put a capture on the clipboard.
    Copy {
        /// What to use: `latest`, an id from `bugle history` or its first characters, or a file path.
        #[arg(default_value = "latest")]
        source: String,
    },
    /// Open a capture in its default app.
    Open {
        /// What to use: `latest`, an id from `bugle history` or its first characters, or a file path.
        #[arg(default_value = "latest")]
        source: String,
    },
    /// Send a capture to your sync folder or S3 bucket, set in `[sync]` in the config.
    Sync {
        /// What to use: `latest`, an id from `bugle history` or its first characters, or a file path.
        #[arg(default_value = "latest")]
        source: String,
    },
    /// Ask an AI text model a question (no image).
    Ask {
        /// The question, as one quoted argument.
        prompt: String,
        /// AI provider to use, by its name in `bugle providers` [default: `default_text` in the config].
        #[arg(long, value_name = "NAME")]
        provider: Option<String>,
        /// System prompt: standing instructions for the model. The provider's own is only for images.
        #[arg(long, value_name = "TEXT")]
        system: Option<String>,
    },
    /// List the AI providers in the config and what each can do.
    Providers,
    /// Show which macOS permissions Bugle has.
    ///
    /// Started from a terminal, Bugle uses the terminal app's permissions.
    Permissions {
        /// Prompt macOS for Screen Recording and Accessibility access.
        #[arg(long)]
        request: bool,
    },
    /// Create, show or locate the config file.
    Config {
        #[command(subcommand)]
        cmd: ConfigCmd,
    },
    /// Run the HTTP API for agents and scripts until Ctrl-C (alias: jameson).
    #[command(alias = "jameson")]
    Serve {
        /// Address to listen on, HOST:PORT [default: `[api] bind` in the config, 127.0.0.1:4848].
        #[arg(long, value_name = "HOST:PORT")]
        bind: Option<String>,
        /// Secret every request must send as `Authorization: Bearer TOKEN` [default: `[api] token` in the config].
        ///
        /// Other users of this Mac can read command lines, so BUGLE_TOKEN or
        /// the config is the better place for it.
        #[arg(long, env = "BUGLE_TOKEN", hide_env_values = true)]
        token: Option<String>,
    },
    /// Run the MCP server for AI agents, on stdin and stdout (alias: parker).
    ///
    /// Not meant to be run by hand: an MCP client starts it. For example:
    /// `claude mcp add bugle -- /path/to/bugle mcp`
    #[command(alias = "parker")]
    Mcp,
}

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
pub enum TargetKind {
    /// One display: the main one, or --display.
    Screen,
    /// A window by id, title or app; the front-most one without them.
    Window,
    /// The rectangle given with --rect.
    Area,
    /// Drag an area; with `[screenshots] window_picker`, Space switches to
    /// the window picker and back.
    Interactive,
    /// Click a window in the window picker.
    PickWindow,
    /// Every display, in one image.
    All,
}

#[derive(Args, Debug, Clone)]
pub struct TargetArgs {
    /// What to capture [default: what the options below name, else interactive in a terminal, screen in a script].
    #[arg(value_enum)]
    pub kind: Option<TargetKind>,
    /// Screen: the display with this id, from `bugle displays`.
    #[arg(long, value_name = "ID")]
    pub display: Option<u32>,
    /// Window: the one with this id, from `bugle windows`.
    #[arg(long = "window-id", short = 'w', value_name = "ID")]
    pub window_id: Option<u32>,
    /// Window: the front-most one whose title contains this.
    #[arg(long, short = 't', value_name = "TEXT")]
    pub title: Option<String>,
    /// Window: the front-most one of an app whose name contains this.
    #[arg(long, short = 'a', value_name = "NAME")]
    pub app: Option<String>,
    /// Area: this rectangle in screen points; `bugle select` prints one.
    #[arg(long, short = 'r', value_name = "X,Y,W,H", allow_hyphen_values = true)]
    pub rect: Option<String>,
}

impl TargetArgs {
    fn resolve(&self, default_interactive: bool) -> Result<CaptureTarget> {
        let kind = self.kind.unwrap_or({
            if self.rect.is_some() {
                TargetKind::Area
            } else if self.window_id.is_some() || self.title.is_some() || self.app.is_some() {
                TargetKind::Window
            } else if self.display.is_some() {
                TargetKind::Screen
            } else if default_interactive {
                TargetKind::Interactive
            } else {
                TargetKind::Screen
            }
        });
        Ok(match kind {
            TargetKind::Screen => CaptureTarget::Screen { display: self.display },
            TargetKind::Window => CaptureTarget::Window { id: self.window_id, title: self.title.clone(), owner: self.app.clone() },
            TargetKind::Area => CaptureTarget::Area {
                rect: Rect::parse(self.rect.as_deref().ok_or_else(|| anyhow!("--rect x,y,w,h is required for area"))?)
                    .ok_or_else(|| anyhow!("bad --rect; expected x,y,w,h"))?,
            },
            TargetKind::Interactive => CaptureTarget::Interactive,
            TargetKind::PickWindow => CaptureTarget::PickWindow,
            TargetKind::All => CaptureTarget::AllScreens,
        })
    }
}

#[derive(Args, Debug)]
pub struct CaptureArgs {
    #[command(flatten)]
    pub target: TargetArgs,
    /// Seconds to wait before capturing (self-timer).
    #[arg(long, short = 'd', value_name = "SECONDS")]
    pub delay: Option<f64>,
    /// Image format: png, jpeg, webp or tiff [default: the extension of --output, else the config's].
    #[arg(long, short = 'f')]
    pub format: Option<ImageFormat>,
    /// JPEG quality, 1 to 100 [default: from the config].
    #[arg(long, short = 'q', value_name = "1-100")]
    pub quality: Option<u8>,
    /// Copy to the clipboard too.
    #[arg(long, short = 'c')]
    pub copy: bool,
    /// Save to this file or folder instead of the save folder; an existing file is replaced.
    #[arg(long, short = 'o', value_name = "PATH")]
    pub output: Option<String>,
    /// A note stored with the capture in history.
    #[arg(long, short = 'l', value_name = "TEXT")]
    pub label: Option<String>,
    /// Drop the window shadow.
    #[arg(long)]
    pub no_shadow: bool,
    /// Include the mouse cursor.
    #[arg(long)]
    pub cursor: bool,
    /// Print the text in the capture too.
    #[arg(long)]
    pub ocr: bool,
    /// Describe the capture with the default AI vision provider too.
    #[arg(long)]
    pub describe: bool,
    /// Pin the result to the screen afterwards.
    #[arg(long)]
    pub pin: bool,
    /// Open the result afterwards.
    #[arg(long)]
    pub open: bool,
}

#[derive(Args, Debug)]
pub struct ScrollArgs {
    /// Area to scroll, in screen points; without it, drag one on screen (Space:
    /// pick a window instead, with `[screenshots] window_picker`).
    #[arg(long, short = 'r', value_name = "X,Y,W,H", allow_hyphen_values = true)]
    pub rect: Option<String>,
    /// Stop after this many steps, even if the page goes on.
    #[arg(long, default_value_t = 40, value_name = "N")]
    pub max_frames: u32,
    /// Scroll wheel lines per step (negative = down/forward).
    #[arg(long, default_value_t = -8, allow_negative_numbers = true, value_name = "LINES")]
    pub step: i32,
    /// Milliseconds to wait after each step for the page to settle; raise it for slow pages.
    #[arg(long, default_value_t = 350, value_name = "MS")]
    pub settle_ms: u64,
    /// Scroll sideways instead of down.
    #[arg(long)]
    pub horizontal: bool,
    /// Save to this file or folder instead of the save folder; an existing file is replaced.
    #[arg(long, short = 'o', value_name = "PATH")]
    pub output: Option<String>,
    /// Copy to the clipboard too.
    #[arg(long, short = 'c')]
    pub copy: bool,
    /// Seconds to wait before starting (time to hover the scrollable view).
    #[arg(long, short = 'd', default_value_t = 2.0, value_name = "SECONDS")]
    pub delay: f64,
}

#[derive(Subcommand, Debug)]
pub enum RecordCmd {
    /// Record until Ctrl-C, or for --seconds.
    Start(Box<RecordArgs>),
    /// Explain how to stop a recording.
    ///
    /// That is Ctrl-C in the `record start` terminal, or the `record_stop`
    /// action of a running API/MCP server.
    Stop,
    /// Explain where to see a recording's status.
    ///
    /// A recording belongs to the process that started it; use the server's
    /// `record_status` action for one started through the API/MCP server.
    Status,
}

#[derive(Args, Debug)]
pub struct RecordArgs {
    #[command(flatten)]
    pub target: TargetArgs,
    /// File format.
    #[arg(long, short = 'f', value_enum, default_value = "mp4")]
    pub format: RecordFormatArg,
    /// Frames per second: GIF 1 to 30, video 1 to 60 [default: from the config].
    ///
    /// For video it applies to the ScreenCaptureKit recorder only (used with
    /// --system-audio, --cursor-events, --hide-cursor, or `[recordings]
    /// backend = "stream"`); the system recorder chooses its own.
    #[arg(long, value_name = "N")]
    pub fps: Option<u32>,
    /// Record the microphone.
    #[arg(long, short = 'm')]
    pub mic: bool,
    /// Record system audio (uses the ScreenCaptureKit recorder).
    #[arg(long)]
    pub system_audio: bool,
    /// Fold the microphone and system audio into one audio track.
    #[arg(long)]
    pub mix_audio: bool,
    /// Microphone level: 1.0 = unchanged, 2.0 = twice the amplitude.
    ///
    /// In the mixed track it is a linear factor on the microphone's default
    /// share of the mix (1/2 with two sources), on a separate track a factor
    /// on the track as recorded.
    #[arg(long, value_name = "GAIN")]
    pub mic_gain: Option<f32>,
    /// System-audio level, as --mic-gain.
    #[arg(long, value_name = "GAIN")]
    pub system_gain: Option<f32>,
    /// Lower system audio while the microphone is active (mixed or separate tracks).
    #[arg(long, overrides_with = "no_duck")]
    pub duck: bool,
    /// Do not duck system audio, whatever the config says.
    #[arg(long, overrides_with = "duck")]
    pub no_duck: bool,
    /// How far ducking lowers system audio, in dB.
    #[arg(long, value_name = "DB")]
    pub duck_amount: Option<f32>,
    /// Stop automatically after this many seconds.
    #[arg(long, short = 's')]
    pub seconds: Option<f64>,
    /// Highlight mouse clicks.
    #[arg(long)]
    pub clicks: bool,
    /// Log pointer moves and clicks to `<file>.events.json` next to the recording
    /// (used by `bugle edit --zoom / --smooth-cursor`).
    #[arg(long)]
    pub cursor_events: bool,
    /// Leave the pointer out of the frames (implies --cursor-events; an edit draws it back).
    #[arg(long)]
    pub hide_cursor: bool,
    /// Save to this file or folder instead of the save folder; an existing file is replaced.
    #[arg(long, short = 'o', value_name = "PATH")]
    pub output: Option<String>,
    /// A note stored with the recording in history.
    #[arg(long, short = 'l', value_name = "TEXT")]
    pub label: Option<String>,
    /// Write subtitles with the default AI transcriber when done.
    #[arg(long)]
    pub subtitles: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum RecordFormatArg {
    Mp4,
    Mov,
    Gif,
}

#[derive(Args, Debug)]
pub struct OcrArgs {
    /// What to use: `latest`, an id from `bugle history` or its first characters, or a file path.
    #[arg(default_value = "latest")]
    pub source: String,
    /// Recognition languages, e.g. en-US,de-DE.
    #[arg(long, value_name = "LANGS")]
    pub lang: Option<String>,
    /// Trade accuracy for speed (Apple Vision only).
    #[arg(long)]
    pub fast: bool,
    /// `vision` for Apple Vision on this Mac, or the name of an AI provider [default: from the config].
    #[arg(long, value_name = "NAME")]
    pub engine: Option<String>,
    /// Read only this part of the image, in pixels.
    #[arg(long, value_name = "X,Y,W,H")]
    pub region: Option<String>,
    /// Copy the text to the clipboard.
    #[arg(long, short = 'c')]
    pub copy: bool,
}

#[derive(Args, Debug)]
pub struct DescribeArgs {
    /// What to use: `latest`, an id from `bugle history` or its first characters, or a file path.
    #[arg(default_value = "latest")]
    pub source: String,
    /// What to ask about the image, instead of a general description.
    #[arg(long, short = 'p', value_name = "TEXT")]
    pub prompt: Option<String>,
    /// AI provider to use, by its name in `bugle providers` [default: `default_vision` in the config].
    #[arg(long, value_name = "NAME")]
    pub provider: Option<String>,
    /// Give the model the text Bugle reads in the image too.
    #[arg(long)]
    pub with_ocr: bool,
}

#[derive(Args, Debug)]
pub struct TranscribeArgs {
    /// What to use: `latest`, an id from `bugle history` or its first characters, or a file path.
    #[arg(default_value = "latest")]
    pub source: String,
    /// AI provider to use, by its name in `bugle providers` [default: `default_transcriber` in the config].
    #[arg(long, value_name = "NAME")]
    pub provider: Option<String>,
    /// Language spoken, as a code like `en` or `de` [default: detected by the provider].
    #[arg(long, value_name = "CODE")]
    pub language: Option<String>,
}

#[derive(Args, Debug)]
pub struct SubtitlesArgs {
    /// What to use: `latest`, an id from `bugle history` or its first characters, or a file path.
    #[arg(default_value = "latest")]
    pub source: String,
    /// Subtitle format: srt or vtt.
    #[arg(long, short = 'f', default_value = "srt")]
    pub format: String,
    /// AI provider to use, by its name in `bugle providers` [default: `default_transcriber` in the config].
    #[arg(long, value_name = "NAME")]
    pub provider: Option<String>,
    /// Language spoken, as a code like `en` or `de` [default: detected by the provider].
    #[arg(long, value_name = "CODE")]
    pub language: Option<String>,
    /// Write to this file instead of next to the recording.
    #[arg(long, short = 'o', value_name = "FILE")]
    pub output: Option<String>,
}

#[derive(Args, Debug)]
pub struct EditArgs {
    /// Recording to edit: `latest`, an id from `bugle history` or its first characters, or a .mp4/.mov/.m4v/.gif path.
    #[arg(default_value = "latest")]
    pub source: String,
    /// Start time: seconds (`12.5`), `m:ss`, or negative to count from the end.
    #[arg(long, short = 's', allow_hyphen_values = true, value_name = "TIME")]
    pub start: Option<String>,
    /// End time, same forms as --start (`-2` drops the last two seconds).
    #[arg(long, short = 'e', allow_hyphen_values = true, value_name = "TIME")]
    pub end: Option<String>,
    /// Remove a range: `START..END`, same time forms (`--cut 12..15 --cut 1:02..1:05`).
    /// Repeat for several cuts; the parts left are joined in one export.
    #[arg(long = "cut", allow_hyphen_values = true, value_name = "START..END")]
    pub cuts: Vec<String>,
    /// Export preset (see --list-presets). `original` re-encodes a cut that does not
    /// start on a keyframe so nothing before it stays in the file; `lossless` never does.
    #[arg(long, short = 'p', default_value = "original")]
    pub preset: String,
    /// Output frame rate: re-encodes a video (not with `lossless`), resamples a GIF.
    #[arg(long, value_name = "N")]
    pub fps: Option<u32>,
    /// Long edge of GIF output, in pixels.
    #[arg(long, value_name = "PIXELS")]
    pub max_size: Option<u32>,
    /// Zoom in on clicks: `--zoom` (2x) or `--zoom=FACTOR` (above 1, at most 4).
    /// Needs a recording made with --cursor-events.
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "2", value_name = "FACTOR")]
    pub zoom: Option<f64>,
    /// The zoom of one click, by its time in the recording: `--click-zoom 4.2=3`
    /// (seconds or m:ss, then the factor; 1 leaves that click out). Repeatable;
    /// overrides --zoom for that click, and without --zoom only these clicks zoom.
    #[arg(long, value_name = "TIME=FACTOR", value_parser = parse_click_zoom)]
    pub click_zoom: Vec<bugle_engine::ClickZoom>,
    /// Draw the pointer along a smoothed path (recordings made with --hide-cursor).
    #[arg(long)]
    pub smooth_cursor: bool,
    /// Save to this file or folder instead of the save folder.
    #[arg(long, short = 'o', value_name = "PATH")]
    pub output: Option<String>,
    /// A note stored with the result in history.
    #[arg(long, value_name = "TEXT")]
    pub label: Option<String>,
    /// Open the result when done.
    #[arg(long)]
    pub open: bool,
    /// List the export presets and exit.
    #[arg(long)]
    pub list_presets: bool,
}

#[derive(Args, Debug)]
pub struct MarkupArgs {
    /// What to use: `latest`, an id from `bugle history` or its first characters, or a file path.
    #[arg(default_value = "latest")]
    pub source: String,
    /// Annotations as a JSON document (a file, or `-` for stdin); see --schema.
    #[arg(long, short = 's', value_name = "FILE")]
    pub spec: Option<String>,
    /// Arrow from one point to another, in image pixels (repeatable).
    #[arg(long, value_name = "X1,Y1,X2,Y2")]
    pub arrow: Vec<String>,
    /// Rectangle outline (repeatable).
    #[arg(long = "box", value_name = "X,Y,W,H")]
    pub rect: Vec<String>,
    /// Text at a point (repeatable).
    #[arg(long, value_name = "X,Y:TEXT")]
    pub text: Vec<String>,
    /// Make an area unreadable by pixelating it (repeatable).
    #[arg(long, value_name = "X,Y,W,H")]
    pub redact: Vec<String>,
    /// Marker-pen highlight (repeatable).
    #[arg(long, value_name = "X,Y,W,H")]
    pub highlight: Vec<String>,
    /// Numbered circle: 1, 2, 3… in the order given (repeatable).
    #[arg(long, value_name = "X,Y")]
    pub counter: Vec<String>,
    /// Crop to this area first; the other positions then count from its corner.
    #[arg(long, value_name = "X,Y,W,H")]
    pub crop: Option<String>,
    /// Background around the image: sunset, ocean, forest, candy, mono, midnight, peach, mint,
    /// a colour like `#336699`, `gradient:#a,#b[,angle]`, none, or auto (`[markup] background` in the config).
    #[arg(long, value_name = "BACKGROUND", value_parser = parse_background)]
    pub canvas: Option<String>,
    /// Space between the image and the edge of the background, in pixels [default: 48 with --canvas].
    #[arg(long, value_name = "PIXELS")]
    pub padding: Option<u32>,
    /// Colour of what is drawn: a name like `red`, or `#336699`.
    #[arg(long)]
    pub color: Option<String>,
    /// Line width, in pixels.
    #[arg(long, value_name = "PIXELS")]
    pub stroke: Option<f32>,
    /// Save to this file or folder instead of the save folder; an existing file is replaced.
    #[arg(long, short = 'o', value_name = "PATH")]
    pub output: Option<String>,
    /// Copy the result to the clipboard too.
    #[arg(long, short = 'c')]
    pub copy: bool,
    /// Open the result when done.
    #[arg(long)]
    pub open: bool,
    /// Print an example JSON document with every shape and option, and exit.
    #[arg(long)]
    pub schema: bool,
}

#[derive(Args, Debug)]
pub struct PinArgs {
    /// What to use: `latest`, an id from `bugle history` or its first characters, or a file path.
    #[arg(default_value = "latest")]
    pub source: String,
    /// Where to put it, in screen points; a negative X or Y means the top right corner, a width and height of 0 the image's own size [default: top right].
    #[arg(long, value_name = "X,Y,W,H", allow_hyphen_values = true)]
    pub at: Option<String>,
    /// How opaque it is, from 0 to 1.
    #[arg(long, default_value_t = 1.0, value_name = "0-1")]
    pub opacity: f64,
}

#[derive(Subcommand, Debug)]
pub enum HistoryCmd {
    /// Remove history entries whose file was deleted; no file is touched.
    ///
    /// Entries on an unmounted volume or an empty mount point, with a synced
    /// URL, or recorded in the last minute are kept.
    Prune {
        /// List what would be removed without changing the history.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ConfigCmd {
    /// Write a config file with the default settings, unless there is one.
    Init,
    /// Print the settings in use as TOML, with secrets shown as "***".
    Show {
        /// Print tokens, API keys and auth headers in the clear.
        #[arg(long)]
        reveal: bool,
    },
    /// Print where the config file is, or would be.
    Path,
}

/// The config file to use: the one given with --config or BUGLE_CONFIG, else
/// the default. A leading `~` is expanded, because the shell leaves it alone
/// in `--config=~/x` and in `claude mcp add -e BUGLE_CONFIG=~/x`.
fn config_path(given: Option<&Path>) -> PathBuf {
    match given {
        Some(p) => p.to_str().map_or_else(|| p.to_path_buf(), bugle_core::config::expand_tilde),
        None => Config::default_path(),
    }
}

/// Load the config. Only the default file may be missing: silently running on
/// defaults after a typo in a given path would use another history, save
/// folder and API token than the user asked for.
fn load_config(given: Option<&Path>) -> Result<Config> {
    let path = config_path(given);
    if given.is_some() && matches!(path.try_exists(), Ok(false)) {
        bail!("there is no config file at {} (given with --config or BUGLE_CONFIG); `config init` creates one there", path.display());
    }
    Config::load_from(&path)
}

/// Name for `--canvas`, checked here because an unknown one would only leave
/// the background out.
fn parse_background(s: &str) -> Result<String> {
    let name = s.trim();
    // Resolved by the engine, which knows the config; it matches lower case.
    if name.eq_ignore_ascii_case("auto") {
        return Ok("auto".into());
    }
    let none = name.is_empty() || name.eq_ignore_ascii_case("none");
    if !none && bugle_markup::Background::Named(name.into()).resolve().is_none() {
        bail!("unknown background '{s}'; use a preset name, a colour like #336699, gradient:#a,#b, none or auto (see --help)");
    }
    Ok(name.to_string())
}

/// What to say when `output` names a file whose extension is no image format:
/// it is honoured, but the file will not be what the name says.
fn odd_image_extension(output: Option<&str>) -> Option<String> {
    let path = bugle_core::config::expand_tilde(output?);
    let ext = path.extension()?.to_str()?;
    if path.is_dir() || ext.parse::<ImageFormat>().is_ok() {
        return None;
    }
    Some(format!("warning: .{ext} is not an image format Bugle writes (png, jpg, webp, tiff); {} will hold one of those", path.display()))
}

fn warn_odd_image_extension(output: Option<&str>) {
    if let Some(w) = odd_image_extension(output) {
        eprintln!("{w}");
    }
}

/// The token `bugle serve` requires. An empty one, such as a BUGLE_TOKEN left
/// blank in a script, does not switch off the token in the config.
fn api_token(given: Option<String>, config: Option<&str>) -> Option<String> {
    given.filter(|t| !t.is_empty()).or_else(|| config.map(str::to_string))
}

/// What `bugle serve` says when it starts without a token.
fn open_api_warning(token: Option<&str>) -> Option<&'static str> {
    token.is_none_or(str::is_empty).then_some(
        "warning: no token is set, so any program on this Mac can use this API to capture and record the screen, \
         write files and delete captures. Set one with BUGLE_TOKEN, --token or [api] token in the config.",
    )
}

/// `bugle config …`: needs no engine, whose start creates the save folder.
fn run_config(cmd: ConfigCmd, given: Option<&Path>) -> Result<()> {
    let path = config_path(given);
    match cmd {
        ConfigCmd::Init => {
            if path.exists() {
                println!("{} already exists", path.display());
            } else {
                Config::default().save_to(&path)?;
                println!("wrote {}", path.display());
            }
        }
        ConfigCmd::Show { reveal } => println!("{}", toml_pretty(&load_config(given)?, reveal)?),
        ConfigCmd::Path => println!("{}", path.display()),
    }
    Ok(())
}

fn parse_rect(s: &str) -> Result<Rect> {
    Rect::parse(s).ok_or_else(|| anyhow!("bad rect '{s}'; expected x,y,w,h"))
}

/// Pin frames follow the platform convention: a negative origin means "top
/// right of the main screen" and a zero size means "the image's own size",
/// so unlike capture rects they may be empty.
fn parse_pin_frame(s: &str) -> Result<Rect> {
    let v: Vec<f64> = s
        .split(',')
        .map(|p| p.trim().parse::<f64>().ok().filter(|n| n.is_finite()))
        .collect::<Option<_>>()
        .ok_or_else(|| anyhow!("bad frame '{s}'; expected x,y,w,h"))?;
    match v.as_slice() {
        [x, y, w, h] if *w >= 0.0 && *h >= 0.0 => Ok(Rect::new(*x, *y, *w, *h)),
        _ => bail!("bad frame '{s}'; expected x,y,w,h"),
    }
}

/// `TIME=FACTOR` for `bugle edit --click-zoom`: the time as --start takes it
/// (but not counted from the end), the factor a number (checked by the edit).
fn parse_click_zoom(s: &str) -> Result<bugle_engine::ClickZoom> {
    let bad = || anyhow!("bad click zoom '{s}'; expected TIME=FACTOR, e.g. 4.2=3");
    let (t, z) = s.split_once('=').ok_or_else(bad)?;
    let t = bugle_engine::edit::parse_time(t).map_err(|_| bad())?;
    let zoom = z.trim().parse::<f64>().map_err(|_| bad())?;
    if t < 0.0 || !zoom.is_finite() {
        return Err(bad());
    }
    Ok(bugle_engine::ClickZoom { t, zoom })
}

fn parse_point(s: &str) -> Result<Point> {
    let parts: Vec<f64> = s.split(',').map(|p| p.trim().parse()).collect::<Result<_, _>>().map_err(|_| anyhow!("bad point '{s}'"))?;
    if parts.len() != 2 {
        bail!("bad point '{s}'; expected x,y");
    }
    Ok(Point { x: parts[0], y: parts[1] })
}

pub async fn run(cli: Cli) -> Result<()> {
    let given = cli.config.as_deref();
    let cmd = match cli.cmd {
        Cmd::Config { cmd } => return run_config(cmd, given),
        cmd => cmd,
    };
    let config = load_config(given)?;
    let json = cli.json;

    // Commands that need the AppKit overlay in-process are run with
    // main_thread_ui = true; servers spawn helpers instead.
    let main_thread = !matches!(cmd, Cmd::Serve { .. } | Cmd::Mcp);
    let mut engine = Engine::new(config, main_thread)?;
    if given.is_some() {
        engine.config_path = Some(std::path::absolute(config_path(given))?);
    }
    let engine = Arc::new(engine);
    if !main_thread {
        // A long-lived server: clear what killed exports and edits left in
        // the save folder (those elsewhere sweep their own folder as they
        // start).
        bugle_platform::staging::sweep_in_background(vec![engine.config.save_dir()]);
    }

    match cmd {
        Cmd::Capture(a) => {
            warn_odd_image_extension(a.output.as_deref());
            let target = a.target.resolve(atty_stdout())?;
            let req = CaptureRequest {
                target,
                options: CaptureOptions {
                    shadow: a.no_shadow.then_some(false),
                    delay: a.delay,
                    format: a.format,
                    quality: a.quality,
                    copy: a.copy.then_some(true),
                    output: a.output,
                    label: a.label,
                    hide_cursor: Some(!a.cursor),
                },
            };
            let e = engine.clone();
            let out = e.capture(&req)?;
            let mut extra = json!({});
            if a.ocr {
                let r = engine.ocr_image_any(out.image.clone(), &OcrOptions::default()).await?;
                extra["ocr"] = json!(r);
                if !json {
                    println!("{}", r.text);
                }
            }
            if a.describe {
                let r = engine.describe(&DescribeRequest { source: out.item.id.clone(), ..Default::default() }).await?;
                extra["description"] = json!(r);
                if !json {
                    println!("{}", r.description);
                }
            }
            if json {
                println!("{}", json!({"media": out.item, "rect": out.rect, "window": out.window, "extra": extra}));
            } else {
                println!("{}  [{}]  {}x{}", out.item.path.display(), out.item.id, out.image.width(), out.image.height());
                if let Some(url) = &out.item.url {
                    println!("{url}");
                }
            }
            if a.open {
                bugle_platform::open_path(&out.item.path);
            }
            if a.pin {
                engine.pin(&out.item.id, None, 1.0, true)?;
            }
        }
        Cmd::Scroll(a) => {
            warn_odd_image_extension(a.output.as_deref());
            let rect = match a.rect {
                Some(r) => parse_rect(&r)?,
                // Space picks a whole window instead (`[screenshots]
                // window_picker`); its on-screen part is scrolled, unless
                // another window covers it.
                None => {
                    let picked = engine.select_area_or_window()?.ok_or(BugleError::Cancelled)?;
                    bugle_engine::pick::scroll_rect(&picked)?
                }
            };
            bugle_engine::capture::validate_rect(&rect)?;
            if a.delay > 0.0 {
                eprintln!("starting in {:.0}s — keep the mouse over the scrollable area", a.delay);
                tokio::time::sleep(std::time::Duration::from_secs_f64(a.delay)).await;
            }
            let req = ScrollCaptureRequest {
                rect,
                max_frames: a.max_frames,
                step_lines: a.step,
                settle_ms: a.settle_ms,
                horizontal: a.horizontal,
                options: CaptureOptions { output: a.output, copy: a.copy.then_some(true), ..Default::default() },
            };
            let (out, stats) = engine.scroll_capture(&req)?;
            if json {
                println!("{}", json!({"media": out.item, "stats": stats}));
            } else {
                println!(
                    "{}  [{}]  {}x{}  ({} frames, {})",
                    out.item.path.display(),
                    out.item.id,
                    out.image.width(),
                    out.image.height(),
                    stats.frames,
                    stats.stopped_reason
                );
            }
        }
        Cmd::Record { cmd } => match cmd {
            RecordCmd::Start(a) => {
                let target = a.target.resolve(atty_stdout())?;
                let req = RecordRequest {
                    target,
                    format: match a.format {
                        RecordFormatArg::Mp4 => RecordingFormat::Mp4,
                        RecordFormatArg::Mov => RecordingFormat::Mov,
                        RecordFormatArg::Gif => RecordingFormat::Gif,
                    },
                    fps: a.fps,
                    microphone: a.mic,
                    system_audio: a.system_audio,
                    mix_audio: a.mix_audio,
                    mix: AudioMixOverrides {
                        microphone_gain: a.mic_gain,
                        system_audio_gain: a.system_gain,
                        ducking: if a.duck { Some(true) } else if a.no_duck { Some(false) } else { None },
                        ducking_amount_db: a.duck_amount,
                    },
                    max_seconds: a.seconds,
                    highlight_clicks: a.clicks,
                    cursor_events: a.cursor_events,
                    hide_cursor: a.hide_cursor,
                    output: a.output,
                    label: a.label,
                };
                let status = engine.record_start(&req)?;
                eprintln!("recording → {}  (Ctrl-C to stop)", status.output.as_deref().unwrap_or("?"));
                // Until Ctrl-C, the deadline, or the recorder stopping by
                // itself (its capture stream failed, a GIF hit its cap, the
                // system recorder exited): no waiting on a dead recording.
                let deadline = async {
                    match a.seconds {
                        Some(s) => tokio::time::sleep(std::time::Duration::from_secs_f64(s + 0.2)).await,
                        None => std::future::pending().await,
                    }
                };
                let stopped = async {
                    loop {
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                        let st = engine.record_status();
                        if st.state == RecordingState::Finishing {
                            break st.failure;
                        }
                    }
                };
                tokio::select! {
                    _ = deadline => {}
                    r = tokio::signal::ctrl_c() => r?,
                    failure = stopped => {
                        if let Some(why) = failure {
                            eprintln!("recording stopped early: {why}");
                        }
                    }
                }
                let media = engine.record_stop()?;
                if a.subtitles {
                    match engine.subtitles(&media.id, SubtitleFormat::Srt, None, None, None).await {
                        Ok((_, t, p)) => eprintln!("subtitles → {} ({} segments)", p.display(), t.segments.len()),
                        Err(e) => eprintln!("subtitles failed: {e:#}"),
                    }
                }
                if json {
                    println!("{}", json!({"media": media}));
                } else {
                    println!("{}  [{}]  {:.1}s", media.path.display(), media.id, media.duration_seconds.unwrap_or(0.0));
                }
            }
            RecordCmd::Stop => {
                bail!("`record stop` only applies to recordings started through the API server; press Ctrl-C in the recording terminal instead")
            }
            RecordCmd::Status => {
                // A recording lives in the process that started it, so a fresh
                // CLI process never has one; say so instead of a bare "idle".
                const NOTE: &str = "recordings belong to the process that started them: `bugle record start` runs until Ctrl-C in its terminal, and recordings started through the API/MCP server are queried with its `record_status` action";
                if json {
                    println!("{}", json!({"status": engine.record_status(), "note": NOTE}));
                } else {
                    println!("no recording in this process; {NOTE}");
                }
            }
        },
        Cmd::Ocr(a) => {
            let opts = OcrOptions {
                languages: a.lang.map(|l| l.split(',').map(|s| s.trim().to_string()).collect()),
                fast: a.fast.then_some(true),
                engine: a.engine,
                region: a.region.as_deref().map(parse_rect).transpose()?,
            };
            let (media, r) = engine.run_ocr(&a.source, &opts).await?;
            if a.copy {
                bugle_platform::clipboard_write_text(&r.text)?;
            }
            if json {
                let mut out = json!(r);
                out["media_id"] = media.id.into();
                println!("{out}");
            } else {
                println!("{}", r.text);
            }
        }
        Cmd::Describe(a) => {
            let r = engine
                .describe(&DescribeRequest { source: a.source, prompt: a.prompt, provider: a.provider, with_ocr: a.with_ocr })
                .await?;
            if json {
                println!("{}", json!(r));
            } else {
                println!("{}", r.description);
                eprintln!("— {} / {}", r.provider, r.model);
            }
        }
        Cmd::Transcribe(a) => {
            let (media, t) = engine.transcribe(&a.source, a.provider.as_deref(), a.language.as_deref()).await?;
            if json {
                println!("{}", json!({"media_id": media.id, "transcript": t}));
            } else {
                println!("{}", t.to_srt());
            }
        }
        Cmd::Subtitles(a) => {
            let format = match a.format.to_ascii_lowercase().as_str() {
                "srt" => SubtitleFormat::Srt,
                "vtt" => SubtitleFormat::Vtt,
                other => bail!("unknown subtitle format {other}"),
            };
            let (media, t, path) =
                engine.subtitles(&a.source, format, a.provider.as_deref(), a.language.as_deref(), a.output.as_deref()).await?;
            if json {
                println!("{}", json!({"media_id": media.id, "path": path, "segments": t.segments.len()}));
            } else {
                println!("{}  ({} segments via {})", path.display(), t.segments.len(), t.provider);
            }
        }
        Cmd::Edit(a) => {
            if a.list_presets {
                for p in bugle_engine::ExportPreset::ALL {
                    if json {
                        println!("{}", json!({"name": p.name(), "description": p.description()}));
                    } else {
                        println!("{:<10} {}", p.name(), p.description());
                    }
                }
                return Ok(());
            }
            let req = bugle_engine::EditRequest {
                source: a.source,
                start: a.start.as_deref().map(bugle_engine::edit::parse_time).transpose()?,
                end: a.end.as_deref().map(bugle_engine::edit::parse_time).transpose()?,
                cuts: a.cuts.iter().map(|c| bugle_engine::edit::parse_cut(c)).collect::<Result<_, _>>()?,
                preset: a.preset.parse()?,
                fps: a.fps,
                max_size: a.max_size,
                output: a.output,
                label: a.label,
                zoom: a.zoom,
                click_zooms: a.click_zoom,
                smooth_cursor: a.smooth_cursor,
            };
            let media = tokio::task::spawn_blocking({
                let e = engine.clone();
                move || e.edit(&req)
            })
            .await??;
            if a.open {
                bugle_platform::open_path(&media.path);
            }
            if json {
                println!("{}", json!({"media": media}));
            } else {
                println!("{}  [{}]  {:.1}s", media.path.display(), media.id, media.duration_seconds.unwrap_or(0.0));
            }
        }
        Cmd::Markup(a) => {
            if a.schema {
                println!("{}", serde_json::to_string_pretty(&bugle_markup::schema_description())?);
                return Ok(());
            }
            let mut doc = match a.spec.as_deref() {
                Some("-") => {
                    let mut s = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                    Annotation::from_json(&s)?
                }
                Some(p) => Annotation::from_json(&std::fs::read_to_string(p).with_context(|| format!("reading {p}"))?)?,
                None => Annotation::default(),
            };
            let st = Style::default();
            for s in &a.arrow {
                let v: Vec<f64> = s.split(',').map(|p| p.trim().parse()).collect::<Result<_, _>>()?;
                if v.len() != 4 {
                    bail!("--arrow needs x1,y1,x2,y2");
                }
                doc.shapes.push(Shape::Arrow {
                    from: Point { x: v[0], y: v[1] },
                    to: Point { x: v[2], y: v[3] },
                    arrow: Default::default(),
                    style: st.clone(),
                });
            }
            for s in &a.rect {
                doc.shapes.push(Shape::Rectangle { rect: parse_rect(s)?, radius: 4.0, style: st.clone() });
            }
            for s in &a.text {
                let (pos, text) = s.split_once(':').ok_or_else(|| anyhow!("--text needs x,y:text"))?;
                doc.shapes.push(Shape::Text { at: parse_point(pos)?, text: text.to_string(), background: None, style: st.clone() });
            }
            for s in &a.redact {
                doc.shapes.push(Shape::Redact { rect: parse_rect(s)?, mode: Default::default(), strength: 0.0 });
            }
            for s in &a.highlight {
                doc.shapes.push(Shape::Highlight { rect: parse_rect(s)?, style: Style::default() });
            }
            for s in &a.counter {
                doc.shapes.push(Shape::Counter { at: parse_point(s)?, number: None, style: st.clone() });
            }
            if let Some(c) = &a.crop {
                doc.crop = Some(parse_rect(c)?);
            }
            if let Some(c) = &a.color {
                doc.style.color = Some(c.parse().map_err(|e: String| anyhow!(e))?);
            }
            if let Some(w) = a.stroke {
                doc.style.stroke_width = Some(w);
            }
            if a.canvas.is_some() || a.padding.is_some() {
                let mut canvas = doc.canvas.take().unwrap_or_default();
                if let Some(c) = &a.canvas {
                    canvas.background = bugle_markup::Background::Named(c.clone());
                }
                if let Some(p) = a.padding {
                    canvas.padding = p;
                }
                doc.canvas = Some(canvas);
            }
            if doc.shapes.is_empty() && doc.crop.is_none() && doc.canvas.is_none() {
                bail!("nothing to do: pass --spec, or quick flags like --arrow/--box/--text/--redact/--canvas");
            }
            warn_odd_image_extension(a.output.as_deref());
            let (media, img) = engine.apply_annotations(&a.source, doc, a.output.as_deref(), a.copy)?;
            if json {
                println!("{}", json!({"media": media}));
            } else {
                println!("{}  [{}]  {}x{}", media.path.display(), media.id, img.width(), img.height());
            }
            if a.open {
                bugle_platform::open_path(&media.path);
            }
        }
        Cmd::Pin(a) => {
            let frame = a.at.as_deref().map(parse_pin_frame).transpose()?;
            engine.pin(&a.source, frame, a.opacity, true)?;
        }
        Cmd::Select => {
            let r = bugle_platform::select_rect_blocking();
            if json {
                println!("{}", json!(r));
            } else {
                match r {
                    Some(r) => println!("{r}"),
                    None => std::process::exit(1),
                }
            }
        }
        Cmd::Displays => {
            let d = engine.displays()?;
            if json {
                println!("{}", json!(d));
            } else {
                for d in d {
                    println!("{:>4}  {:>5}x{:<5}  @{:.0},{:.0}  scale {:.1}{}", d.id, d.frame.w, d.frame.h, d.frame.x, d.frame.y, d.scale, if d.is_main { "  (main)" } else { "" });
                }
            }
        }
        Cmd::Windows { all } => {
            let w = engine.windows(all)?;
            if json {
                println!("{}", json!(w));
            } else {
                for w in w {
                    println!("{:>6}  {:<22}  {:<50}  {}", w.id, trunc(&w.owner, 22), trunc(&w.title, 50), w.frame);
                }
            }
        }
        Cmd::History { cmd: Some(HistoryCmd::Prune { dry_run }), .. } => {
            let gone = engine.history.prune_missing(dry_run)?;
            if json {
                println!("{}", json!({"pruned": gone, "dry_run": dry_run}));
            } else {
                for m in &gone {
                    println!("{}  {}", m.id, m.path.display());
                }
                let verb = if dry_run { "would remove" } else { "removed" };
                println!("{verb} {} history entr{}", gone.len(), if gone.len() == 1 { "y" } else { "ies" });
            }
        }
        Cmd::History { limit, cmd: None } => {
            let items = engine.history.recent(limit)?;
            if json {
                println!("{}", json!(items));
            } else {
                for m in items {
                    println!(
                        "{}  {}  {:<18}  {}",
                        m.id,
                        m.created_at.with_timezone(&chrono_local()).format("%Y-%m-%d %H:%M:%S"),
                        format!("{:?}", m.kind).to_lowercase(),
                        m.path.display()
                    );
                }
            }
        }
        Cmd::Delete { id, file } => {
            let ok = engine.history.delete(&id, file)?;
            if json {
                println!("{}", json!({"deleted": ok}));
            } else if ok {
                println!("deleted");
            }
            if !ok {
                bail!("nothing in history has the id '{id}'; `bugle history` lists the ids");
            }
        }
        Cmd::Copy { source } => {
            let m = engine.copy_media(&source)?;
            println!("copied {}", m.path.display());
        }
        Cmd::Open { source } => {
            let m = engine.resolve_media(&source)?;
            bugle_platform::open_path(&m.path);
        }
        Cmd::Sync { source } => {
            let e = engine.clone();
            let (media, report) = tokio::task::spawn_blocking(move || e.sync_media(&source)).await??;
            if json {
                println!("{}", json!({"media": media, "sync": report}));
            } else {
                println!("{} {}  →  {}", report.action, media.path.display(), report.destination);
            }
        }
        Cmd::Ask { prompt, provider, system } => {
            // The log on stderr says when the answer was cut off.
            let r = engine.complete_text(&prompt, provider.as_deref(), system.as_deref()).await?;
            if json {
                println!("{}", json!(r));
            } else {
                println!("{}", r.text);
            }
        }
        Cmd::Providers => {
            let v = engine.ai.describe_all();
            if json {
                println!("{}", json!(v));
            } else {
                for p in v {
                    println!(
                        "{:<12} {:<12} {:<28} {:<40} roles: {}{}",
                        p["name"].as_str().unwrap_or(""),
                        p["kind"].as_str().unwrap_or(""),
                        p["model"].as_str().unwrap_or(""),
                        p["base_url"].as_str().unwrap_or(""),
                        p["roles"].as_array().map(|r| r.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(",")).unwrap_or_default(),
                        p["default_for"].as_array().filter(|a| !a.is_empty()).map(|a| format!("  (default {})", a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(","))).unwrap_or_default()
                    );
                }
            }
        }
        Cmd::Permissions { request } => {
            if request {
                bugle_platform::screen_access_request();
                bugle_platform::accessibility_trusted(true);
            }
            println!("{}", serde_json::to_string_pretty(&engine.permissions())?);
        }
        Cmd::Config { .. } => unreachable!("handled before the engine starts"),
        Cmd::Serve { bind, token } => {
            let bind = bind.unwrap_or_else(|| engine.config.api.bind.clone());
            let token = api_token(token, engine.config.api.token.as_deref());
            let cors = engine.config.api.cors;
            if let Some(w) = open_api_warning(token.as_deref()) {
                eprintln!("{w}");
            }
            bugle_api::http::serve(engine, &bind, token, cors).await?;
        }
        Cmd::Mcp => {
            bugle_api::mcp::serve(engine).await?;
        }
    }
    Ok(())
}

fn atty_stdout() -> bool {
    use std::io::IsTerminal;
    std::io::stdout().is_terminal() && std::io::stdin().is_terminal()
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    } else {
        s.to_string()
    }
}

fn chrono_local() -> chrono::Local {
    chrono::Local
}

fn toml_pretty(c: &Config, reveal: bool) -> Result<String> {
    let mut v = toml::Value::try_from(c)?;
    if !reveal {
        redact_secrets(&mut v, false);
    }
    Ok(toml::to_string_pretty(&v)?)
}

/// Replace secret values with `"***"`: `token`, `api_key` and similar keys
/// anywhere, and credential-looking entries inside `headers` tables. Names of
/// environment variables (`*_env`) are not secrets and are kept.
fn redact_secrets(v: &mut toml::Value, in_headers: bool) {
    match v {
        toml::Value::Table(t) => {
            for (k, val) in t.iter_mut() {
                let key = k.to_ascii_lowercase();
                let secret = if in_headers {
                    ["auth", "key", "token", "secret", "cookie", "password"].iter().any(|s| key.contains(s))
                } else {
                    !key.ends_with("_env")
                        && (matches!(key.as_str(), "token" | "password" | "secret")
                            || key.ends_with("api_key")
                            || key.ends_with("_token")
                            || key.ends_with("_secret")
                            || key.ends_with("secret_key")
                            || key.ends_with("access_key")
                            || key.ends_with("_password"))
                };
                if secret && val.is_str() {
                    *val = toml::Value::String("***".into());
                } else {
                    redact_secrets(val, key == "headers");
                }
            }
        }
        toml::Value::Array(a) => a.iter_mut().for_each(|x| redact_secrets(x, in_headers)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_window_is_a_target_kind() {
        let cli = Cli::try_parse_from(["bugle", "capture", "pick-window", "--delay", "2"]).unwrap();
        match cli.cmd {
            Cmd::Capture(a) => {
                assert_eq!(a.target.resolve(false).unwrap(), CaptureTarget::PickWindow);
                assert_eq!(a.delay, Some(2.0));
            }
            other => panic!("unexpected {other:?}"),
        }
        let cli = Cli::try_parse_from(["bugle", "record", "start", "pick-window"]).unwrap();
        match cli.cmd {
            Cmd::Record { cmd: RecordCmd::Start(a) } => assert_eq!(a.target.resolve(false).unwrap(), CaptureTarget::PickWindow),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn negative_scroll_step_parses() {
        let cli = Cli::try_parse_from(["bugle", "scroll", "--step", "-8", "--rect", "0,0,10,10"]).unwrap();
        match cli.cmd {
            Cmd::Scroll(a) => assert_eq!(a.step, -8),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn edit_args_accept_negative_times() {
        let cli = Cli::try_parse_from(["bugle", "edit", "abc", "--start", "1:05", "--end", "-2", "-p", "gif-small"]).unwrap();
        match cli.cmd {
            Cmd::Edit(a) => {
                assert_eq!((a.source.as_str(), a.start.as_deref(), a.end.as_deref()), ("abc", Some("1:05"), Some("-2")));
                assert_eq!(a.preset, "gif-small");
            }
            other => panic!("unexpected {other:?}"),
        }
        let cli = Cli::try_parse_from(["bugle", "edit", "--list-presets"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::Edit(EditArgs { list_presets: true, .. })));
    }

    #[test]
    fn click_zooms_take_a_time_and_a_factor() {
        let zooms = |args: &[&str]| match Cli::try_parse_from(args).unwrap().cmd {
            Cmd::Edit(a) => a.click_zoom,
            other => panic!("unexpected {other:?}"),
        };
        let z = |t: f64, zoom: f64| bugle_engine::ClickZoom { t, zoom };
        assert_eq!(zooms(&["bugle", "edit", "--click-zoom", "4.2=3", "--click-zoom=1:05=1"]), vec![z(4.2, 3.0), z(65.0, 1.0)]);
        assert_eq!(zooms(&["bugle", "edit"]), vec![]);
        for bad in ["4.2", "=2", "4.2=", "x=2", "4.2=two", "-1=2"] {
            assert!(Cli::try_parse_from(["bugle", "edit", "--click-zoom", bad]).is_err(), "{bad}");
        }
    }

    #[test]
    fn zoom_takes_its_factor_only_after_an_equals_sign() {
        let edit = |args: &[&str]| match Cli::try_parse_from(args).unwrap().cmd {
            Cmd::Edit(a) => (a.source, a.zoom),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(edit(&["bugle", "edit", "--zoom", "latest"]), ("latest".into(), Some(2.0)));
        assert_eq!(edit(&["bugle", "edit", "abc", "--zoom=1.5"]), ("abc".into(), Some(1.5)));
        assert_eq!(edit(&["bugle", "edit", "--zoom"]), ("latest".into(), Some(2.0)));
        assert_eq!(edit(&["bugle", "edit"]), ("latest".into(), None));
    }

    #[test]
    fn config_show_reveal_flag() {
        let cli = Cli::try_parse_from(["bugle", "config", "show", "--reveal"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::Config { cmd: ConfigCmd::Show { reveal: true } }));
        let cli = Cli::try_parse_from(["bugle", "config", "show"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::Config { cmd: ConfigCmd::Show { reveal: false } }));
    }

    #[test]
    fn history_prune_subcommand() {
        let cli = Cli::try_parse_from(["bugle", "history", "prune", "--dry-run"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::History { cmd: Some(HistoryCmd::Prune { dry_run: true }), .. }));
        let cli = Cli::try_parse_from(["bugle", "history", "-n", "5"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::History { limit: 5, cmd: None }));
    }

    #[test]
    fn example_config_matches_the_built_in_providers() {
        let example: Config = toml::from_str(include_str!("../../../config.example.toml")).unwrap();
        let built_in = Config::default();
        for name in ["llama", "ollama", "whisper", "openai", "anthropic"] {
            let (e, b) = (&example.ai.providers[name], &built_in.ai.providers[name]);
            assert_eq!((&e.kind, &e.base_url, &e.model, &e.api_key_env, e.max_tokens), (&b.kind, &b.base_url, &b.model, &b.api_key_env, b.max_tokens), "{name}");
            assert_eq!(e.system_prompt, b.system_prompt, "{name}");
        }
    }

    /// Visits `cmd` and every command below it.
    fn each_command(cmd: &clap::Command, path: &str, f: &mut dyn FnMut(&str, &clap::Command)) {
        f(path, cmd);
        for sub in cmd.get_subcommands().filter(|c| c.get_name() != "help") {
            each_command(sub, &format!("{path} {}", sub.get_name()), f);
        }
    }

    #[test]
    fn every_command_and_argument_has_help() {
        use clap::CommandFactory;
        let mut cmd = Cli::command();
        cmd.build();
        let mut blank = vec![];
        each_command(&cmd, "bugle", &mut |path, c| {
            if c.get_about().is_none() {
                blank.push(path.to_string());
            }
            for a in c.get_arguments().filter(|a| a.get_help().is_none_or(|h| h.to_string().trim().is_empty())) {
                blank.push(format!("{path} {}", a.get_id()));
            }
        });
        assert!(blank.is_empty(), "no help text: {blank:?}");
    }

    #[test]
    fn help_names_the_config_path_and_hides_secrets() {
        use clap::CommandFactory;
        let mut cmd = Cli::command();
        let help = cmd.render_long_help().to_string();
        // `Config::default_path` without BUGLE_CONFIG, which this must match.
        assert!(help.contains("~/Library/Application Support/bugle/config.toml"), "{help}");
        assert!(!help.contains(".config/bugle"), "{help}");
        if let Some(dir) = bugle_core::config::expand_tilde("~/Library/Application Support/bugle/config.toml").to_str() {
            if std::env::var_os("BUGLE_CONFIG").is_none() {
                assert_eq!(Config::default_path(), PathBuf::from(dir));
            }
        }
        // BUGLE_TOKEN's value would otherwise be printed by `serve --help`.
        let serve = cmd.find_subcommand("serve").unwrap();
        assert!(serve.get_arguments().find(|a| a.get_id() == "token").unwrap().is_hide_env_values_set());
    }

    #[test]
    fn a_given_config_must_exist() {
        let tmp = std::env::temp_dir().join(format!("bugle-cli-config-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("config.toml");
        let err = load_config(Some(&file)).unwrap_err().to_string();
        assert!(err.contains(file.to_str().unwrap()) && err.contains("config init"), "{err}");
        // `config init` and `config path` are how to get one.
        run_config(ConfigCmd::Path, Some(&file)).unwrap();
        assert!(!file.exists());
        run_config(ConfigCmd::Init, Some(&file)).unwrap();
        assert_eq!(load_config(Some(&file)).unwrap().api.bind, Config::default().api.bind);
        std::fs::remove_dir_all(&tmp).unwrap();

        let home = bugle_core::config::expand_tilde("~");
        assert_eq!(config_path(Some(Path::new("~/x/b.toml"))), home.join("x/b.toml"));
        assert_eq!(config_path(Some(Path::new("rel/b.toml"))), PathBuf::from("rel/b.toml"));
    }

    #[test]
    fn unknown_backgrounds_are_refused() {
        for ok in ["sunset", "Mint", "#336699", "gradient:#fff,#000", "gradient:#fff,#000,90", "none", "", "auto"] {
            assert!(parse_background(ok).is_ok(), "{ok}");
        }
        for bad in ["zzz", "sunst", "gradient:#fff", "#12"] {
            assert!(parse_background(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_background(" Auto ").unwrap(), "auto");
        assert!(Cli::try_parse_from(["bugle", "annotate", "--canvas", "zzz"]).is_err());
    }

    #[test]
    fn odd_output_extensions_are_reported() {
        for fine in ["a.png", "a.JPG", "a.jpeg", "a.webp", "a.tif", "noext", "/tmp"] {
            assert_eq!(odd_image_extension(Some(fine)), None, "{fine}");
        }
        assert_eq!(odd_image_extension(None), None);
        assert!(odd_image_extension(Some("o.pdf")).unwrap().contains(".pdf"));
    }

    #[test]
    fn an_empty_token_does_not_replace_the_configured_one() {
        assert_eq!(api_token(Some("".into()), Some("cfg")).as_deref(), Some("cfg"));
        assert_eq!(api_token(None, Some("cfg")).as_deref(), Some("cfg"));
        assert_eq!(api_token(Some("given".into()), Some("cfg")).as_deref(), Some("given"));
        assert_eq!(api_token(Some("".into()), None), None);
    }

    #[test]
    fn serving_without_a_token_warns() {
        for open in [None, Some("")] {
            assert!(open_api_warning(open).unwrap().contains("BUGLE_TOKEN"));
        }
        assert_eq!(open_api_warning(Some("secret")), None);
    }

    #[test]
    fn rects_left_of_the_main_display_parse() {
        let cli = Cli::try_parse_from(["bugle", "capture", "--rect", "-1920,0,800,600"]).unwrap();
        match cli.cmd {
            Cmd::Capture(a) => {
                assert_eq!(a.target.resolve(false).unwrap(), CaptureTarget::Area { rect: Rect::new(-1920.0, 0.0, 800.0, 600.0) });
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn redacts_secrets() {
        let src = r#"
            [api]
            token = "tok-123"
            bind = "127.0.0.1:7070"
            [ai.providers.remote]
            api_key = "sk-abc"
            api_key_env = "REMOTE_KEY"
            max_tokens = 1024
            [ai.providers.remote.headers]
            Authorization = "Bearer xyz"
            X-Title = "bugle"
            [sync]
            secret_key_env = "AWS_SECRET_ACCESS_KEY"
            [sync.s3]
            access_key = "AKIAEXAMPLE"
            secret_key = "s3-secret"
            access_key_env = "AWS_ACCESS_KEY_ID"
        "#;
        let mut v: toml::Value = toml::from_str(src).unwrap();
        redact_secrets(&mut v, false);
        assert_eq!(v["api"]["token"].as_str(), Some("***"));
        assert_eq!(v["api"]["bind"].as_str(), Some("127.0.0.1:7070"));
        let p = &v["ai"]["providers"]["remote"];
        assert_eq!(p["api_key"].as_str(), Some("***"));
        assert_eq!(p["api_key_env"].as_str(), Some("REMOTE_KEY"));
        assert_eq!(p["max_tokens"].as_integer(), Some(1024));
        assert_eq!(p["headers"]["Authorization"].as_str(), Some("***"));
        assert_eq!(p["headers"]["X-Title"].as_str(), Some("bugle"));
        assert_eq!(v["sync"]["secret_key_env"].as_str(), Some("AWS_SECRET_ACCESS_KEY"));
        let s3 = &v["sync"]["s3"];
        assert_eq!((s3["access_key"].as_str(), s3["secret_key"].as_str()), (Some("***"), Some("***")));
        assert_eq!(s3["access_key_env"].as_str(), Some("AWS_ACCESS_KEY_ID"));

        // The real config round-trips through the redacting printer.
        let mut c = Config::default();
        c.api.token = Some("tok-123".into());
        let shown = toml_pretty(&c, false).unwrap();
        assert!(!shown.contains("tok-123") && shown.contains("***"));
        assert!(toml_pretty(&c, true).unwrap().contains("tok-123"));
    }
}
