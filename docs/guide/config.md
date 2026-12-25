# Config file

Bugle keeps all its settings in one text file in TOML format. This page lists every section and every key, with its default and meaning, and explains where the file is and what happens when it has a mistake.

## Where the file is

```text
~/Library/Application Support/bugle/config.toml
```

To open it, choose **Settings…** in the Bugle menu, then **General**, then **Edit Config File…**. If the file does not exist yet, Bugle creates it.

Bugle works without the file and uses the defaults on this page. It creates the file the first time you:

- change something in **Settings…**
- click **Edit Config File…**
- change a level under **Audio Levels** in the menu
- start the Agent API, which needs a place for its token

The file that the app creates lists the defaults with comments. You can also see it as [config.example.toml](../../config.example.toml).

When you change something in **Settings…**, Bugle changes only that key. Your comments and all other lines stay as they are.

In Terminal:

| Command | What it does |
|---|---|
| `bugle config path` | prints where the file is |
| `bugle config init` | writes a file with the defaults, without comments. It does not replace a file that exists. |
| `bugle config show` | prints the settings in use, with keys and tokens as `***` |
| `bugle config show --reveal` | prints them with keys and tokens in plain text |

### Use another file

Give `--config PATH` to `bugle`, or set the environment variable `BUGLE_CONFIG`. The file has to exist, except for `config init` and `config path`.

### Keep it private

The file can hold API keys and storage keys. A file that Bugle creates can be read only by your user account. If you made it yourself, run:

```bash
chmod 600 ~/Library/Application\ Support/bugle/config.toml
```

## How to write it

```toml
# A comment starts with a hash sign.
[general]
save_dir = "~/Desktop/Shots"
copy_to_clipboard = true

[screenshots]
format = "jpeg"
jpeg_quality = 80
```

- A name in square brackets starts a section. Each section may appear only once.
- Text needs quotation marks. Numbers, `true` and `false` do not.
- Every key is optional. A key that is missing has its default.
- In paths, `~` stands for your home folder.

## When a change takes effect

The menu-bar app notices a saved file within about two seconds. You do not have to restart it. Hotkeys change at once. The other settings wait until a running capture, recording or save is over, and until the Agent API is stopped.

The `bugle` command reads the file each time it starts. `bugle serve` and `bugle mcp` read it once, so restart them after a change.

## Mistakes in the file

**An unknown section or key** is ignored, and Bugle warns you, for example:

```text
unknown key "save_dirr" in [general] is ignored
```

The app shows this as a notice, the `bugle` command prints it. One place is stricter: an unknown key in a `[sync.destinations.…]` table is an error.

**An error**, such as a missing quotation mark or a value that is not allowed, means that Bugle cannot use the file.

| When | What happens |
|---|---|
| The app is running | It keeps the settings it has. A notice shows the line and the reason. |
| The app starts | A message says **Bugle can't read its config file**. Choose **Open Config File** to correct it, and then open Bugle again. **Use Defaults This Time** goes on without the file. |
| You run `bugle` | The command stops and prints the line and the reason. |

Bugle never overwrites a file that it cannot read.

**A hotkey that cannot be used** is skipped, and the app tells you.

**Sync settings that contradict each other**, such as a folder and a bucket at the same time, turn off sync for the captures concerned. The app shows a notice when it starts or reads the file again, and **Settings…**, **Sync** shows the reason too. The `bugle` command prints a warning.

In both cases the rest of the file still works.

If you delete the file, Bugle goes back to the defaults.

## General

Section `[general]`.

| Key | Default | Meaning |
|---|---|---|
| `save_dir` | `"~/Pictures/Bugle"` | Folder for new captures. Bugle creates it. |
| `filename_template` | `"Bugle {date} at {time}"` | Name of new files, without the ending. See [File names](#file-names). |
| `shutter_sound` | `false` | Play a sound after a screenshot and when you stop a recording. |
| `copy_to_clipboard` | `false` | Copy new screenshots, scrolling captures and annotated copies to the clipboard. |
| `history_path` | not set | File with the list of captures. Without this key it is `~/Library/Application Support/bugle/history.jsonl`. |
| `system_notifications` | `false` | Also show notices and errors in Notification Center. macOS asks once for permission. |

### File names

`filename_template` can contain these tokens:

| Token | Becomes |
|---|---|
| `{date}` | `2026-12-24` |
| `{time}` | `10.15.00` |
| `{datetime}` | `2026-12-24_10.15.00` |
| `{year}` `{month}` `{day}` | parts of the date |
| `{hour}` `{minute}` `{second}` | parts of the time |
| `{app}` | the app that owns the captured window |
| `{title}` | the title of the captured window |
| `{kind}` | `screenshot`, `scroll`, `annotated`, `recording` or `edit` |
| `{label}` | the label that the command line or an agent gave the capture, recording or edit |
| `{id}` | a short random code. It is not the id that `bugle history` shows. |

- A token without a value is left out.
- If the name is taken, Bugle adds a number: `… 2`, `… 3`.
- A `/` makes subfolders in the save folder: `"{year}/{month}/Bugle {date} at {time}"`. The template must not start with `/` or contain `..`.

## Screenshots

Section `[screenshots]`.

| Key | Default | Meaning |
|---|---|---|
| `format` | `"png"` | `"png"`, `"jpeg"`, `"webp"` or `"tiff"`. |
| `jpeg_quality` | `90` | 1 to 100, for JPEG only. |
| `window_shadow` | `true` | Keep the shadow around a captured window. |
| `downscale_retina` | `false` | Save Retina captures at half the width and height. |
| `window_picker` | `true` | **Capture Window** and **Record Window** let you point at a window. `false` takes the front window at once, and Space no longer switches between area and window. |

A picture that is too large for its format is saved as PNG: more than 16383 pixels on a side for WebP, or 65535 for JPEG.

## Recordings

Section `[recordings]`.

| Key | Default | Meaning |
|---|---|---|
| `gif_frame_rate` | `12` | Frames per second of a GIF, 1 to 30. |
| `gif_max_size` | `1200` | Longest side of a GIF in pixels. |
| `video_fps` | `30` | Frames per second of a video, 1 to 60. Only with the `stream` recorder, see below. |
| `microphone` | `false` | Record the microphone. Not for GIFs. |
| `system_audio` | `false` | Record what the Mac plays. Needs macOS 14 or later. Not for GIFs. |
| `mix_audio` | `false` | Put microphone and Mac sound on one track instead of two. |
| `microphone_gain` | `1.0` | Level of the microphone, 0 to 8. `1.0` is normal. |
| `system_audio_gain` | `1.0` | Level of the Mac's sound, 0 to 8. |
| `ducking` | `false` | Lower the Mac's sound while you talk. |
| `ducking_amount_db` | `12.0` | How much to lower it, 0 to 60 dB. |
| `ducking_threshold_db` | `-40.0` | Microphone level that counts as talking, -96 to 0 dB. |
| `ducking_attack_ms` | `10.0` | Time to fade down, 0 to 10000 milliseconds. |
| `ducking_release_ms` | `500.0` | Time to fade back up, 0 to 10000 milliseconds. |
| `highlight_clicks` | `false` | Mark mouse clicks in the video. With the `stream` recorder this needs macOS 15. |
| `cursor_events` | `false` | Also write a file with pointer movements and clicks (`.events.json`), for zooming in on clicks later. In Settings: **Save clicks for zooming later**. |
| `hide_cursor` | `false` | Leave the pointer out of the video. Also writes the `.events.json` file. For videos this needs macOS 14 or later. |
| `retina` | `true` | Record at full Retina resolution. Only with the `stream` recorder. |
| `backend` | `"auto"` | Which recorder to use: `"auto"`, `"stream"` or `"system"`. |

The levels and ducking apply only when a recording has both the microphone and the Mac's sound. The menu **Audio Levels** sets the most useful of them.

There are two recorders:

- `"system"` is the recorder that comes with macOS. It cannot record the Mac's sound or hide the pointer, and it ignores `video_fps` and `retina`.
- `"stream"` is Bugle's own recorder. It needs macOS 14 or later.

With `"auto"`, Bugle uses `stream` if `system_audio`, `hide_cursor` or `cursor_events` is on, and `system` otherwise.

## OCR

Section `[ocr]`, for reading text in captures.

| Key | Default | Meaning |
|---|---|---|
| `languages` | `[]` | Languages to look for, most important first, such as `["de-DE", "en-US"]`. Empty means automatic. |
| `accurate` | `true` | `false` is faster and reads less well. |
| `language_correction` | `true` | Correct words with a dictionary. Turn it off for codes and serial numbers. |
| `engine` | `"vision"` | `"vision"` reads on your Mac. The name of an [AI provider](#ai-providers) sends the picture there instead. |

## Annotations

Section `[markup]`. These defaults apply to annotations made with `bugle annotate` or by an agent, when they do not name a color or size themselves. In the [editor](annotate.md) you choose color and size in the window.

| Key | Default | Meaning |
|---|---|---|
| `stroke_color` | `"#FF3B30"` | Color of lines and text: `#RGB`, `#RRGGBB`, `#RRGGBBAA` or a name. |
| `stroke_width` | `4.0` | Width of lines in pixels. |
| `font_path` | not set | A font file for text. Without it, Bugle uses Arial Bold. |
| `font_size` | `28.0` | Size of text in pixels. |
| `background` | `"none"` | Background for a canvas whose background is `"auto"`. |

Color names are `red`, `orange`, `yellow`, `green`, `blue`, `purple`, `pink`, `white`, `black`, `gray` and `transparent`.

`background` can be `"none"`, a color, a gradient such as `"gradient:#FF9A8B,#FF6A88"`, or one of `sunset`, `ocean`, `forest`, `candy`, `mono`, `midnight`, `peach` and `mint`.

## Agent API

Section `[api]`. See [Connect an agent](agents.md).

| Key | Default | Meaning |
|---|---|---|
| `bind` | `"127.0.0.1:4848"` | Address and port of the API. `127.0.0.1` means that only programs on this Mac can reach it. |
| `token` | not set | Password that every request must carry. The menu-bar app creates one and saves it here when it first starts the API. |
| `cors` | `false` | Let web pages call the API. Works only with a token. |

With an address that other computers can reach, a token is required. Without one the API does not start.

## Hotkeys

Section `[hotkeys]`. Hotkeys work in every app while the menu-bar app runs.

| Key | Default | Menu item |
|---|---|---|
| `capture_area` | `"cmd+shift+4"` | **Capture Area** |
| `capture_window` | not set | **Capture Window** |
| `capture_screen` | `"cmd+shift+3"` | **Capture Screen** |
| `scroll_capture` | not set | **Scrolling Capture** |
| `record` | `"cmd+shift+5"` | **Record Video**, or stop the running recording |
| `record_gif` | not set | **Record GIF** |
| `record_window` | not set | **Record Window** |
| `stop_recording` | not set | **Stop Recording** |
| `annotate_latest` | not set | **Annotate Latest** |
| `edit_latest` | not set | **Edit Latest Recording** |
| `ocr_latest` | `"cmd+shift+2"` | **OCR Latest** |
| `pin_latest` | not set | **Pin Latest** |
| `sync_latest` | not set | **Sync Latest** |
| `open_folder` | not set | **Open Save Folder** |
| `toggle_api` | not set | **Start Agent API** or **Stop Agent API** |
| `preferences` | not set | **Settings…** |
| `quit` | not set | **Quit Bugle** |

### Hotkey syntax

Write the modifier keys first, then one key, joined with `+`:

```toml
[hotkeys]
capture_window = "ctrl+alt+w"
pin_latest = "cmd+shift+f6"
capture_screen = ""
```

An empty text (`""`) removes the hotkey. If you only delete the line, the default comes back.

| Part | Names |
|---|---|
| ⌘ | `cmd`, `command` or `super` |
| ⇧ | `shift` |
| ⌥ | `alt` or `option` |
| ⌃ | `ctrl` or `control` |
| Letters and digits | `a` to `z`, `0` to `9` |
| Function keys | `f1` to `f20` |
| Named keys | `space`, `enter`, `tab`, `escape`, `backspace`, `delete`, `home`, `end`, `pageup`, `pagedown`, `up`, `down`, `left`, `right` |
| Punctuation | `` ` `` `-` `=` `[` `]` `\` `;` `'` `,` `.` `/` |
| Number pad | `num0` to `num9`, `numadd`, `numsubtract`, `nummultiply`, `numdivide`, `numdecimal`, `numenter`, `numequal` |

Capital and small letters are the same. A name stands for a place on a US keyboard. On another layout, the key in that place counts, and the Bugle menu shows what is printed on it.

If two commands have the same keys, only one of them works. macOS has screenshot shortcuts of its own on ⌘⇧3, ⌘⇧4 and ⌘⇧5. [Settings](settings.md#when-a-shortcut-has-a-warning) shows how to solve that.

## Quick-access panel

Section `[quick_access]`, for the panel after a capture.

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `true` | Show the panel. `false` shows a short notice instead. |
| `timeout_seconds` | `8.0` | Close the panel after this time. It stays while the pointer is over it. `0` keeps it open until you close it. |
| `position` | `"bottom-right"` | `"bottom-right"`, `"bottom-left"`, `"top-right"` or `"top-left"`. |
| `annotate_app` | `"builtin"` | What **Annotate** opens. `"builtin"` is Bugle's editor. The bundle id of another app, such as `"com.apple.Preview"`, opens that app. |

> Bugle's editor saves an annotated copy. Another app changes the original file.

## Sync

Section `[sync]`. [Sync your captures](sync.md) explains how to set it up.

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `false` | Sync new captures automatically. |
| `mode` | `"copy"` | `"copy"` or `"move"`. For folders only: an upload always keeps the file on your Mac. |
| `kinds` | `["screenshot", "scroll_capture", "annotated", "video", "gif"]` | Which kinds are synced automatically. |
| `folder` | not set | Folder that receives the captures. |
| `sidecars` | `true` | Sync subtitles and the `.events.json` file together with their video. |

Use either `folder` or `[sync.s3]`, not both.

iCloud Drive is at `~/Library/Mobile Documents/com~apple~CloudDocs/`, so a folder in it is, for example, `"~/Library/Mobile Documents/com~apple~CloudDocs/Bugle"`.

### Storage bucket

Section `[sync.s3]`, for Amazon S3 and compatible storage. Without this section, nothing is uploaded.

| Key | Default | Meaning |
|---|---|---|
| `endpoint` | `"https://s3.amazonaws.com"` | Address of the storage service. |
| `bucket` | `""` | Name of the bucket. Required. |
| `region` | `"us-east-1"` | Region of the bucket. `"auto"` for Cloudflare R2. |
| `prefix` | `""` | Folder in the bucket. |
| `access_key_env` | `"AWS_ACCESS_KEY_ID"` | Environment variable with the access key. |
| `secret_key_env` | `"AWS_SECRET_ACCESS_KEY"` | Environment variable with the secret key. |
| `access_key` | not set | The access key itself, used when the two variables are not both set. |
| `secret_key` | not set | The secret key itself, used in the same case. |
| `public_url` | not set | Start of the links Bugle makes. Without it, links start with the endpoint and the bucket. |
| `multipart_threshold_mb` | `64` | Upload files of this size or more in parts, 5 to 5120. |
| `part_size_mb` | `16` | Size of each part, 5 to 5120. |

### A place for each kind

A `[sync.destinations.KIND]` table sends one kind of file somewhere else. `KIND` is `screenshot`, `scroll_capture`, `annotated`, `video`, `gif`, `audio`, `subtitle` or `text`.

| Key | Default | Meaning |
|---|---|---|
| `folder` | not set | Another folder for this kind. |
| `s3` | not set | Another bucket, as a table `[sync.destinations.KIND.s3]` with the keys of [Storage bucket](#storage-bucket). |
| `prefix` | not set | A subfolder of the place, for example `"recordings"`. |
| `mode` | not set | `"copy"` or `"move"` for this kind. Without it, `mode` of `[sync]` counts. |

```toml
[sync]
enabled = true
folder = "~/Dropbox/Bugle"

[sync.destinations.video]
prefix = "recordings"

[sync.destinations.gif]
folder = "~/Dropbox/GIFs"
mode = "move"
```

A kind with its own table is synced automatically even if it is not in `kinds`. Files of the kinds `audio` and `text` are synced only when you ask for it with `bugle sync`.

## AI providers

Section `[ai]`. [Text and AI](text-and-ai.md) explains how to set up a provider.

| Key | Default | Meaning |
|---|---|---|
| `default_vision` | `"llama"` | Provider for pictures (`bugle describe`). |
| `default_text` | `"llama"` | Provider for text (`bugle ask`). |
| `default_transcriber` | `"whisper"` | Provider for speech (`bugle transcribe`, `bugle subtitles`). |

Your file adds to these defaults and to the [five providers below](#providers-that-are-already-there): what it does not mention stays as it is.

> A provider in your file with the name of a built-in one, such as `[ai.providers.openai]`, replaces it completely. Write all the keys it needs, not only the one you change. In a file that Bugle created they are already there.

### Provider keys

Each provider has a table `[ai.providers.NAME]`. You choose the name.

| Key | Default | Meaning |
|---|---|---|
| `kind` | `"openai"` | How to talk to it, see the next table. |
| `base_url` | not set | Address of the server. Required for all kinds except `command`. |
| `model` | not set | Name of the model. Required for the kinds `openai`, `ollama` and `anthropic`. |
| `api_key` | not set | The key itself. |
| `api_key_env` | not set | Name of an environment variable that holds the key. If that variable is set, it wins over `api_key`. |
| `timeout_seconds` | `180` | How long to wait for an answer. At least 5 for a server. |
| `headers` | none | Extra HTTP headers, for example `headers = { "X-Title" = "Bugle" }`. |
| `command` | `[]` | Program and arguments, for the kind `command`. |
| `system_prompt` | not set | Standing instructions for the model, sent with pictures (`bugle describe`). `bugle ask` does not send it; give it `--system`. |
| `max_tokens` | `1024` | Longest answer, in tokens. For some models this includes what they write while thinking. Only for the kinds `openai` and `anthropic`. |

| Kind | Talks to | Pictures | Text | Speech |
|---|---|---|---|---|
| `openai` | OpenAI and compatible servers, such as llama.cpp, LM Studio and vLLM | yes | yes | yes, if the server can |
| `ollama` | Ollama | yes | yes | no |
| `anthropic` | Anthropic | yes | yes | no |
| `whisper_cpp` | the server of whisper.cpp | no | no | yes |
| `command` | a program on your Mac | yes | yes | yes |

### Providers that are already there

| Name | `kind` | `base_url` | `model` | Other keys |
|---|---|---|---|---|
| `llama` | `openai` | `http://127.0.0.1:8080/v1` | `default` | a `system_prompt` for describing screenshots |
| `ollama` | `ollama` | `http://127.0.0.1:11434` | `llava` | |
| `whisper` | `whisper_cpp` | `http://127.0.0.1:8178` | | |
| `openai` | `openai` | `https://api.openai.com/v1` | `gpt-6-luna` | `api_key_env = "OPENAI_API_KEY"`, `max_tokens = 25000` |
| `anthropic` | `anthropic` | `https://api.anthropic.com` | `claude-sonnet-5-6` | `api_key_env = "ANTHROPIC_API_KEY"`, `max_tokens = 8192` |

A config file keeps the values it was created with. A newer version of Bugle does not change the model names in it.

### Run your own program

With `kind = "command"`, Bugle starts a program and uses its output. This example makes subtitles with a script of your own:

```toml
[ai.providers.my-subtitles]
kind = "command"
command = ["/Users/you/bin/subtitles.sh", "{input}", "{output}", "{language}"]
```

The script could use `whisper-cli`, the command-line tool of whisper.cpp. It first turns the sound, an M4A file, into a WAV file, and `whisper-cli` adds `.srt` to the name it gets:

```bash
#!/bin/bash
set -e
out="${2%.srt}"
afconvert -f WAVE -d LEI16@16000 -c 1 "$1" "$out.wav"
/opt/homebrew/bin/whisper-cli -m /path/to/ggml-base.bin -l "$3" -osrt -of "$out" -f "$out.wav"
```

Make the script executable with `chmod +x`. Then run `bugle subtitles latest --provider my-subtitles`.

Give the full path of the program. An app opened from Finder does not look in the folders of Homebrew.

| Placeholder | Becomes |
|---|---|
| `{input}` | the file to work on. For a recording that you describe, it is a picture of one frame near the start. |
| `{output}` | a file where the program can write its result |
| `{prompt}` | the question or the text |
| `{language}` | the language you gave, or `auto` |
| `{model}` | the value of `model` |

If the program does not write to `{output}`, Bugle uses what it prints. For speech, the result has to be in SRT format.
