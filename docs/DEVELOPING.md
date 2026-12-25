# Developing Bugle

How to build Bugle, check a change, assemble the app and test it without taking over your screen.
[ARCHITECTURE.md](ARCHITECTURE.md) explains how the code works and [RELEASING.md](RELEASING.md) how a version is
published.

## Build

You need a Mac, Rust and the Xcode command line tools (`xcode-select --install`). There is no Xcode project.

```bash
cargo build --release
```

| Result | What it is |
|---|---|
| `target/release/bugle` | the command line, with the HTTP and MCP servers |
| `target/release/bugle-app` | the menu-bar app |

`crates/bugle-platform` compiles a small Objective-C shim (`crates/bugle-platform/shim/`) with `cc`. It needs the
macOS 15 SDK or newer and targets macOS 13. The project builds with Rust 1.99, and CI pins the version it uses. No
minimum Rust version is declared.

Run the app straight from the source tree with:

```bash
cargo run -p bugle-app -- --config /path/to/test-config.toml
```

Use a config of your own for this. Give it a `save_dir` and a `history_path` under `[general]`, so a test build does not
write to your real captures and history.

| Flag of `bugle-app` | What it does |
|---|---|
| `--serve` | starts the Agent API at launch |
| `--config FILE` | uses this config file (`$BUGLE_CONFIG` does the same) |
| `--verbose` | logs debugging details |
| `--annotate SOURCE` | opens the markup editor at launch for a media id, `latest` or an image path (hidden from `--help`) |
| `--edit-video SOURCE` | opens the video editor at launch for a media id, `latest` or a video path (hidden from `--help`) |
| `--smoke-test` | runs the [smoke test](#the-smoke-test) and quits (hidden from `--help`) |

The app and the command line read `RUST_LOG` and log to stderr. When the app runs from `Bugle.app` it also logs to
`~/Library/Logs/Bugle/bugle.log`.

A binary run outside a bundle differs from `Bugle.app`:

* macOS gives the permissions to the terminal that started it, not to Bugle. That is also true of
  `Bugle.app/Contents/MacOS/bugle-app` started from a shell.
* *Open at Login*, system notifications and the log file are not available.
* It does not check for another running copy, so it can run beside an installed Bugle. Two copies register the same
  hotkeys, so give yours other ones.

## Check a change

```bash
cargo xtask check
```

This runs four things and fails if any of them does:

1. `cargo clippy --workspace --all-targets -- -D warnings`
2. `cargo test --workspace`
3. `cargo xtask notices --check`: the third-party notices match `Cargo.lock`
4. a build of the web site, which fails on a broken link

A few tests depend on the machine. The one that captures the screen for real skips that part when the terminal has no
Screen Recording permission, and one video test skips without `ffmpeg` (with libx264). Both print a line and pass.
One timing test is left out by default; run it with
`cargo test -p bugle-markup --release -- --ignored --nocapture`.

Other build tasks:

| Command | What it does |
|---|---|
| `cargo xtask notices` | writes `packaging/THIRD-PARTY-NOTICES.txt`; run it after changing `Cargo.lock` |
| `cargo xtask site` | builds the web page (`site/`) and the guide (`docs/guide/`) into `target/site`; `--out DIR` changes the folder |
| `cargo xtask icon` | writes `Bugle.icns` and a 1024 px preview from `packaging/Bugle-icon-1024.png` |
| `cargo run -p bugle-platform --example ci_probe` | prints the permissions, displays and windows this process sees, without prompting |

Every page in `docs/guide/` must be listed in `GUIDE` in `xtask/src/site.rs`, start with a `#` title and an opening
paragraph, and keep its pictures in `site/`.

## CI

[`ci.yml`](../.github/workflows/ci.yml) runs `cargo xtask check` on a GitHub-hosted macOS 26 arm64 runner for every pull
request and every push to `main`. `Cargo.lock` must be current.

CI pins its toolchain (`RUST_TOOLCHAIN` in the workflow; keep [`release.yml`](../.github/workflows/release.yml) equal).
To move to a newer Rust, change that line, fix what the new clippy reports in the same pull request and let CI confirm
it. A local clippy can be older than CI's and miss lints that CI reports.

GitHub's macOS image grants the runner's shell Screen Recording, Accessibility and microphone access and has one virtual
1024×768 display, so the capture test really captures there. That is a property of the image and could change. Before
the checks, the workflow therefore runs `ci_probe` with `--require-screen`. It never prompts, and it fails the job when
Screen Recording is not granted, there is no display or a small capture fails. Without that guard the capture test would
skip its capture part and pass.

CI does not run the smoke test. [`site.yml`](../.github/workflows/site.yml) publishes the web site after a push to `main`
that changes it.

## Build the app bundle

```bash
cargo xtask bundle              # dist/Bugle.app, signed ad hoc
cargo xtask bundle --zip        # also dist/Bugle-<version>.zip
cargo xtask dmg                 # also dist/Bugle-<version>.dmg (the same as bundle --dmg)
cargo xtask bundle --universal  # arm64 and x86_64 in one bundle
cargo xtask bundle --smoke-vm   # smoke-test the bundle in a VM before it replaces dist/Bugle.app
cargo xtask verify              # check dist/Bugle.app again; takes the path of another bundle
```

| Option | Environment | Default |
|---|---|---|
| `--sign IDENTITY` | `BUGLE_SIGN_IDENTITY` | `-` (ad hoc) |
| `--bundle-id ID` | `BUGLE_BUNDLE_ID` | `bundle_id` under `[workspace.metadata.bugle]` in the root `Cargo.toml` |
| `--build-number N` | `BUGLE_BUILD_NUMBER` | the workspace version |
| `--out DIR` | | `dist/` |
| `--universal` | | off: the architecture of this Mac |
| `--dmg` | | off (`cargo xtask dmg` turns it on) |
| `--zip` | | off (`--notarize` turns it on) |
| `--notarize` | see [Signing and notarization](#signing-and-notarization) | off |
| `--smoke-vm`, `--smoke-test` | see [The smoke test](#the-smoke-test) | off |

`bundle` builds the release binaries and assembles the app in `dist/.staging`:

* `Info.plist` with the workspace version, `LSUIElement` (menu bar only, no Dock icon) and the microphone text
* `Bugle.icns`, scaled from the artwork in `packaging/`
* `Contents/MacOS/bugle-app`, with the `bugle` command next to it
* `LICENSE.txt` and `THIRD-PARTY-NOTICES.txt` in `Contents/Resources`

It signs both executables with the hardened runtime and
[`Bugle.entitlements`](../packaging/Bugle.entitlements), which holds the microphone entitlement only. The app is not
sandboxed. The command is signed as `<bundle id>.cli`. Then it checks the result with `plutil -lint` (`Info.plist` and
the entitlements inside each signature), `codesign --verify --deep --strict`, `iconutil` and `--version`. Only a bundle
that passes replaces `dist/Bugle.app`. A build without `--dmg` or `--zip` removes the older image or zip of the same
version, because it no longer matches the app.

A locally built app can carry the path of your home folder in its panic messages. Releases are built on GitHub for that
reason.

### Universal builds

Without `--universal` the app does not start on the other kind of Mac. `--universal` builds for both and merges each
executable with `lipo`. Verification then requires both architectures and runs `--version` on each one this Mac can
execute. An Apple silicon Mac runs the Intel half through Rosetta, and says so when Rosetta is not installed.

The build stops early when the Rust standard library for a target is missing. Install both with:

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
```

Homebrew's `rust` cannot add targets, so use a rustup toolchain. Every xtask build sets `MACOSX_DEPLOYMENT_TARGET=13.0`,
the shim's minimum.

### Disk image

`--dmg` writes a compressed, read-only image named "Bugle <version>" that holds `Bugle.app` and a link to
`Applications`. It is checked with `hdiutil verify`, mounted out of sight, checked again (link, signature,
architectures) and detached. Only then are `dist/Bugle.app` and the earlier image replaced, so a failure leaves both as
they were. `hdiutil create` sometimes fails on hosted runners; it is tried up to four times.

### Bundle id, permissions and rebuilds

macOS ties the permissions and the login item to the bundle id. Changing it resets both for everyone who has the app.
It is defined only in `Cargo.toml` and still marked provisional there, so settle it before the first release.

macOS knows an ad-hoc signed app by the hash of its code. After a rebuild, System Settings can still show the old
permission as on while captures are refused. Reset the entries and allow Bugle again:

```bash
tccutil reset ScreenCapture <bundle id>
tccutil reset Microphone <bundle id>
tccutil reset Accessibility <bundle id>
```

Turn on *Open at Login* from an installed copy, not from `dist/`. The login item points at the place of the bundle, so
moving or rebuilding it there leaves a stale entry. Turn it off first, or remove it in System Settings → General →
Login Items.

## Signing and notarization

An ad-hoc signature is enough on the Mac that built the app. Other Macs need a Developer ID signature and notarization
to open it without extra steps. Releases get both from the workflow once its secrets are set, as described in
[RELEASING.md](RELEASING.md#signing-and-notarization). To do it by hand, with an identity that
`security find-identity -v -p codesigning` lists:

```bash
# Once: store the notary credentials in the keychain (asks for the password)
xcrun notarytool store-credentials bugle-notary --apple-id you@example.com --team-id TEAMID

BUGLE_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
BUGLE_NOTARY_PROFILE=bugle-notary cargo xtask bundle --notarize
```

Instead of a keychain profile, an App Store Connect API key works: `BUGLE_NOTARY_KEY` (the path of the `.p8` file),
`BUGLE_NOTARY_KEY_ID` and `BUGLE_NOTARY_ISSUER`. No secret goes on the command line, and identifiers are masked in the
log.

`--notarize` sends a temporary zip of the staged bundle with `xcrun notarytool submit --wait`, staples the ticket,
checks it with `spctl --assess` and only then writes `dist/Bugle-<version>.zip`. With `--dmg` the image is signed,
notarized and stapled too. It fails before building when the identity is ad hoc or a credential is missing.

## The smoke test

`bugle-app --smoke-test` drives the real app and then quits. It opens the overlays, a pin, the quick-access panel, both
editors, the settings and welcome windows and the *Audio Levels* prompt, starts and stops the Agent API, makes a 2 s
recording with system audio and a quiet sound, makes several short ones, and quits while a recording is being saved. Mouse and key events are
built inside the app and sent to its own windows, so your pointer does not move. A step that fails is printed as
`FAILED`, and the run then ends with exit status 1. A step the Mac cannot do (no Screen Recording permission, for
example) is reported as skipped.

It takes over the screen while it runs. Prefer a [virtual machine](#test-in-a-virtual-machine):

```bash
cargo xtask smoke-vm             # build and test in a VM
cargo xtask verify --smoke-vm    # check dist/Bugle.app, then test it in a VM
cargo xtask verify --smoke-test  # the same test on this Mac
```

`--smoke-vm` and `--smoke-test` also work on `bundle`. There, `--smoke-vm` comes first after signing: a bundle that
fails is never sent to Apple and changes nothing in `dist/`. The staging folder is left for you to look at, and the next
run removes it. `--smoke-test` comes last, after `dist/Bugle.app` was replaced.

On this Mac the test gets a throwaway config in a temporary folder. Saves, history and `TMPDIR` go there. Sync, copying,
sounds and notifications are off, no global hotkey is registered, and `BUGLE_CONFIG` is removed. Your own config,
captures, history and sync folder are not touched, and a running Bugle keeps its hotkeys. The folder is removed
afterwards, also after a failure, a time-out or Ctrl-C.

| Variable | Effect |
|---|---|
| `BUGLE_SMOKE_TIMEOUT=<seconds>` | the time limit, 180 by default; a bad value fails before anything is built |
| `BUGLE_SMOKE_KEEP=1` | keeps the temporary folder, with the recordings and window captures |
| `BUGLE_SMOKE_SAVE=1` | also saves from the markup editor and exports from the video editor |
| `BUGLE_SMOKE_CLIPBOARD=1` | also pastes through the real clipboard |
| `BUGLE_SMOKE_MICROPHONE=1` | also records the microphone |
| `BUGLE_SMOKE_SCREENSHOTS=<folder>` | saves pictures of the menu-bar interface there |
| `BUGLE_SMOKE_LOGIN_ITEM=1` | also turns *Open at Login* on and off; works only in a virtual machine |

A run took about 40 s on an Apple silicon Mac before the later steps were added, and takes 90 to 100 s in the VM. A
heavily loaded Mac can make it fail on time limits.

## Test in a virtual machine

`cargo xtask smoke-vm` runs the smoke test in a throwaway macOS VM with [Tart](https://tart.run), so nothing appears on
your screen, clipboard or speakers. It needs Apple silicon and Tart 2.22 or later.

Set it up once. The base image is tens of GB:

```bash
brew install cirruslabs/cli/tart
tart pull ghcr.io/cirruslabs/macos-tahoe-base:latest  # match your macOS: sonoma, sequoia, tahoe, golden-gate
cargo xtask smoke-vm --prepare                        # makes the local image bugle-smoke-base
```

Then, for each run:

```bash
cargo xtask smoke-vm                       # build, test in a fresh clone, delete the clone
cargo xtask smoke-vm --app dist/Bugle.app  # test an existing bundle
cargo xtask smoke-vm --cleanup             # remove clones that killed runs left behind
```

| Option or variable | Effect |
|---|---|
| `--image NAME`, `BUGLE_SMOKE_VM_IMAGE` | the prepared image, `bugle-smoke-base` by default |
| `--from IMAGE` (with `--prepare`) | the pulled image to start from |
| `--force` (with `--prepare`) | replaces the prepared image, for example after a change to the permissions it grants |
| `BUGLE_SMOKE_VM_BOOT_TIMEOUT=<seconds>` | how long the VM may take to start, 300 by default |
| `BUGLE_SMOKE_VM_UNTESTED_GUEST=1` | lets `--prepare` try a macOS newer than 27 |

### The prepared image

`--prepare` clones the pulled image, starts it and grants Bugle Screen Recording, Microphone, Accessibility and Post
Event in the guest's TCC databases. This works because the Cirrus Labs `-base` and `-xcode` images have SIP disabled
inside the guest. The SIP of your Mac is never touched.

It stops with the cause and the fix, before writing anything, when SIP is on in the guest, when a custom SIP
configuration keeps Filesystem Protections on, when the state cannot be read, or when the guest is not macOS 14 to 27.
To turn SIP off in a guest, run `tart run --recovery <vm>`, open Options → Utilities → Terminal and enter
`csrutil disable`. An image of a macOS newer than your Mac's is refused before cloning, because it could not start.

### A run

Each run builds the bundle into `target/xtask/smoke-vm/<run>/dist` and clones the prepared image. The clone is
copy-on-write, so it is quick and runs share nothing. macOS allows two VMs at a time. The VM has no window, no host
audio and no shared clipboard. It sees the bundle read-only and one run folder it can write to.

Inside the VM the clipboard, *Open at Login* and export steps run too. The results come back in the run's `share`
folder:

| File | Content |
|---|---|
| `smoke.log` | the output, which also streams to your terminal |
| `artifacts/` | captures, history and temporary files |
| `artifacts/screenshots/` | pictures of the interface |
| `approve.log` | what the script did before starting the app |

The run fails when the app fails, when it takes longer than `BUGLE_SMOKE_TIMEOUT` plus a minute, when the VM does not
start in time, when the recording step was skipped for lack of Screen Recording, or when the *Open at Login* step was
skipped. With a cached build it takes about two minutes on an M-series Mac: the VM is ready after 20 to 45 s. Nothing is
downloaded on its own. A missing `tart` or image is an error that names the command to run.

The *Open at Login* step calls the menu item's own code, not a click. It registers the app, checks what macOS reports
and what the open menu shows, and unregisters it. macOS puts up its own *Login Item Added* notification, which is in the
two pictures of that step.

### The pictures

The smoke test checks the interface by reading its state. The pictures are for a person to look at. They show the menu
bar and the open menu while Bugle or another process records, the level meter, the *Saving…* states, the notices for
recordings that stopped by themselves, the settings and welcome windows in light and dark, *About Bugle*, and the menu
with *Open at Login* on and off.

Each picture is the whole display. `-bar` is the right end of the menu bar, always the same 400 points, and `-crop` is
the part around the menu, toast or panel. The display of the guest is 1024×768 without Retina, and its appearance is
light. Only the settings and welcome windows are also shown dark, because switching a running guest needs an Automation
permission its agent does not have.

A picture that cannot be taken is a warning. A picture that shows a toast or panel it is not about fails the run.

Before the app starts, the guest script does two things to keep the pictures clean. It records approvals for the guest
agent and Bugle in macOS's list of screen-capture approvals, so macOS does not put an alert in the middle of the screen
(macOS 26 and later). It also ends the Terminal window that the base image reopens at every login.
[ARCHITECTURE.md](ARCHITECTURE.md#xtask-packaging) has the details.

### Clean-up

The VM is stopped and deleted after every run, also after a failure or Ctrl-C (SIGINT, SIGTERM, SIGHUP and SIGQUIT). The
exit status is then 128 plus the signal, and the logs are kept. Every Tart command has a time limit, so a hung `tart`
ends with an error that names what may be left. Stopping a run with each of these signals, and cleaning up after
SIGKILL, were tried on real runs. A signal that was ignored when the run started, as `nohup` does with SIGHUP, stays
ignored.

A run that was killed outright cannot clean up. The next run, or `--cleanup`, deletes clones whose process is gone. The
name of a clone holds the id and start time of its process, so clones of running tests and all other VMs are left alone.

Every clone runs with `TART_NO_AUTO_PRUNE`. Otherwise Tart deletes pulled images from its cache when the disk has less
free space than the full size of the source, although a clone needs almost none.

## What has not been verified

Everything below is written and, where possible, covered by unit tests, but nobody has seen it work for real. Please
update this list when you test something.

Platforms:

* Bugle has been used on macOS 26 on Apple silicon only. It targets macOS 13 and later and is built for Intel too. On
  macOS 15 and on Intel the release workflow only checks the signature and runs both executables with `--version`.
* Retina displays and a second display have not been tried on real hardware. Tests cover the frames of the selection
  overlay on other displays, and the VM's display is not Retina.

Packaging:

* Developer ID signing, notarization and stapling.
* *Open at Login* from a real disk image, when macOS asks for approval, and at a real login. Turning it on and off was
  checked in the VM.
* `--smoke-vm` together with `--universal`, `--dmg` or `--notarize`. On its own it ran end to end, on `bundle` and on
  `verify`, with an ad-hoc build for one architecture.
* `smoke-vm --prepare` with any guest but macOS 26 with SIP off. The other cases, recording the screen-capture
  approvals during `--prepare`, and the time limits on hung Tart commands have unit tests only.

The app:

* Posting system notifications, and the picture attached to them. Reading the permission was checked from the bundle.
* Zoom on clicks a person made. It was checked with clicks written by hand into the event file; the timing of the file
  was measured on real recordings.
* The editors with a person's mouse and keyboard. The smoke test sends its events inside the app, so the window server,
  the keyboard layout and input methods take no part. It does not click **Export** in the video editor, and it picks
  items of the preset and zoom menus without pointing at them.
* The alert for a broken config at launch, and the clicks on *Check for Updates…*, *Edit Config File…* and *Show Log*.
* The notice for a recording without microphone access, the *Still finishing the last action* toast and the
  *(sync failed)* notice.
* Logging out or restarting during a recording, and reaching the 60 s limit for saving at such a quit.

Recording, sync and AI:

* A crash of a real ScreenCaptureKit recording, a real GIF recording that reaches its limit, and the copy to the real
  clipboard when a capture cannot be saved.
* An upload to a real S3 bucket with keys from the config file.
* Requests to the real OpenAI and Anthropic services with the default models.
