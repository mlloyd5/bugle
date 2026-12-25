//! `cargo xtask` — Bugle's build tasks.
//!
//! * `bundle` builds the release binaries and assembles `dist/Bugle.app`:
//!   Info.plist, icon, the `bugle-app` executable and the `bugle` CLI, signed
//!   with the hardened runtime (ad-hoc unless an identity is given), verified,
//!   and optionally notarized and zipped. Everything happens in a staging
//!   directory; the finished bundle replaces `dist/Bugle.app` only once it
//!   has passed verification (and notarization, when asked for).
//!   `--universal` builds arm64 and x86_64 and merges them with `lipo`;
//!   `--dmg` also writes a compressed disk image.
//! * `dmg` is `bundle --dmg`.
//! * `verify` re-runs the checks on an existing bundle.
//! * `--smoke-vm` (on `bundle` and `verify`) runs the bundle's smoke test in
//!   a throwaway VM through `smoke_vm.rs`; `--smoke-test` runs it on this Mac.
//! * `icon` writes the `.icns` and a 1024 px PNG preview.
//! * `notices` writes `packaging/THIRD-PARTY-NOTICES.txt` (see `notices.rs`).
//! * `site` writes the web page and the user guide to `target/site`.
//! * `check` runs clippy (warnings are errors), the workspace tests and
//!   `notices --check`, and builds the site to check its links.
//! * `smoke-vm` runs the bundle's `--smoke-test` in a throwaway Tart macOS
//!   VM instead of on the host; `smoke-vm --prepare` makes its golden image
//!   (see `smoke_vm.rs`).

/// `println!` that never panics. Once the terminal is gone (SIGHUP) or the
/// reader of a pipe has quit (`cargo xtask smoke-vm | head`), writing fails
/// with EIO or EPIPE; `println!` would then panic, and a panic on the way
/// out (in `Vm`'s drop, say) would skip the VM's teardown. Output that
/// cannot be written is dropped instead.
macro_rules! outln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

/// `eprintln!` that never panics (see [`outln`]).
macro_rules! errln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

mod icns;
mod interrupt;
mod notices;
mod plist;
mod site;
mod smoke_vm;

use anyhow::{anyhow, bail, Context, Result};
use interrupt::Wait;
use clap::{Args, Parser, Subcommand};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const APP_NAME: &str = "Bugle";
const DMG_ATTEMPTS: u64 = 4;
const APP_EXECUTABLE: &str = "bugle-app";
const CLI_EXECUTABLE: &str = "bugle";
const ICON_NAME: &str = "Bugle";
const ENTITLEMENT: &str = "com.apple.security.device.audio-input";
/// Matches `-mmacosx-version-min` in `crates/bugle-platform/build.rs`.
const MIN_MACOS: &str = "13.0";
/// The workspace version (`[workspace.package] version`).
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(name = "cargo xtask", about = "Bugle build tasks")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Build release binaries and assemble, sign and verify Bugle.app.
    Bundle(BundleArgs),
    /// `bundle --dmg`: build the bundle, then Bugle-<version>.dmg (the app
    /// and an /Applications link, compressed), signed and verified.
    Dmg(BundleArgs),
    /// Check an existing bundle (signatures, entitlements, Info.plist, icon, binaries).
    Verify {
        /// The bundle to check (default dist/Bugle.app).
        app: Option<PathBuf>,
        /// Also launch the bundled app with `--smoke-test` on this Mac (it
        /// takes over the screen while it runs), with a throwaway config in
        /// a temp dir (saves, history and TMPDIR there; no sync, clipboard or
        /// hotkeys), removed afterwards. Stopped after 180 s, or
        /// BUGLE_SMOKE_TIMEOUT seconds. See --smoke-vm.
        #[arg(long)]
        smoke_test: bool,
        /// Also run the smoke test in a throwaway Tart VM (as `smoke-vm
        /// --app`), so nothing shows on this Mac. Needs the golden image
        /// (`smoke-vm --prepare`); BUGLE_SMOKE_VM_IMAGE names another.
        #[arg(long, conflicts_with = "smoke_test")]
        smoke_vm: bool,
    },
    /// Write Bugle.icns and a 1024 px PNG of the app icon.
    Icon {
        /// Output directory (default dist/; relative paths are relative to
        /// the current directory).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Run `cargo clippy --workspace --all-targets -- -D warnings` and
    /// `cargo test --workspace`, and check that the third-party notices are
    /// current; fails if any of them does.
    Check,
    /// Build the web site: the page in site/ and the guide in docs/guide/.
    /// Fails on a broken link between pages.
    Site {
        /// Output directory (default target/site).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Write packaging/THIRD-PARTY-NOTICES.txt, the licences of every crate
    /// in the shipped executables. Run it after changing Cargo.lock.
    Notices {
        /// Only fail if the file is out of date.
        #[arg(long)]
        check: bool,
    },
    /// Build the bundle and run its `--smoke-test` in a throwaway Tart macOS
    /// VM (cloned from a golden image, deleted afterwards), so nothing shows
    /// on this Mac. `--prepare` makes the golden image once.
    SmokeVm(smoke_vm::SmokeVmArgs),
}

#[derive(Args)]
struct BundleArgs {
    /// Code-signing identity: "-" for ad-hoc, or a Developer ID Application
    /// identity (name or SHA-1) from the keychain.
    #[arg(long, env = "BUGLE_SIGN_IDENTITY", default_value = "-")]
    sign: String,
    /// CFBundleIdentifier (default: `[workspace.metadata.bugle] bundle_id`
    /// in the root Cargo.toml).
    #[arg(long, env = "BUGLE_BUNDLE_ID")]
    bundle_id: Option<String>,
    /// CFBundleVersion (default: the workspace version).
    #[arg(long, env = "BUGLE_BUILD_NUMBER")]
    build_number: Option<String>,
    /// Output directory (default dist/; relative paths are relative to the
    /// current directory). Only `Bugle.app`, `Bugle-<version>.zip`,
    /// `Bugle-<version>.dmg` and the `.staging` directory inside it are ever
    /// replaced.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Also write Bugle-<version>.zip.
    #[arg(long)]
    zip: bool,
    /// Also write Bugle-<version>.dmg: the app and an /Applications link on
    /// a compressed (UDZO) image. Signed with a Developer ID identity and
    /// notarized with --notarize; checked with `hdiutil verify` and by
    /// mounting it.
    #[arg(long)]
    dmg: bool,
    /// Build for arm64 and x86_64 and merge each executable into a universal
    /// binary with `lipo`. Both Rust targets must be installed
    /// (`rustup target add aarch64-apple-darwin x86_64-apple-darwin`).
    #[arg(long)]
    universal: bool,
    /// Submit to Apple's notary service, staple the ticket and check it with
    /// Gatekeeper. Needs a Developer ID identity plus either
    /// BUGLE_NOTARY_PROFILE (a `notarytool store-credentials` keychain
    /// profile) or an App Store Connect API key: BUGLE_NOTARY_KEY (path to
    /// the .p8 file), BUGLE_NOTARY_KEY_ID and BUGLE_NOTARY_ISSUER. Fails if
    /// any of that is missing.
    #[arg(long)]
    notarize: bool,
    /// Launch the bundled app with `--smoke-test` after verifying, on this
    /// Mac (it takes over the screen while it runs; see --smoke-vm), with
    /// the same throwaway config and time limit as `verify --smoke-test`.
    #[arg(long)]
    smoke_test: bool,
    /// Run the finished bundle's smoke test in a throwaway Tart VM instead
    /// of on this Mac (as `smoke-vm --app`). Needs the golden image
    /// (`smoke-vm --prepare`); BUGLE_SMOKE_VM_IMAGE names another. Checked
    /// before anything is built.
    #[arg(long, conflicts_with = "smoke_test")]
    smoke_vm: bool,
}

/// Exits with 1 on an error, or with 128 + the signal when one interrupted
/// a command that handles them (see `interrupt.rs`).
fn main() -> std::process::ExitCode {
    // A signal that arrived after the last interruptible wait still fails
    // the command (the VM guards have run by now).
    match run_cli(Cli::parse().cmd).and_then(|()| interrupt::check()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            errln!("Error: {e:?}");
            std::process::ExitCode::from(interrupt::exit_code(&e).unwrap_or(1))
        }
    }
}

fn run_cli(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Bundle(args) => bundle(&args),
        Cmd::Dmg(args) => bundle(&BundleArgs { dmg: true, ..args }),
        Cmd::Verify { app, smoke_test, smoke_vm } => {
            let ws = Workspace::load()?;
            let app = app.unwrap_or_else(|| default_dist().join(format!("{APP_NAME}.app")));
            let smoke_limit = smoke_test.then(host_smoke_preflight).transpose()?;
            let vm_smoke = smoke_vm.then(|| smoke_vm::VmSmoke::preflight(&smoke_vm::image_from_env(), &ws)).transpose()?;
            verify(&app, &ws, None)?;
            if let Some(limit) = smoke_limit {
                smoke(&app, limit)?;
            }
            if let Some(vm) = vm_smoke {
                vm.run(&ws, Some(&app))?;
            }
            Ok(())
        }
        Cmd::Icon { out } => {
            let out = out.map(std::path::absolute).transpose()?.unwrap_or_else(default_dist);
            std::fs::create_dir_all(&out)?;
            std::fs::write(out.join(format!("{ICON_NAME}.icns")), icns::icns()?)?;
            std::fs::write(out.join(format!("{ICON_NAME}-1024.png")), icns::png(&icns::render(1024)?)?)?;
            outln!("wrote {}/{ICON_NAME}.icns and {ICON_NAME}-1024.png", out.display());
            Ok(())
        }
        Cmd::Check => check(),
        Cmd::Notices { check } => notices(check),
        Cmd::Site { out } => {
            let out = match out {
                Some(o) => std::path::absolute(o)?,
                None => Workspace::load()?.target_dir.join("site"),
            };
            let pages = site::build(&workspace_root(), &out)?;
            outln!("wrote {pages} pages to {}", out.display());
            Ok(())
        }
        Cmd::SmokeVm(args) => smoke_vm::smoke_vm(&args),
    }
}

/// Clippy, then the tests. The tests run even if clippy failed, including
/// when clippy stopped on a compile error, so one pass shows both; each
/// failure's error (a non-zero exit, or cargo not starting) is printed
/// before the summary.
fn check() -> Result<()> {
    let clippy = run(cargo().args(["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]));
    let test = run(cargo().args(["test", "--workspace"]));
    let notices = notices(true);
    let site = Workspace::load().and_then(|ws| site::build(&workspace_root(), &ws.scratch("site")?).map(drop));
    let mut failed = Vec::new();
    for (name, result) in [("clippy", clippy), ("tests", test), ("third-party notices", notices), ("site", site)] {
        if let Err(e) = result {
            errln!("{name}: {e:#}");
            failed.push(name);
        }
    }
    if !failed.is_empty() {
        bail!("check failed: {}", failed.join(" and "));
    }
    outln!("check: clippy and tests passed, third-party notices are current, the site's links work");
    Ok(())
}

/// Writes the third-party notices, or (`check`) fails if they are stale.
fn notices(check: bool) -> Result<()> {
    // Both architectures, whichever one is built here: the file is the same
    // for a host build and a universal one.
    let docs = UNIVERSAL_TARGETS
        .iter()
        .map(|(target, _)| {
            let args = ["metadata", "--format-version", "1", "--locked", "--filter-platform", target];
            let out = interrupt::output(cargo().args(args).stderr(Stdio::inherit()), false, Wait::INTERRUPTIBLE)
                .context("running cargo metadata")?;
            if !out.status.success() {
                bail!("cargo metadata failed ({})", out.status);
            }
            serde_json::from_slice(&out.stdout).context("parsing cargo metadata")
        })
        .collect::<Result<Vec<serde_json::Value>>>()?;
    let text = notices::render(&docs)?;
    let path = notices::path(&workspace_root());
    if check {
        if std::fs::read_to_string(&path).unwrap_or_default() != text {
            bail!("{} is out of date; run `cargo xtask notices`", path.display());
        }
        return Ok(());
    }
    std::fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
    outln!("wrote {}", path.display());
    Ok(())
}

/// The licence files every bundle carries in `Contents/Resources`, with
/// their sources in the repository.
fn license_files() -> [(&'static str, PathBuf); 2] {
    [("LICENSE.txt", workspace_root().join("LICENSE")), (notices::FILE, notices::path(&workspace_root()))]
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace").to_path_buf()
}

fn default_dist() -> PathBuf {
    workspace_root().join("dist")
}

fn entitlements_file() -> PathBuf {
    workspace_root().join("packaging").join(format!("{APP_NAME}.entitlements"))
}

/// A cargo command run from the workspace root. `cargo run` gives xtask its
/// own package variables (CARGO_MANIFEST_DIR, CARGO_PKG_*, ...); they are
/// removed so build scripts that watch them (ring's) do not see a change and
/// rebuild every time xtask and plain cargo alternate.
fn cargo() -> Command {
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.current_dir(workspace_root());
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(is_package_env_var) {
            cmd.env_remove(&key);
        }
    }
    cmd
}

/// The per-package variables cargo sets for a binary it runs.
fn is_package_env_var(key: &str) -> bool {
    key.starts_with("CARGO_PKG_")
        || matches!(
            key,
            "CARGO_MANIFEST_DIR"
                | "CARGO_MANIFEST_PATH"
                | "CARGO_MANIFEST_LINKS"
                | "CARGO_CRATE_NAME"
                | "CARGO_BIN_NAME"
                | "CARGO_PRIMARY_PACKAGE"
        )
}

/// What `cargo metadata` says about the workspace: the real target directory
/// (honouring `CARGO_TARGET_DIR` and `build.target-dir`) and the bundle id
/// from `[workspace.metadata.bugle]`.
struct Workspace {
    target_dir: PathBuf,
    bundle_id: String,
}

impl Workspace {
    fn load() -> Result<Self> {
        let out =
            interrupt::output(cargo().args(["metadata", "--format-version", "1", "--no-deps"]).stderr(Stdio::inherit()), false, Wait::INTERRUPTIBLE)
                .context("running cargo metadata")?;
        if !out.status.success() {
            bail!("cargo metadata failed ({})", out.status);
        }
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).context("parsing cargo metadata")?;
        let target_dir = v["target_directory"].as_str().ok_or_else(|| anyhow!("cargo metadata: no target_directory"))?;
        let bundle_id = v["metadata"]["bugle"]["bundle_id"]
            .as_str()
            .ok_or_else(|| anyhow!("[workspace.metadata.bugle] bundle_id is missing from Cargo.toml"))?;
        Ok(Self { target_dir: target_dir.into(), bundle_id: bundle_id.into() })
    }

    /// Scratch space for verification output.
    fn scratch(&self, name: &str) -> Result<PathBuf> {
        let dir = self.target_dir.join("xtask").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }
}

/// A reverse-DNS identifier: at least two dot-separated components of ASCII
/// letters, digits and hyphens.
fn validate_bundle_id(id: &str) -> Result<()> {
    let parts: Vec<&str> = id.split('.').collect();
    let ok = parts.len() >= 2
        && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    if !ok {
        bail!("invalid bundle id {id:?}: use dot-separated components of letters, digits and hyphens (e.g. com.example.bugle)");
    }
    Ok(())
}

fn bundle(args: &BundleArgs) -> Result<()> {
    let ws = Workspace::load()?;
    let bundle_id = args.bundle_id.clone().unwrap_or_else(|| ws.bundle_id.clone());
    validate_bundle_id(&bundle_id)?;
    // Before anything is built, so a bad BUGLE_SMOKE_TIMEOUT fails early
    // (this also turns Ctrl-C into an orderly stop for the rest of the run).
    let smoke_limit = args.smoke_test.then(host_smoke_preflight).transpose()?;
    // Likewise a missing `tart` or golden image (this also turns Ctrl-C into
    // an orderly stop for the rest of the run).
    let vm_smoke = args.smoke_vm.then(|| smoke_vm::VmSmoke::preflight(&smoke_vm::image_from_env(), &ws)).transpose()?;
    let adhoc = args.sign == "-";
    // An explicit --notarize that cannot run is an error, not a silent skip.
    let notary = if args.notarize {
        if adhoc {
            bail!("--notarize needs a Developer ID identity (--sign / BUGLE_SIGN_IDENTITY)");
        }
        Some(notary_credentials()?)
    } else {
        None
    };

    let archs = Archs::new(args.universal);
    archs.check_installed(target_installed)?;
    let exes = build(&archs, &ws)?;

    // Assemble in a staging directory next to the final bundle.
    let out = args.out.clone().map(std::path::absolute).transpose()?.unwrap_or_else(default_dist);
    let staging = out.join(".staging");
    if staging.exists() {
        std::fs::remove_dir_all(&staging).with_context(|| format!("removing {}", staging.display()))?;
    }
    let app = staging.join(format!("{APP_NAME}.app"));
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");
    std::fs::create_dir_all(&macos)?;
    std::fs::create_dir_all(&resources)?;
    for exe in [APP_EXECUTABLE, CLI_EXECUTABLE] {
        std::fs::copy(&exes[exe], macos.join(exe)).with_context(|| format!("copying {}", exes[exe].display()))?;
    }
    let build_number = args.build_number.as_deref().unwrap_or(VERSION);
    let info = plist::info_plist(&plist::BundleInfo {
        bundle_id: &bundle_id,
        version: VERSION,
        build_number,
        executable: APP_EXECUTABLE,
        icon_file: ICON_NAME,
        min_macos: MIN_MACOS,
    });
    std::fs::write(contents.join("Info.plist"), info)?;
    std::fs::write(contents.join("PkgInfo"), "APPL????")?;
    std::fs::write(resources.join(format!("{ICON_NAME}.icns")), icns::icns()?)?;
    for (name, source) in license_files() {
        std::fs::copy(&source, resources.join(name)).with_context(|| format!("copying {}", source.display()))?;
    }
    outln!("assembled {}", app.display());

    // Sign inside-out: the nested CLI first, then the bundle (which seals the
    // main executable, Info.plist and resources).
    codesign(&macos.join(CLI_EXECUTABLE), &args.sign, Some(&format!("{bundle_id}.cli")))?;
    codesign(&app, &args.sign, None)?;
    verify(&app, &ws, archs.expected())?;

    let final_app = out.join(format!("{APP_NAME}.app"));
    let zip = out.join(format!("{APP_NAME}-{VERSION}.zip"));
    let dmg = out.join(dmg_name());
    let staged_dmg = staging.join(dmg_name());
    let steps = release_steps(&ReleaseOptions {
        notarize: notary.is_some(),
        signed: !adhoc,
        zip: args.zip || args.notarize,
        dmg: args.dmg,
        smoke_test: args.smoke_test,
        smoke_vm: args.smoke_vm,
    });
    for step in steps {
        match step {
            Step::NotarizeApp => {
                let creds = notary.as_ref().expect("planned only with credentials");
                let upload = staging.join(format!("{APP_NAME}-upload.zip"));
                make_zip(&app, &upload)?;
                notarize(&upload, creds)?;
                run(Command::new("xcrun").args(["stapler", "staple"]).arg(&app))?;
                run(Command::new("xcrun").args(["stapler", "validate"]).arg(&app))?;
                run(Command::new("spctl").args(["--assess", "--type", "execute", "-vv"]).arg(&app))
                    .context("Gatekeeper rejected the notarized bundle")?;
            }
            // The image is made from the staged (stapled) bundle, so a
            // failure here leaves the previous bundle and image untouched.
            Step::MakeDmg => make_dmg(&app, &staged_dmg, &ws)?,
            Step::SignDmg => codesign_dmg(&staged_dmg, &args.sign)?,
            Step::NotarizeDmg => {
                let creds = notary.as_ref().expect("planned only with credentials");
                notarize(&staged_dmg, creds)?;
                run(Command::new("xcrun").args(["stapler", "staple"]).arg(&staged_dmg))?;
                run(Command::new("spctl")
                    .args(["--assess", "--type", "open", "--context", "context:primary-signature", "-vv"])
                    .arg(&staged_dmg))
                .context("Gatekeeper rejected the notarized disk image")?;
            }
            Step::VerifyDmg => verify_dmg(&staged_dmg, &ws, archs.expected(), !adhoc)?,
            Step::ReplaceApp => {
                if final_app.exists() {
                    std::fs::remove_dir_all(&final_app).with_context(|| format!("removing old {}", final_app.display()))?;
                }
                std::fs::rename(&app, &final_app).with_context(|| format!("moving the bundle to {}", final_app.display()))?;
            }
            // A rename over the old image: replaced, never removed first.
            Step::ReplaceDmg => {
                std::fs::rename(&staged_dmg, &dmg).with_context(|| format!("moving the disk image to {}", dmg.display()))?
            }
            // Without --dmg / --zip, an older file of this version would no
            // longer match the new bundle.
            Step::RemoveStaleDmg => {
                let _ = std::fs::remove_file(&dmg);
            }
            Step::RemoveStaleZip => {
                let _ = std::fs::remove_file(&zip);
            }
            Step::Zip => make_zip(&final_app, &zip)?,
            Step::Smoke => smoke(&final_app, smoke_limit.expect("planned only with --smoke-test"))?,
            // The staged bundle: the guest copies it to its fixed path
            // whatever the directory it is shared from.
            Step::SmokeVm => vm_smoke.as_ref().expect("planned only with --smoke-vm").run(&ws, Some(&app))?,
        }
    }
    std::fs::remove_dir_all(&staging)?;
    if !adhoc && notary.is_none() {
        outln!("not notarized; Gatekeeper will reject this bundle on other Macs (see --notarize)");
    }

    let signature = match (adhoc, notary.is_some()) {
        (true, _) => "ad-hoc signature",
        (false, false) => "Developer ID signature, not notarized",
        (false, true) => "Developer ID signature, notarized and stapled",
    };
    outln!("\n{APP_NAME}.app {VERSION} ({build_number}), {bundle_id}, {}, {signature}", archs.describe());
    outln!("  app: {}", final_app.display());
    if zip.exists() {
        outln!("  zip: {}", zip.display());
    }
    if dmg.exists() {
        outln!("  dmg: {}", dmg.display());
    }
    Ok(())
}

/// What happens after the staged bundle is signed and verified.
struct ReleaseOptions {
    notarize: bool,
    /// A Developer ID identity (the image gets its own signature).
    signed: bool,
    zip: bool,
    dmg: bool,
    smoke_test: bool,
    smoke_vm: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    NotarizeApp,
    MakeDmg,
    SignDmg,
    NotarizeDmg,
    VerifyDmg,
    ReplaceApp,
    ReplaceDmg,
    RemoveStaleDmg,
    RemoveStaleZip,
    Zip,
    Smoke,
    SmokeVm,
}

/// The order of the release steps. Everything that can fail on the staged
/// bundle and image (notarization, the image itself) runs before anything
/// in the output directory is touched, so a failure leaves the previous
/// bundle and image as they were.
fn release_steps(o: &ReleaseOptions) -> Vec<Step> {
    let mut steps = Vec::new();
    // The VM smoke test runs on the staged, signed bundle before it is sent
    // to Apple or replaces anything, so a bundle that fails it is never
    // notarized or shipped.
    if o.smoke_vm {
        steps.push(Step::SmokeVm);
    }
    if o.notarize {
        steps.push(Step::NotarizeApp);
    }
    if o.dmg {
        steps.push(Step::MakeDmg);
        if o.signed {
            steps.push(Step::SignDmg);
        }
        if o.notarize {
            steps.push(Step::NotarizeDmg);
        }
        steps.push(Step::VerifyDmg);
    }
    steps.push(Step::ReplaceApp);
    steps.push(if o.dmg { Step::ReplaceDmg } else { Step::RemoveStaleDmg });
    steps.push(if o.zip { Step::Zip } else { Step::RemoveStaleZip });
    if o.smoke_test {
        steps.push(Step::Smoke);
    }
    steps
}

/// The architectures a bundle is built for: the host's (plain `cargo build`,
/// reusing `target/release`) or arm64 + x86_64 merged with `lipo`.
#[derive(Debug, PartialEq)]
enum Archs {
    Host,
    Universal,
}

/// Rust target triple and the matching `lipo` architecture name.
const UNIVERSAL_TARGETS: [(&str, &str); 2] = [("aarch64-apple-darwin", "arm64"), ("x86_64-apple-darwin", "x86_64")];

impl Archs {
    fn new(universal: bool) -> Self {
        if universal {
            Self::Universal
        } else {
            Self::Host
        }
    }

    /// One cargo build per entry; `None` builds for the host.
    fn targets(&self) -> Vec<Option<&'static str>> {
        match self {
            Self::Host => vec![None],
            Self::Universal => UNIVERSAL_TARGETS.iter().map(|(t, _)| Some(*t)).collect(),
        }
    }

    /// What `lipo -archs` must report for every executable, when it matters.
    fn expected(&self) -> Option<&'static [&'static str]> {
        const UNIVERSAL: [&str; 2] = [UNIVERSAL_TARGETS[0].1, UNIVERSAL_TARGETS[1].1];
        match self {
            Self::Host => None,
            Self::Universal => Some(&UNIVERSAL),
        }
    }

    fn describe(&self) -> &'static str {
        match self {
            Self::Host => std::env::consts::ARCH,
            Self::Universal => "universal (arm64 + x86_64)",
        }
    }

    /// Fails up front, naming the command to run, when a Rust target is not
    /// installed, rather than letting cargo fail halfway through.
    fn check_installed(&self, installed: impl Fn(&str) -> bool) -> Result<()> {
        let missing: Vec<&str> = self.targets().into_iter().flatten().filter(|t| !installed(t)).collect();
        if missing.is_empty() {
            return Ok(());
        }
        bail!(
            "--universal needs the Rust standard library for {list}, which this toolchain does not have.\n\
             Install it with:  rustup target add {list}\n\
             (a toolchain not managed by rustup, such as Homebrew's `rust` formula, cannot add targets; use rustup)",
            list = missing.join(" ")
        )
    }
}

/// The rustc cargo will use (`RUSTC`, else `rustc` on PATH, which honours a
/// rustup override in the workspace).
fn rustc() -> Command {
    let mut cmd = Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()));
    cmd.current_dir(workspace_root());
    cmd
}

/// Whether the toolchain has the standard library for `target`.
fn target_installed(target: &str) -> bool {
    let Ok(out) = interrupt::output(rustc().args(["--print", "target-libdir", "--target", target]), true, Wait::INTERRUPTIBLE) else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let dir = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    std::fs::read_dir(dir)
        .map(|entries| entries.flatten().any(|e| e.file_name().to_string_lossy().starts_with("libstd-")))
        .unwrap_or(false)
}

/// The `cargo build` arguments for one target (`None`: the host).
fn cargo_build_args(target: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> =
        ["build", "--release", "--locked", "--message-format=json-render-diagnostics", "-p", "bugle-app", "-p", "bugle-cli"]
            .map(String::from)
            .into();
    if let Some(t) = target {
        args.extend(["--target".into(), t.into()]);
    }
    args
}

/// Builds the executables for every architecture and returns one path per
/// executable: cargo's own output for a host build, a `lipo`-merged binary
/// (under `<target dir>/xtask/universal`) for a universal one.
fn build(archs: &Archs, ws: &Workspace) -> Result<HashMap<&'static str, PathBuf>> {
    let mut per_target = Vec::new();
    for target in archs.targets() {
        per_target.push(build_release(target)?);
    }
    let Some(expected) = archs.expected() else {
        return Ok(per_target.swap_remove(0));
    };
    let dir = ws.scratch("universal")?;
    let mut merged = HashMap::new();
    for exe in [APP_EXECUTABLE, CLI_EXECUTABLE] {
        let inputs: Vec<&Path> = per_target.iter().map(|m| m[exe].as_path()).collect();
        let output = dir.join(exe);
        lipo_create(&inputs, &output)?;
        check_archs(&output, expected)?;
        merged.insert(exe, output);
    }
    Ok(merged)
}

/// Builds both binaries for one target (`None`: the host) and returns their
/// paths as cargo reports them, so a custom target directory or
/// `build.target` is honoured and nothing stale is picked up.
fn build_release(target: Option<&str>) -> Result<HashMap<&'static str, PathBuf>> {
    let args = cargo_build_args(target);
    let mut cmd = cargo();
    cmd.args(&args);
    // Host and cross builds alike: rustc's per-target default minimum
    // (11.0 for arm64, 10.12 for x86_64) is below the shim's, and both
    // modes should produce the same LC_BUILD_VERSION. Every xtask build sets
    // it, so consecutive runs still reuse target/release.
    cmd.env("MACOSX_DEPLOYMENT_TARGET", MIN_MACOS);
    let shown: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.starts_with("--message-format")).collect();
    outln!("$ cargo {}", shown.join(" "));
    let out = interrupt::output(cmd.stderr(Stdio::inherit()), false, Wait::INTERRUPTIBLE).context("running cargo build")?;
    if !out.status.success() {
        bail!("cargo build failed ({})", out.status);
    }
    let mut exes = HashMap::new();
    for line in out.stdout.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { continue };
        if v["reason"] != "compiler-artifact" {
            continue;
        }
        let (Some(name), Some(exe)) = (v["target"]["name"].as_str(), v["executable"].as_str()) else { continue };
        for want in [APP_EXECUTABLE, CLI_EXECUTABLE] {
            if name == want {
                exes.insert(want, PathBuf::from(exe));
            }
        }
    }
    for want in [APP_EXECUTABLE, CLI_EXECUTABLE] {
        if !exes.contains_key(want) {
            bail!("cargo build did not report the {want} executable");
        }
    }
    Ok(exes)
}

fn lipo_create(inputs: &[&Path], output: &Path) -> Result<()> {
    let _ = std::fs::remove_file(output);
    run(Command::new("lipo").arg("-create").args(inputs).arg("-output").arg(output))
}

/// The architectures in a Mach-O file, from `lipo -archs`, sorted.
fn lipo_archs(path: &Path) -> Result<Vec<String>> {
    let out = interrupt::output(Command::new("lipo").arg("-archs").arg(path), true, Wait::INTERRUPTIBLE).context("running lipo")?;
    if !out.status.success() {
        bail!("lipo -archs {} failed: {}", path.display(), String::from_utf8_lossy(&out.stderr).trim());
    }
    let mut archs: Vec<String> = String::from_utf8_lossy(&out.stdout).split_whitespace().map(String::from).collect();
    archs.sort();
    Ok(archs)
}

/// The architectures of `path`; with `expected`, fails unless they are
/// exactly those.
fn check_archs(path: &Path, expected: &[&str]) -> Result<Vec<String>> {
    let archs = lipo_archs(path)?;
    let mut want = expected.to_vec();
    want.sort();
    if !want.is_empty() && archs != want {
        bail!("{} has architectures {archs:?}, expected {want:?}", path.display());
    }
    Ok(archs)
}

fn dmg_name() -> String {
    format!("{APP_NAME}-{VERSION}.dmg")
}

/// `hdiutil create` arguments for a compressed, read-only image of `folder`.
fn dmg_create_args(folder: &Path, volume: &str, dmg: &Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = ["create", "-volname", volume, "-fs", "HFS+", "-format", "UDZO", "-imagekey", "zlib-level=9", "-ov", "-srcfolder"]
        .map(Into::into)
        .into();
    args.push(folder.into());
    args.push(dmg.into());
    args
}

/// Writes a disk image holding a copy of `app` and an `Applications` link
/// to /Applications, so it can be dragged across.
fn make_dmg(app: &Path, dmg: &Path, ws: &Workspace) -> Result<()> {
    let root = ws.scratch("dmg-root")?;
    // ditto keeps the signature, extended attributes and the stapled ticket.
    run(Command::new("ditto").arg(app).arg(root.join(format!("{APP_NAME}.app"))))?;
    std::os::unix::fs::symlink("/Applications", root.join("Applications")).context("linking /Applications")?;
    // `hdiutil create` fails now and then with "Resource busy" on hosted CI
    // runners; trying again is the known cure.
    let mut attempt = 1;
    loop {
        let _ = std::fs::remove_file(dmg);
        match run(Command::new("hdiutil").args(dmg_create_args(&root, &format!("{APP_NAME} {VERSION}"), dmg))) {
            Ok(()) => break,
            Err(e) if attempt == DMG_ATTEMPTS => return Err(e),
            Err(e) => errln!("hdiutil create failed (attempt {attempt} of {DMG_ATTEMPTS}): {e:#}"),
        }
        interrupt::check()?;
        std::thread::sleep(Duration::from_secs(2 * attempt));
        attempt += 1;
    }
    std::fs::remove_dir_all(&root)?;
    Ok(())
}

/// A disk image takes a plain signature (no runtime or entitlements).
fn codesign_dmg(dmg: &Path, identity: &str) -> Result<()> {
    run(Command::new("codesign").args(["--force", "--sign", identity, "--timestamp"]).arg(dmg))
}

/// Checks the image (`hdiutil verify`), then mounts it read-only and checks
/// what is on it: the bundle (signature and architectures) and the
/// /Applications link.
fn verify_dmg(dmg: &Path, ws: &Workspace, archs: Option<&[&str]>, signed: bool) -> Result<()> {
    run(Command::new("hdiutil").arg("verify").arg(dmg))?;
    if signed {
        run(Command::new("codesign").args(["--verify", "--strict", "--verbose=2"]).arg(dmg))?;
    }
    let mount = ws.target_dir.join("xtask").join("dmg-mount");
    // An interrupted earlier run may have left its image attached here,
    // which would make the scratch cleanup and the attach fail.
    if mount.exists() {
        detach_quietly(&mount);
    }
    let mount = ws.scratch("dmg-mount")?;
    run(Command::new("hdiutil")
        .args(["attach", "-readonly", "-nobrowse", "-noautoopen", "-mountpoint"])
        .arg(&mount)
        .arg(dmg))?;
    let mut guard = Attached { mount, detached: false };
    check_dmg_contents(&guard.mount, archs)?;
    guard.detach()?;
    outln!("verified {}", dmg.display());
    Ok(())
}

/// A mounted image, detached (forcibly) when dropped without [`detach`]
/// having succeeded, so an error or panic while checking it does not leave
/// it attached.
///
/// [`detach`]: Attached::detach
struct Attached {
    mount: PathBuf,
    detached: bool,
}

impl Attached {
    fn detach(&mut self) -> Result<()> {
        run(Command::new("hdiutil").arg("detach").arg(&self.mount).stdout(Stdio::null()))
            .or_else(|_| run(Command::new("hdiutil").args(["detach", "-force"]).arg(&self.mount).stdout(Stdio::null())))?;
        self.detached = true;
        Ok(())
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        if !self.detached {
            detach_quietly(&self.mount);
        }
    }
}

/// Best-effort `hdiutil detach -force`; silent when nothing is mounted.
fn detach_quietly(mount: &Path) {
    let _ = interrupt::output(Command::new("hdiutil").args(["detach", "-force"]).arg(mount), true, Wait::teardown(Duration::from_secs(60)));
}

fn check_dmg_contents(mount: &Path, archs: Option<&[&str]>) -> Result<()> {
    let mut names: Vec<String> = std::fs::read_dir(mount)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    outln!("  dmg contents: {}", names.join(", "));
    let app = mount.join(format!("{APP_NAME}.app"));
    if !app.is_dir() {
        bail!("the disk image has no {APP_NAME}.app");
    }
    let link = std::fs::read_link(mount.join("Applications")).context("the disk image has no Applications link")?;
    if link != Path::new("/Applications") {
        bail!("Applications on the disk image points to {}", link.display());
    }
    run(Command::new("codesign").args(["--verify", "--deep", "--strict", "--verbose=2"]).arg(&app))?;
    for exe in [APP_EXECUTABLE, CLI_EXECUTABLE] {
        let found = check_archs(&app.join("Contents").join("MacOS").join(exe), archs.unwrap_or(&[]))?;
        outln!("  dmg {exe}: {}", found.join(" "));
    }
    Ok(())
}

fn codesign(path: &Path, identity: &str, identifier: Option<&str>) -> Result<()> {
    let mut cmd = Command::new("codesign");
    cmd.args(["--force", "--sign", identity, "--options", "runtime", "--entitlements"]).arg(entitlements_file());
    // Secure timestamps need Apple's server and a real identity.
    cmd.arg(if identity == "-" { "--timestamp=none" } else { "--timestamp" });
    if let Some(id) = identifier {
        cmd.args(["--identifier", id]);
    }
    run(cmd.arg(path))
}

/// The checks `bundle` runs after signing. `archs`, when given, is what
/// every executable must contain (a universal build); otherwise the
/// architectures are only printed.
fn verify(app: &Path, ws: &Workspace, archs: Option<&[&str]>) -> Result<()> {
    if !app.is_dir() {
        bail!("{} not found; run `cargo xtask bundle` first", app.display());
    }
    let contents = app.join("Contents");
    run(Command::new("plutil").arg("-lint").arg(contents.join("Info.plist")))?;
    run(Command::new("codesign").args(["--verify", "--deep", "--strict", "--verbose=2"]).arg(app))?;

    // Each signed executable: hardened runtime, and the entitlements actually
    // embedded in its signature are valid and include audio-input.
    let scratch = ws.scratch("verify")?;
    for (name, target) in [(APP_EXECUTABLE, app.to_path_buf()), (CLI_EXECUTABLE, contents.join("MacOS").join(CLI_EXECUTABLE))] {
        let out = interrupt::output(Command::new("codesign").args(["--display", "--verbose=2"]).arg(&target), true, Wait::INTERRUPTIBLE)?;
        let text = String::from_utf8_lossy(&out.stderr);
        let flags = text.lines().find(|l| l.contains("flags=")).unwrap_or("").trim();
        let ident = text.lines().find(|l| l.starts_with("Identifier=")).unwrap_or("").trim();
        let found = check_archs(&contents.join("MacOS").join(name), archs.unwrap_or(&[]))?;
        outln!("  {name}: {ident}, {flags}, {}", found.join(" "));
        if !flags.contains("runtime") {
            bail!("{} is not signed with the hardened runtime", target.display());
        }
        let ents = interrupt::output(
            Command::new("codesign").args(["--display", "--entitlements", "-", "--xml"]).arg(&target),
            true,
            Wait::INTERRUPTIBLE,
        )?;
        let file = scratch.join(format!("{name}.entitlements"));
        std::fs::write(&file, &ents.stdout)?;
        run(Command::new("plutil").arg("-lint").arg(&file))?;
        if !String::from_utf8_lossy(&ents.stdout).contains(ENTITLEMENT) {
            bail!("{} lacks the {ENTITLEMENT} entitlement", target.display());
        }
    }

    for (name, _) in license_files() {
        if !contents.join("Resources").join(name).is_file() {
            bail!("Contents/Resources/{name} is missing");
        }
    }

    // The icon must round-trip through iconutil.
    let iconset = scratch.join("icon.iconset");
    run(Command::new("iconutil")
        .args(["--convert", "iconset", "--output"])
        .arg(&iconset)
        .arg(contents.join("Resources").join(format!("{ICON_NAME}.icns"))))?;
    let n = std::fs::read_dir(&iconset)?.count();
    outln!("  icon: {n} images");
    if n < icns::ICNS_ELEMENTS.len() {
        bail!("icon has {n} images, expected {}", icns::ICNS_ELEMENTS.len());
    }

    // Every slice runs `--version`: the native one directly, an x86_64 one
    // on Apple silicon through Rosetta when it is installed.
    let rosetta = OnceCell::new();
    for exe in [APP_EXECUTABLE, CLI_EXECUTABLE] {
        let path = contents.join("MacOS").join(exe);
        check_version(exe, None, Command::new(&path).arg("--version"))?;
        for slice in foreign_slices(&lipo_archs(&path)?, host_lipo_arch()) {
            if slice == "x86_64" && *rosetta.get_or_init(rosetta_available) {
                check_version(exe, Some(&slice), Command::new("arch").args(["-x86_64"]).arg(&path).arg("--version"))?;
            } else {
                outln!("  {exe} ({slice}): not executed, this Mac cannot run that slice (no Rosetta)");
            }
        }
    }
    outln!("verified {}", app.display());
    Ok(())
}

fn check_version(exe: &str, slice: Option<&str>, cmd: &mut Command) -> Result<()> {
    let out = interrupt::output(cmd, true, Wait::INTERRUPTIBLE).with_context(|| format!("running {exe} --version"))?;
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let label = slice.map_or_else(|| exe.to_string(), |s| format!("{exe} ({s})"));
    outln!("  {label} --version: {line}");
    if !out.status.success() || !line.ends_with(VERSION) {
        bail!("{label} --version printed {line:?}, expected version {VERSION}");
    }
    Ok(())
}

/// The host's architecture as `lipo` names it.
fn host_lipo_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    }
}

/// The slices of a binary that the host does not run natively.
fn foreign_slices(archs: &[String], host: &str) -> Vec<String> {
    archs.iter().filter(|a| a.as_str() != host).cloned().collect()
}

/// Whether x86_64 code runs here (natively or through Rosetta 2).
fn rosetta_available() -> bool {
    interrupt::output(Command::new("arch").args(["-x86_64", "/usr/bin/true"]), true, Wait::INTERRUPTIBLE)
        .is_ok_and(|o| o.status.success())
}

/// How long the app's `--smoke-test` may take before it is stopped, on this
/// Mac ([`smoke`]) and in the VM (where `smoke_vm.rs` adds a minute for the
/// copies), unless `BUGLE_SMOKE_TIMEOUT` (whole seconds) says otherwise.
/// A run from a release bundle took about 40 s on an M-series host before
/// the reap-notice step was added (not timed there since) and about 90 s in
/// the VM with it and the *Open at Login* step, most of it the editors, the level meter's 2 s recording
/// (with its encode and waveform) and the short recordings of the saving and
/// reap-notice steps. 180 s is twice the slower of those, enough
/// for a debug bundle, a busy machine or a first launch that waits on a
/// permission check, while a hung run still fails within a few minutes.
const SMOKE_TIMEOUT_DEFAULT: Duration = Duration::from_secs(180);

/// The smoke-test time limit from `BUGLE_SMOKE_TIMEOUT` as
/// `std::env::var` reads it: unset or empty is the default, anything else
/// must be a whole number of seconds above 0.
fn smoke_timeout(var: Result<String, std::env::VarError>) -> Result<Duration> {
    let v = match var {
        Ok(v) => v,
        Err(std::env::VarError::NotPresent) => return Ok(SMOKE_TIMEOUT_DEFAULT),
        Err(std::env::VarError::NotUnicode(v)) => bail!("BUGLE_SMOKE_TIMEOUT={v:?}: not valid Unicode"),
    };
    let v = v.trim();
    if v.is_empty() {
        return Ok(SMOKE_TIMEOUT_DEFAULT);
    }
    match v.parse::<u64>() {
        Ok(s) if s > 0 => Ok(Duration::from_secs(s)),
        _ => bail!("BUGLE_SMOKE_TIMEOUT={v:?}: expected a whole number of seconds greater than 0"),
    }
}

/// [`smoke_timeout`] for this process, read before any build step so a bad
/// value fails early.
fn smoke_timeout_from_env() -> Result<Duration> {
    smoke_timeout(std::env::var("BUGLE_SMOKE_TIMEOUT"))
}

/// Before anything is built for a host `--smoke-test`: reads the time limit
/// (a bad value fails early) and installs the signal handling, so Ctrl-C
/// stops the app and still removes its temp directory ([`SmokeDir`]).
fn host_smoke_preflight() -> Result<Duration> {
    let limit = smoke_timeout_from_env()?;
    interrupt::install();
    Ok(limit)
}

/// A TOML basic string holding `s`.
fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The named `[hotkeys]` keys; [`smoke_config`] clears every one.
const SMOKE_HOTKEYS: [&str; 8] =
    ["capture_area", "capture_screen", "capture_window", "scroll_capture", "record", "record_gif", "ocr_latest", "pin_latest"];

/// The throwaway config the smoke test runs with: saves and history go to
/// `dir`, sync (folder or S3) is off, clipboard copy is off, and no global
/// hotkey is registered, so the run neither reads nor touches the user's
/// own config, captures, history or sync destination, and leaves a running
/// Bugle its hotkeys. Everything else is the default. Fails on a path that
/// is not UTF-8 (TOML strings must be).
fn smoke_config(dir: &Path) -> Result<String> {
    let path = |name: &str| -> Result<String> {
        let p = dir.join(name);
        let s = p.to_str().ok_or_else(|| anyhow!("smoke-test path is not UTF-8: {}", p.display()))?;
        Ok(toml_string(s))
    };
    let mut s = String::from("# Written by `cargo xtask` for one `bugle-app --smoke-test` run.\n\n[general]\n");
    s += &format!("save_dir = {}\n", path("captures")?);
    s += &format!("history_path = {}\n", path("history.jsonl")?);
    s += "copy_to_clipboard = false\nshutter_sound = false\nsystem_notifications = false\n\n";
    s += "[sync]\nenabled = false\n\n[hotkeys]\n";
    for h in SMOKE_HOTKEYS {
        s += &format!("{h} = \"\"\n");
    }
    Ok(s)
}

/// A fresh directory for one smoke run, removed on drop unless `keep`
/// (`BUGLE_SMOKE_KEEP`, which [`smoke`] reads once; the app then keeps its
/// recording too).
struct SmokeDir {
    path: PathBuf,
    keep: bool,
}

impl SmokeDir {
    fn create(keep: bool) -> Result<Self> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("bugle-xtask-smoke-{}-{nanos}-{n}", std::process::id()));
        // Exclusive: fails if the directory already exists.
        std::fs::create_dir(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let me = Self { path: dir, keep };
        for sub in ["captures", "tmp"] {
            let d = me.path.join(sub);
            std::fs::create_dir(&d).with_context(|| format!("creating {}", d.display()))?;
        }
        Ok(me)
    }
}

impl Drop for SmokeDir {
    fn drop(&mut self) {
        if self.keep {
            outln!("smoke test files kept in {}", self.path.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// The `bugle-app --smoke-test` command for one host run: the throwaway
/// `config` (with `BUGLE_CONFIG` removed, so nothing names the user's) and
/// `tmp` as `TMPDIR`, where the app puts its own scratch files (the pin's
/// PNG, the other-process recording, the editors' test images). Everything
/// else in the environment passes through, the app's `BUGLE_SMOKE_*` opt-ins
/// included.
fn smoke_command(exe: &Path, config: &Path, tmp: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("--smoke-test").arg("--config").arg(config).env_remove("BUGLE_CONFIG").env("TMPDIR", tmp);
    cmd
}

/// The error for a failed wait on the host smoke test: a time-out says so
/// plainly; anything else (a signal, a failed `waitpid`) keeps its cause.
fn smoke_wait_error(e: anyhow::Error, limit: Duration) -> anyhow::Error {
    if e.downcast_ref::<interrupt::TimedOut>().is_some() {
        anyhow!(
            "smoke test timed out: the app did not finish within {}s and was stopped \
             (BUGLE_SMOKE_TIMEOUT=<seconds> sets the limit)",
            limit.as_secs()
        )
    } else {
        e.context("waiting for the smoke test")
    }
}

/// Launches the bundled app with `--smoke-test` (overlay, toast, pin, the
/// panels and editors, a 2 s recording and short ones that stop by
/// themselves; then it quits by itself) and fails
/// if it errors or does not finish within `limit`. The app gets a throwaway
/// config ([`smoke_config`]) and its own `TMPDIR` ([`smoke_command`]), both
/// in a temp directory removed afterwards, so the run never touches the
/// user's config or data. With the signal handling installed
/// ([`host_smoke_preflight`]) the app runs in its own process group: a
/// time-out or Ctrl-C stops it and everything it started (SIGTERM, then
/// SIGKILL), and the directory is removed on the way out either way.
/// The app's own opt-ins pass through from the environment on purpose:
/// `BUGLE_SMOKE_CLIPBOARD=1` pastes through the real clipboard,
/// `BUGLE_SMOKE_MICROPHONE=1` records the microphone,
/// `BUGLE_SMOKE_LOGIN_ITEM=1` registers Bugle as a login item of the user's
/// account and unregisters it again (never set here), `BUGLE_SMOKE_SAVE`
/// saves and exports (into the throwaway `save_dir`), `BUGLE_SMOKE_KEEP`
/// keeps the files, `BUGLE_SMOKE_SCREENSHOTS` names a folder for pictures.
fn smoke(app: &Path, limit: Duration) -> Result<()> {
    smoke_run(app, limit, std::env::var_os("BUGLE_SMOKE_KEEP").is_some())
}

/// [`smoke`], keeping the temp directory if `keep`.
fn smoke_run(app: &Path, limit: Duration, keep: bool) -> Result<()> {
    let exe = app.join("Contents").join("MacOS").join(APP_EXECUTABLE);
    let dir = SmokeDir::create(keep)?;
    let config = dir.path.join("config.toml");
    std::fs::write(&config, smoke_config(&dir.path)?).with_context(|| format!("writing {}", config.display()))?;
    interrupt::check()?;
    outln!("$ {} --smoke-test --config {}  (limit {}s)", exe.display(), config.display(), limit.as_secs());
    let mut cmd = smoke_command(&exe, &config, &dir.path.join("tmp"));
    let mut child = interrupt::isolate(&mut cmd).spawn().context("launching the bundled app")?;
    let t0 = Instant::now();
    let status = interrupt::wait(&mut child, Wait::within(limit)).map_err(|e| {
        // `wait` has stopped the app on a time-out or signal; not on an
        // I/O error.
        interrupt::stop(&mut child);
        smoke_wait_error(e, limit)
    })?;
    if !status.success() {
        bail!("smoke test exited with {status}");
    }
    outln!("smoke test passed in {:.1}s", t0.elapsed().as_secs_f32());
    Ok(())
}

fn make_zip(app: &Path, zip: &Path) -> Result<()> {
    let _ = std::fs::remove_file(zip);
    run(Command::new("ditto").args(["-c", "-k", "--sequesterRsrc", "--keepParent"]).arg(app).arg(zip))
}

/// Notary credentials that never put a secret on the command line: a keychain
/// profile, or an API key whose secret is a file.
#[derive(Debug, PartialEq)]
enum NotaryCredentials {
    Profile(String),
    ApiKey { key: PathBuf, key_id: String, issuer: String },
}

fn notary_credentials() -> Result<NotaryCredentials> {
    notary_credentials_from(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

fn notary_credentials_from(var: impl Fn(&str) -> Option<String>) -> Result<NotaryCredentials> {
    if let Some(p) = var("BUGLE_NOTARY_PROFILE") {
        return Ok(NotaryCredentials::Profile(p));
    }
    match (var("BUGLE_NOTARY_KEY"), var("BUGLE_NOTARY_KEY_ID"), var("BUGLE_NOTARY_ISSUER")) {
        (Some(key), Some(key_id), Some(issuer)) => Ok(NotaryCredentials::ApiKey { key: key.into(), key_id, issuer }),
        (None, None, None) => bail!(
            "--notarize needs BUGLE_NOTARY_PROFILE, or BUGLE_NOTARY_KEY, BUGLE_NOTARY_KEY_ID and BUGLE_NOTARY_ISSUER"
        ),
        _ => bail!("--notarize: set all of BUGLE_NOTARY_KEY, BUGLE_NOTARY_KEY_ID and BUGLE_NOTARY_ISSUER"),
    }
}

fn notarize(zip: &Path, creds: &NotaryCredentials) -> Result<()> {
    let mut cmd = Command::new("xcrun");
    cmd.args(["notarytool", "submit"]).arg(zip).arg("--wait");
    // Identifiers are masked so they stay out of CI logs.
    match creds {
        NotaryCredentials::Profile(p) => {
            outln!("$ xcrun notarytool submit {} --wait --keychain-profile ***", zip.display());
            cmd.args(["--keychain-profile", p]);
        }
        NotaryCredentials::ApiKey { key, key_id, issuer } => {
            if !key.is_file() {
                bail!("BUGLE_NOTARY_KEY does not name a file");
            }
            outln!("$ xcrun notarytool submit {} --wait --key *** --key-id *** --issuer ***", zip.display());
            cmd.arg("--key").arg(key).args(["--key-id", key_id, "--issuer", issuer]);
        }
    }
    let status = interrupt::status(&mut cmd, None).context("running xcrun notarytool")?;
    if !status.success() {
        bail!("notarization failed ({status}); `xcrun notarytool log <id>` shows why");
    }
    Ok(())
}

/// Runs a command, echoing it first, and fails on a non-zero exit.
fn run(cmd: &mut Command) -> Result<()> {
    let shown: Vec<String> = std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|s| {
            let s = s.to_string_lossy();
            if s.contains(' ') {
                format!("{s:?}")
            } else {
                s.into_owned()
            }
        })
        .collect();
    outln!("$ {}", shown.join(" "));
    let status = interrupt::status(cmd, None).with_context(|| format!("running {}", shown[0]))?;
    if !status.success() {
        bail!("{} failed ({status})", shown[0]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_ids() {
        for ok in ["com.example.bugle", "io.github.some-user.bugle", "a.b"] {
            validate_bundle_id(ok).unwrap();
        }
        for bad in ["", "bugle", "com..bugle", ".com.bugle", "com.bugle.", "com.my app", "com.bugle_app", "com.büg"] {
            assert!(validate_bundle_id(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn workspace_bundle_id_is_valid() {
        let ws = Workspace::load().unwrap();
        validate_bundle_id(&ws.bundle_id).unwrap();
        assert!(ws.target_dir.is_absolute());
    }

    fn parse(args: &[&str]) -> Cmd {
        Cli::try_parse_from(std::iter::once("cargo xtask").chain(args.iter().copied())).unwrap().cmd
    }

    #[test]
    fn bundle_flags_parse() {
        let Cmd::Bundle(a) = parse(&["bundle"]) else { panic!() };
        assert!(!a.universal && !a.dmg && !a.zip);
        let Cmd::Bundle(a) = parse(&["bundle", "--universal", "--dmg", "--out", "x"]) else { panic!() };
        assert!(a.universal && a.dmg);
        assert_eq!(a.out.as_deref(), Some(Path::new("x")));
        // `dmg` takes the bundle flags; main() forces dmg on.
        let Cmd::Dmg(a) = parse(&["dmg", "--universal"]) else { panic!() };
        assert!(a.universal);
        assert!(Cli::try_parse_from(["cargo xtask", "bundle", "--universal=yes"]).is_err());
        let Cmd::Bundle(a) = parse(&["bundle", "--smoke-vm", "--zip"]) else { panic!() };
        assert!(a.smoke_vm && !a.smoke_test && a.zip);
        assert!(Cli::try_parse_from(["cargo xtask", "bundle", "--smoke-vm", "--smoke-test"]).is_err());
        let Cmd::Verify { smoke_vm, smoke_test, .. } = parse(&["verify", "--smoke-vm"]) else { panic!() };
        assert!(smoke_vm && !smoke_test);
        assert!(Cli::try_parse_from(["cargo xtask", "verify", "--smoke-vm", "--smoke-test"]).is_err());
    }

    #[test]
    fn build_plan() {
        assert_eq!(Archs::new(false).targets(), vec![None]);
        assert_eq!(Archs::new(false).expected(), None);
        assert_eq!(Archs::new(true).targets(), vec![Some("aarch64-apple-darwin"), Some("x86_64-apple-darwin")]);
        assert_eq!(Archs::new(true).expected(), Some(&["arm64", "x86_64"][..]));

        let host = cargo_build_args(None);
        assert!(!host.iter().any(|a| a == "--target"));
        assert!(host.iter().any(|a| a == "--locked") && host.iter().any(|a| a == "bugle-app") && host.iter().any(|a| a == "bugle-cli"));
        let x86 = cargo_build_args(Some("x86_64-apple-darwin"));
        assert_eq!(&x86[x86.len() - 2..], ["--target", "x86_64-apple-darwin"]);
    }

    #[test]
    fn missing_targets_name_the_rustup_command() {
        Archs::new(false).check_installed(|_| false).unwrap();
        Archs::new(true).check_installed(|_| true).unwrap();
        let e = Archs::new(true).check_installed(|t| t.starts_with("aarch64")).unwrap_err().to_string();
        assert!(e.contains("rustup target add x86_64-apple-darwin"), "{e}");
        assert!(!e.contains("add aarch64"), "{e}");
        let e = Archs::new(true).check_installed(|_| false).unwrap_err().to_string();
        assert!(e.contains("rustup target add aarch64-apple-darwin x86_64-apple-darwin"), "{e}");
    }

    #[test]
    fn host_target_is_installed() {
        let host = if cfg!(target_arch = "aarch64") { "aarch64-apple-darwin" } else { "x86_64-apple-darwin" };
        assert!(target_installed(host));
        assert!(!target_installed("no-such-target"));
    }

    #[test]
    fn dmg_plan() {
        assert_eq!(dmg_name(), format!("Bugle-{VERSION}.dmg"));
        let args = dmg_create_args(Path::new("/r"), "Bugle 1.0", Path::new("/o/Bugle.dmg"));
        let args: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args[0], "create");
        assert!(args.windows(2).any(|w| w == ["-format", "UDZO"]));
        assert!(args.windows(2).any(|w| w == ["-volname", "Bugle 1.0"]));
        assert_eq!(&args[args.len() - 3..], ["-srcfolder", "/r", "/o/Bugle.dmg"]);
    }

    #[test]
    fn release_steps_touch_the_output_last() {
        let opts =
            |notarize, signed, zip, dmg| ReleaseOptions { notarize, signed, zip, dmg, smoke_test: false, smoke_vm: false };
        use Step::*;
        assert_eq!(release_steps(&opts(false, false, false, false)), [ReplaceApp, RemoveStaleDmg, RemoveStaleZip]);
        assert_eq!(
            release_steps(&opts(false, false, false, true)),
            [MakeDmg, VerifyDmg, ReplaceApp, ReplaceDmg, RemoveStaleZip]
        );
        assert_eq!(
            release_steps(&opts(true, true, true, true)),
            [NotarizeApp, MakeDmg, SignDmg, NotarizeDmg, VerifyDmg, ReplaceApp, ReplaceDmg, Zip]
        );
        assert_eq!(release_steps(&ReleaseOptions { smoke_test: true, ..opts(false, true, false, true) }).last(), Some(&Smoke));
        // The VM smoke test runs first, on the staged bundle: before the
        // notary sees it and before anything in the output is replaced.
        assert_eq!(
            release_steps(&ReleaseOptions { smoke_vm: true, ..opts(false, false, true, false) }),
            [SmokeVm, ReplaceApp, RemoveStaleDmg, Zip]
        );
        assert_eq!(
            release_steps(&ReleaseOptions { smoke_vm: true, ..opts(true, true, true, true) }),
            [SmokeVm, NotarizeApp, MakeDmg, SignDmg, NotarizeDmg, VerifyDmg, ReplaceApp, ReplaceDmg, Zip]
        );
        // Nothing in the output directory changes before every check on the
        // staged bundle and image has passed, and the old image is never
        // deleted when a new one is being made.
        for notarize in [false, true] {
            for dmg in [false, true] {
                let steps = release_steps(&opts(notarize, notarize, true, dmg));
                let first_output = steps.iter().position(|s| *s == ReplaceApp).unwrap();
                assert!(steps[first_output..].iter().all(|s| !matches!(s, NotarizeApp | MakeDmg | SignDmg | NotarizeDmg | VerifyDmg)));
                assert_eq!(steps.contains(&RemoveStaleDmg), !dmg);
            }
        }
    }

    #[test]
    fn foreign_slices_are_the_non_host_ones() {
        let archs = vec!["arm64".to_string(), "x86_64".to_string()];
        assert_eq!(foreign_slices(&archs, "arm64"), ["x86_64"]);
        assert_eq!(foreign_slices(&archs, "x86_64"), ["arm64"]);
        assert!(foreign_slices(&archs[..1], "arm64").is_empty());
        assert_eq!(host_lipo_arch(), if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" });
    }

    /// `lipo` merging and the architecture check, on two tiny C programs
    /// (clang cross-compiles both slices without a Rust target).
    #[test]
    fn lipo_merges_and_checks_archs() {
        let ws = Workspace::load().unwrap();
        let dir = ws.scratch("test-lipo").unwrap();
        let src = dir.join("main.c");
        std::fs::write(&src, "int main(void) { return 0; }\n").unwrap();
        let mut slices = Vec::new();
        for arch in ["arm64", "x86_64"] {
            let out = dir.join(arch);
            let ok = Command::new("cc").args(["-arch", arch, "-o"]).arg(&out).arg(&src).status().is_ok_and(|s| s.success());
            if !ok {
                errln!("skipping: cc cannot build {arch}");
                return;
            }
            slices.push(out);
        }
        let fat = dir.join("fat");
        lipo_create(&slices.iter().map(PathBuf::as_path).collect::<Vec<_>>(), &fat).unwrap();
        assert_eq!(check_archs(&fat, &["x86_64", "arm64"]).unwrap(), ["arm64", "x86_64"]);
        assert!(check_archs(&slices[0], &["arm64", "x86_64"]).is_err());
        assert_eq!(check_archs(&slices[0], &[]).unwrap(), ["arm64"]);
    }

    #[test]
    fn notary_credentials_need_a_complete_set() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        assert_eq!(
            notary_credentials_from(env(&[("BUGLE_NOTARY_PROFILE", "p")])).unwrap(),
            NotaryCredentials::Profile("p".into())
        );
        assert!(matches!(
            notary_credentials_from(env(&[
                ("BUGLE_NOTARY_KEY", "/k.p8"),
                ("BUGLE_NOTARY_KEY_ID", "id"),
                ("BUGLE_NOTARY_ISSUER", "iss")
            ]))
            .unwrap(),
            NotaryCredentials::ApiKey { .. }
        ));
        assert!(notary_credentials_from(env(&[])).is_err());
        assert!(notary_credentials_from(env(&[("BUGLE_NOTARY_KEY_ID", "id")])).is_err());
    }

    #[test]
    fn smoke_timeouts() {
        use std::env::VarError;
        use std::os::unix::ffi::OsStringExt;
        let ok = |s: &str| smoke_timeout(Ok(s.to_string()));
        assert_eq!(smoke_timeout(Err(VarError::NotPresent)).unwrap(), SMOKE_TIMEOUT_DEFAULT);
        assert_eq!(ok("").unwrap(), SMOKE_TIMEOUT_DEFAULT);
        assert_eq!(ok(" 300 ").unwrap(), Duration::from_secs(300));
        for bad in ["0", "-5", "1.5", "2m", "abc"] {
            let e = ok(bad).unwrap_err().to_string();
            assert!(e.contains("BUGLE_SMOKE_TIMEOUT"), "{bad}: {e}");
        }
        let e = smoke_timeout(Err(VarError::NotUnicode(std::ffi::OsString::from_vec(vec![b'6', 0xff]))))
            .unwrap_err()
            .to_string();
        assert!(e.contains("not valid Unicode"), "{e}");
    }

    #[test]
    fn toml_strings() {
        let parse = |s: &str| toml::from_str::<toml::Table>(&format!("v = {}", toml_string(s))).unwrap()["v"].clone();
        for s in ["/tmp/a b", "C:\\x\\y", "quote \" here", "tab\tnew\nline", "\u{1}ctl", "ünï/çødé"] {
            assert_eq!(parse(s).as_str(), Some(s), "{s:?}");
        }
    }

    #[test]
    fn smoke_config_stays_in_its_directory() {
        use bugle_core::config::Config;
        use bugle_core::MediaKind;
        let dir = Path::new("/private/tmp/bugle smoke \"dir\"");
        let cfg: Config = toml::from_str(&smoke_config(dir).unwrap()).unwrap();
        assert_eq!(cfg.save_dir(), dir.join("captures"));
        assert_eq!(cfg.history_path(), dir.join("history.jsonl"));
        assert!(!cfg.sync.enabled);
        for kind in [MediaKind::Screenshot, MediaKind::Video, MediaKind::Gif] {
            assert!(!cfg.sync.applies_to(kind), "{kind:?} would sync");
        }
        assert!(!cfg.general.copy_to_clipboard && !cfg.general.shutter_sound && !cfg.general.system_notifications);
        assert!(cfg.hotkeys.bindings().is_empty(), "{:?}", cfg.hotkeys.bindings());
        assert!(cfg.hotkeys.extra.is_empty(), "every key is a named one: {:?}", cfg.hotkeys.extra);
        // Every hotkey with a default is cleared.
        let defaults: Vec<_> = Config::default().hotkeys.bindings().into_iter().map(|(n, _)| n).collect();
        assert!(defaults.iter().all(|n| SMOKE_HOTKEYS.contains(n)), "{defaults:?}");
        // A path TOML cannot hold is an error, not a lossy rewrite.
        use std::os::unix::ffi::OsStrExt;
        let bad = Path::new(std::ffi::OsStr::from_bytes(b"/tmp/bugle-\xff"));
        assert!(smoke_config(bad).unwrap_err().to_string().contains("not UTF-8"));
    }

    #[test]
    fn smoke_command_uses_the_throwaway_config() {
        use std::ffi::OsStr;
        let cmd = smoke_command(Path::new("/A/Bugle.app/Contents/MacOS/bugle-app"), Path::new("/t/config.toml"), Path::new("/t/tmp"));
        assert_eq!(cmd.get_program(), "/A/Bugle.app/Contents/MacOS/bugle-app");
        let args: Vec<&OsStr> = cmd.get_args().collect();
        assert_eq!(args, ["--smoke-test", "--config", "/t/config.toml"]);
        let envs: HashMap<&OsStr, Option<&OsStr>> = cmd.get_envs().collect();
        // BUGLE_CONFIG is removed (`--config` already wins over it; this
        // keeps a stray one out of the app entirely), TMPDIR is the run's own.
        assert_eq!(envs.get(OsStr::new("BUGLE_CONFIG")), Some(&None));
        assert_eq!(envs.get(OsStr::new("TMPDIR")), Some(&Some(OsStr::new("/t/tmp"))));
        assert_eq!(envs.len(), 2, "everything else passes through: {envs:?}");
    }

    #[test]
    fn smoke_wait_errors_name_the_cause() {
        let limit = Duration::from_secs(180);
        let e = smoke_wait_error(interrupt::TimedOut(limit).into(), limit).to_string();
        assert!(e.starts_with("smoke test timed out"), "{e}");
        assert!(e.contains("180s") && e.contains("BUGLE_SMOKE_TIMEOUT"), "{e}");
        // A signal keeps its type, so `main` still exits with 128 + it.
        let e = smoke_wait_error(interrupt::Interrupted(libc::SIGINT).into(), limit);
        assert_eq!(interrupt::exit_code(&e), Some(130));
        assert!(!format!("{e:#}").contains("timed out"), "{e:#}");
    }

    /// A fake bundle whose `bugle-app` is `script`, in a fresh directory
    /// (removed on drop) that also receives the script's report.
    fn fake_bundle(script: &str) -> SmokeDir {
        use std::os::unix::fs::PermissionsExt;
        let root = SmokeDir::create(false).unwrap();
        let macos = root.path.join("Bugle.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let exe = macos.join(APP_EXECUTABLE);
        std::fs::write(&exe, format!("#!/bin/sh\nreport=\"$(dirname \"$0\")/../../../report\"\n{script}\n")).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        root
    }

    /// `smoke` end to end with a stand-in for the app: the arguments, the
    /// config file and TMPDIR it sees, and the temp directory gone after.
    #[test]
    fn smoke_runs_the_app_in_a_temp_dir_and_removes_it() {
        let root = fake_bundle(
            r#"printf '%s\n' "$@" > "$report"
echo "TMPDIR=$TMPDIR" >> "$report"
echo "BUGLE_CONFIG=${BUGLE_CONFIG-unset}" >> "$report"
test -f "$3" && test -d "$TMPDIR" && grep -q '^\[sync\]' "$3""#,
        );
        smoke_run(&root.path.join("Bugle.app"), Duration::from_secs(30), false).unwrap();
        let report = std::fs::read_to_string(root.path.join("report")).unwrap();
        let lines: Vec<&str> = report.lines().collect();
        assert_eq!(&lines[..2], ["--smoke-test", "--config"], "{report}");
        let config = Path::new(lines[2]);
        let dir = config.parent().unwrap();
        assert!(dir.file_name().unwrap().to_str().unwrap().starts_with("bugle-xtask-smoke-"), "{report}");
        assert_eq!(lines[3], format!("TMPDIR={}", dir.join("tmp").display()));
        assert_eq!(lines[4], "BUGLE_CONFIG=unset");
        assert!(!dir.exists(), "{} was left behind", dir.display());
    }

    /// A failing app fails the run; a hung one is stopped at the limit with
    /// an error that says it timed out. The temp directory goes either way.
    #[test]
    fn smoke_failures_and_timeouts() {
        let root = fake_bundle(r#"echo "$3" > "$report"; exit 3"#);
        let e = smoke_run(&root.path.join("Bugle.app"), Duration::from_secs(30), false).unwrap_err().to_string();
        assert!(e.contains("smoke test exited with") && !e.contains("timed out"), "{e}");
        let config = std::fs::read_to_string(root.path.join("report")).unwrap();
        assert!(!Path::new(config.trim()).parent().unwrap().exists());

        // A limit with room for a loaded machine to start the script.
        let root = fake_bundle(r#"echo "$3" > "$report.tmp"; mv "$report.tmp" "$report"; exec sleep 60"#);
        let t0 = Instant::now();
        let e = smoke_run(&root.path.join("Bugle.app"), Duration::from_secs(3), false).unwrap_err().to_string();
        assert!(e.starts_with("smoke test timed out: the app did not finish within 3s"), "{e}");
        assert!(t0.elapsed() < Duration::from_secs(20), "SIGTERM ends sleep at once");
        let config = std::fs::read_to_string(root.path.join("report")).unwrap();
        assert!(!Path::new(config.trim()).parent().unwrap().exists());
    }

    /// Ctrl-C during the run (with the handler installed, as
    /// `host_smoke_preflight` does) stops the app, which has its own process
    /// group and so never sees the signal itself, and still removes the temp
    /// directory. Run in a child process so the test binary's own signal
    /// dispositions are untouched.
    #[test]
    fn smoke_interrupt_stops_the_app_and_cleans_up() {
        const PROBE: &str = "BUGLE_XTASK_SMOKE_INTERRUPT_PROBE";
        if let Some(app) = std::env::var_os(PROBE) {
            interrupt::install();
            let e = smoke_run(Path::new(&app), Duration::from_secs(60), false).unwrap_err();
            assert_eq!(interrupt::exit_code(&e), Some(130), "{e:#}");
            return;
        }
        // The stand-in records its config path and pid, then hangs; it
        // ignores nothing, so only xtask's stop can end it.
        let root = fake_bundle(r#"echo "$3 $$" > "$report.tmp"; mv "$report.tmp" "$report"; exec sleep 30"#);
        use std::os::unix::process::CommandExt;
        // Whatever fails below, nothing outlives the test: the probe gets
        // its own group, and the guard kills it and the stand-in's group.
        struct Reaper {
            child: Option<std::process::Child>,
            app: Option<libc::pid_t>,
        }
        impl Drop for Reaper {
            fn drop(&mut self) {
                // SAFETY: plain kill(2) on groups this test started (the
                // probe's own, and the stand-in's, which `isolate` made).
                if let Some(c) = &mut self.child {
                    unsafe { libc::kill(-(c.id() as libc::pid_t), libc::SIGKILL) };
                    let _ = c.wait();
                }
                if let Some(pid) = self.app {
                    unsafe { libc::kill(-pid, libc::SIGKILL) };
                }
            }
        }
        let mut reaper = Reaper {
            child: Some(
                Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "tests::smoke_interrupt_stops_the_app_and_cleans_up", "--nocapture"])
                    .env(PROBE, root.path.join("Bugle.app"))
                    .process_group(0)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap(),
            ),
            app: None,
        };
        let report = root.path.join("report");
        let t0 = Instant::now();
        while !report.exists() {
            assert!(t0.elapsed() < Duration::from_secs(20), "the stand-in never started");
            std::thread::sleep(Duration::from_millis(20));
        }
        let line = std::fs::read_to_string(&report).unwrap();
        let (config, pid) = line.trim().rsplit_once(' ').unwrap();
        let app_pid: libc::pid_t = pid.parse().unwrap();
        reaper.app = Some(app_pid);
        let child = reaper.child.take().unwrap();
        // SAFETY: plain kill(2) on the child we spawned.
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) };
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && text.contains("1 passed"), "{text}");
        assert!(!Path::new(config).parent().unwrap().exists(), "{config}'s directory was left behind");
        // SAFETY: signal 0 only checks for existence.
        let gone = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            (unsafe { libc::kill(app_pid, 0) }) != 0
        });
        assert!(gone, "the app {app_pid} survived");
        reaper.app = None;
    }
}
