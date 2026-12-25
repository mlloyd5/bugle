# Bugle

[![CI](https://github.com/mlloyd5/bugle/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/mlloyd5/bugle/actions/workflows/ci.yml)

> *"Pictures! I need pictures of Spider-Man!"* — J. Jonah Jameson, editor, the Daily Bugle

Bugle takes screenshots and records the screen from the Mac menu bar. You can mark up what you captured, copy the text
out of it, trim a recording and keep it all in a folder you choose. Coding agents can use the same tools over HTTP and
MCP. It is free, open source and written in Rust.

There is no account and no Bugle cloud. Your captures stay on your Mac unless you set up sync to your own storage or an
AI service.

## What it does

* **Capture** an area, a window, a screen or a page that scrolls.
* **Record** an area or a window as a video or a GIF, with the microphone and the Mac's own sound.
* **Annotate** with arrows, boxes, text, numbered steps, highlights, a spotlight and redactions. The original is kept.
* **Edit recordings**: trim, cut out parts, zoom in on clicks, and export as H.264, HEVC or GIF.
* **Read text** in a capture with Apple Vision, on your Mac.
* **Pin** a capture so it floats above your windows.
* **Sync** new captures to a folder that iCloud Drive or Dropbox mirrors, or to your own S3-compatible bucket.
* **Ask AI** to describe a capture or write subtitles for a recording. Use a local server (llama.cpp, Ollama,
  whisper.cpp), or OpenAI or Anthropic with your own key.
* **Automate** it from a terminal, a script or an agent.

## Install

1. Download the disk image from the [latest release](https://github.com/mlloyd5/bugle/releases/latest).
2. Open it and drag **Bugle** to **Applications**.
3. Open Bugle, click **Allow…** in its window, switch Bugle on in System Settings and click **Relaunch Bugle**.

If macOS will not open the app, or you want to check the download, see [Install](docs/guide/install.md).

### Requirements

* macOS 13 or later, on Apple silicon or Intel.
* macOS 14 or later to record the Mac's own sound. Highlighting clicks in such a recording needs macOS 15.

Bugle has been tested on macOS 26 on Apple silicon only. If it misbehaves on another Mac, please
[report it](https://github.com/mlloyd5/bugle/issues).

## Use it from a terminal

The app contains a command, `bugle`. Link it into a folder on your `PATH`:

```bash
mkdir -p ~/.local/bin
ln -sf /Applications/Bugle.app/Contents/MacOS/bugle ~/.local/bin/bugle
```

```bash
bugle capture                                  # drag over an area to capture it
bugle capture window --app Safari -c           # Safari's front window, copied too
bugle ocr                                      # print the text in the latest capture
bugle annotate --box 40,60,200,30 --open       # outline part of it, on a copy
bugle record start screen --system-audio -s 30 # record for 30 seconds
bugle edit --start 2.5 --end -1 -p gif-small   # trim it into a small GIF
```

[Command line](docs/guide/cli.md) describes every command. A command uses the permissions of the terminal that runs it.

## Connect an agent

Any MCP client can start `bugle mcp`. For Claude Code:

```bash
claude mcp add bugle -- /Applications/Bugle.app/Contents/MacOS/bugle mcp
```

The agent can then list windows, capture one, look at the picture, read its text with coordinates, draw on it and record
what it does. The same tools are available over HTTP:

```bash
export BUGLE_TOKEN=$(openssl rand -hex 32)
bugle serve &
curl -H "Authorization: Bearer $BUGLE_TOKEN" -H 'content-type: application/json' \
     -d '{"target":{"kind":"window","owner":"Safari"}}' http://127.0.0.1:4848/v1/capture
```

The server listens only on your Mac unless you change that. [Connect an agent](docs/guide/agents.md) explains the setup,
and [docs/AGENTS.md](docs/AGENTS.md) is the reference for all tools and routes.

## Guide

| | |
|---|---|
| Start | [Install](docs/guide/install.md) · [First steps](docs/guide/first-steps.md) · [Troubleshooting](docs/guide/troubleshooting.md) |
| Use | [Take screenshots](docs/guide/capture.md) · [Record your screen](docs/guide/record.md) · [Annotate a capture](docs/guide/annotate.md) · [Edit a recording](docs/guide/video-editor.md) · [Text and AI](docs/guide/text-and-ai.md) · [Sync your captures](docs/guide/sync.md) |
| Set up | [Settings](docs/guide/settings.md) · [Config file](docs/guide/config.md) |
| Automate | [Command line](docs/guide/cli.md) · [Connect an agent](docs/guide/agents.md) |
| About | [Privacy](docs/guide/privacy.md) · [Changelog](CHANGELOG.md) |

## Build from source

With Rust and the Xcode command line tools (macOS 15 SDK or newer) installed:

```bash
cargo build --release  # target/release/bugle and target/release/bugle-app
cargo xtask bundle     # dist/Bugle.app, signed ad hoc
```

[Developing Bugle](docs/DEVELOPING.md) covers tests, CI, packaging and signing.
[Architecture](docs/ARCHITECTURE.md) explains how the code is organised.

## Contributing and security

Bug reports and pull requests are welcome. Run `cargo xtask check` before you send a change.

Report a vulnerability privately, as described in [SECURITY.md](SECURITY.md).

## Why "Bugle"?

The Daily Bugle is the paper that *always* needs another picture of Spider-Man.
`bugle jameson` (the editor who demands them) is another name for `bugle serve`, the HTTP API. `bugle parker` (the one
who actually takes them) is another name for `bugle mcp`, the MCP server.

## Licence

Bugle is under the [MIT License](LICENSE). The licences of the libraries it uses are in
[THIRD-PARTY-NOTICES.txt](packaging/THIRD-PARTY-NOTICES.txt).
