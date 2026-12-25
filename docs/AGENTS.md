# Bugle for agents

Bugle exposes one catalog of 25 actions over two transports: MCP on stdio and a
JSON HTTP API. Names, arguments and results are the same in both. This is the
exact reference for people who write agents or clients. To connect an agent
step by step, read [Connect an agent](guide/agents.md).

* [MCP](#mcp)
* [HTTP](#http)
* [Conventions](#conventions)
* [Tool reference](#tool-reference)
* [Results](#results)
* [Targets and pickers](#targets-and-pickers)
* [Recording](#recording)
* [Editing video](#editing-video)
* [Annotation document](#annotation-document)
* [Errors](#errors)
* [Security](#security)

## MCP

```bash
# Claude Code
claude mcp add bugle -- /Applications/Bugle.app/Contents/MacOS/bugle mcp
# or with a dedicated config, which must exist (a leading ~ is expanded)
claude mcp add bugle -e BUGLE_CONFIG=/path/to/config.toml -- /Applications/Bugle.app/Contents/MacOS/bugle mcp
```

Any other MCP client (Claude Desktop: `claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "bugle": { "command": "/Applications/Bugle.app/Contents/MacOS/bugle", "args": ["mcp"] }
  }
}
```

`bugle mcp` speaks newline-delimited JSON-RPC 2.0 on stdin and stdout. Logs go
to stderr.

* Methods: `initialize`, `ping`, `tools/list`, `tools/call`. There are no
  resources or prompts. Notifications are accepted and never answered.
* Protocol revisions: `2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`. The
  client's version is echoed when it is one of these, otherwise the newest is
  offered.
* Requests run concurrently, so answers can arrive out of order: match them by
  `id`. A long `tools/call` does not hold up others.
* The config is read once, at the start. Restart the server after a change.
* When stdin closes, calls in flight finish and the server exits. Call
  `record_stop` before that: the recording belongs to this process.

A successful `tools/call`:

```json
{
  "content": [
    {"type": "text", "text": "{\"media\":{…},\"rect\":{…},\"window\":null}"},
    {"type": "image", "data": "<base64 PNG>", "mimeType": "image/png"}
  ],
  "structuredContent": {"media": {}, "rect": {}, "window": null},
  "isError": false
}
```

* The `text` block is the result as compact JSON.
* `structuredContent` is the same result and always an object. The four tools
  whose result is a list (`list_displays`, `list_windows`, `history`,
  `providers`) are wrapped there as `{"result": [...]}`; their `text` block holds
  the bare array.
* The `image` block is there for `capture`, `annotate` and `get_media` (images
  only) unless `inline_image` is `false`, and for `scroll_capture` when
  `inline_image` is `true`.

A tool that fails returns `"isError": true` with one text block,
`error: <reason>`, and no `structuredContent`. Mistakes in the protocol itself are
JSON-RPC errors:

| Code | Cause |
|---|---|
| -32700 | the line is not JSON |
| -32600 | not an object, no `method`, an empty batch, `jsonrpc` is not `"2.0"`, or `id` is not a string or integer |
| -32601 | unknown method |
| -32602 | unknown tool, no `name`, or `params` or `arguments` that are not an object |

A typical loop:

1. `list_windows` → pick the window id of the app under test.
2. `capture` `{"target": {"kind": "window", "id": 1234}}` → look at the image, note
   the media id.
3. `ocr` `{"source": "<id>"}` → text with pixel bounding boxes. To turn a box into
   screen points for the next step, divide by the scale (image `width` / `rect.w`)
   and add `rect.x`, `rect.y`. This holds for screen and area captures; for a window,
   pass `"shadow": false`, because a shadow adds pixels around it.
4. `annotate` `{"source": "<id>", "annotation": {...}}` → a marked-up copy to
   hand back to a human.
5. `record_start` → drive the app → `record_stop` → `subtitles`.

## HTTP

Start it with **Start Agent API** in the menu, with `bugle-app --serve`, or without
the app:

```bash
BUGLE_TOKEN='a long secret' bugle serve --bind 127.0.0.1:4848     # alias: bugle jameson
```

The address comes from `--bind`, else `[api] bind`, else `127.0.0.1:4848`. When
Bugle.app is already running, a second start of its `bugle-app` with `--serve`
fails: use the menu of the running app.

### Routes

* All actions: `POST /v1/actions/{name}` with the tool's arguments as a JSON object.
* `POST` aliases:

  | Route | Action |
  |---|---|
  | `/v1/capture` | `capture` |
  | `/v1/scroll` | `scroll_capture` |
  | `/v1/ocr` | `ocr` |
  | `/v1/describe` | `describe` |
  | `/v1/annotate` | `annotate` |
  | `/v1/transcribe` | `transcribe` |
  | `/v1/subtitles` | `subtitles` |
  | `/v1/complete` | `complete` |
  | `/v1/edit` | `edit_video` |
  | `/v1/record/start` | `record_start` |
  | `/v1/record/stop` | `record_stop` (no body) |
  | `/v1/pin` | `pin` |
  | `/v1/copy` | `copy` |
  | `/v1/sync` | `sync` |
  | `/v1/select` | `select_area` (no body) |

* `GET` and `DELETE` routes:

  | Route | Answer |
  |---|---|
  | `GET /v1/health` | `{"ok": true, "name": "bugle", "version": "…"}` |
  | `GET /v1/displays` | `list_displays` |
  | `GET /v1/windows?all=1` | `list_windows` |
  | `GET /v1/history?limit=20` | `history` |
  | `GET /v1/record/status` | `record_status` |
  | `GET /v1/providers` | `providers` |
  | `GET /v1/permissions` | `permissions` |
  | `GET /v1/media/{id}` | `get_media`; the image only with `?inline=1` |
  | `GET /v1/media/{id}/file` | the file itself, with its content type |
  | `DELETE /v1/media/{id}?file=1` | `delete_media`; `file=1` deletes the file too |
  | `GET /v1/tools` | a bare array of `name`, `description`, `input_schema` |
  | `GET /v1/annotate/schema` | the example annotation document, without `ok` |
  | `GET /v1/openapi.json` | an OpenAPI 3.1 document |

`/v1/media/{id}/file` serves history items only (id, id prefix or `latest`), never
arbitrary file paths. The OpenAPI document covers `/v1/actions/*`, authentication,
`/v1/health` and `/v1/media/{id}/file`. It leaves the aliases out.

Every `POST` except `/v1/record/stop` and `/v1/select` needs a JSON body and
`Content-Type: application/json`. Send `{}` when there are no arguments.

### Responses

A success is status 200 with the result's fields and `"ok": true` in one object. A
list arrives as `{"ok": true, "result": [...]}`. An image adds `image_base64` and
`image_mime` (`image/png`). A failure is `{"ok": false, "error": "…"}` with a 4xx or
5xx status, see [Errors](#errors). A URL that is no route gives a 404 and
a wrong method a 405, both without a body.

### Token and origin checks

* Auth: `Authorization: Bearer <token>` or `X-Bugle-Token: <token>` on every
  route, `/v1/health` included.
* The menu-bar app never serves without a token. With none in the config it makes
  one (64 hex digits), saves it as `[api] token` and offers **Copy Agent API Token**
  in the menu.
* `bugle serve` takes `--token` or `BUGLE_TOKEN`, else `[api] token`. Prefer the
  variable or the config: other users of the Mac can read command lines. An empty
  value counts as not given. Without any token it serves on a loopback address and
  prints a warning. On any other address it refuses to start.
* On a loopback bind, requests whose `Host` is not a loopback name (`127.0.0.1`,
  `localhost` or `[::1]`, with or without port) get 403, even with a valid token.
  This blocks DNS-rebinding pages.
* With no token, a request that a browser marks as coming from another origin
  gets 403 on every route and method: an `Origin` header that is not the API's
  own address (`http://<Host>`), or `Sec-Fetch-Site` other than `same-origin` or
  `none`. Clients that send neither header (`curl`, HTTP libraries, agents) are
  unaffected; do not add an `Origin` header by hand. With a token configured the
  token alone decides.
* CORS (`[api] cors = true`) is off by default. Web pages need it and the token.
  Without a token it is ignored with a warning.
* The listener speaks plain HTTP. Off the loopback interface the token and the
  images travel unencrypted.

### Example

```bash
H="Authorization: Bearer $BUGLE_TOKEN"; J='Content-Type: application/json'; U=http://127.0.0.1:4848/v1
curl -s -H "$H" -H "$J" \
  -d '{"target":{"kind":"area","rect":{"x":0,"y":30,"w":1280,"h":720}},"max_edge":800}' $U/capture \
  | python3 -c 'import sys,json,base64; d=json.load(sys.stdin); open("shot.png","wb").write(base64.b64decode(d["image_base64"])); print(d["media"]["id"])'
curl -s -H "$H" -H "$J" -d '{"source":"latest"}' $U/ocr
curl -s -H "$H" -H "$J" \
  -d '{"source":"latest","annotation":{"shapes":[{"type":"arrow","from":{"x":10,"y":10},"to":{"x":300,"y":200}}],"canvas":{"padding":32,"background":"mono"}}}' $U/annotate
curl -s -H "$H" $U/media/latest/file -o annotated.png
```

## Conventions

* `source` accepts a media id, an id prefix of at least 4 characters that matches
  one item, `latest`, or a file path. It defaults to `latest`: the newest item
  whose file still exists. A value with a `/` or a leading `~` is always a path.
  A bare name is looked up in the history first.
* A file given by path is not added to the history. The `id` returned for it, for
  example by `ocr` or `get_media`, cannot be used in a later call. Pass the path
  again.
* `delete_media` takes an id or prefix only and refuses `latest`.
* Coordinates of targets, displays, windows and pins are screen points, with the
  origin at the top left of the main display. Annotation, crop and OCR coordinates
  are image pixels. On a Retina display an image has more pixels than its area has
  points, usually 2 for 1.
* A rect is `{"x", "y", "w", "h"}`; a point is `{"x", "y"}`.
* `output` is a file or a folder. Use absolute paths: an MCP client may start the
  server with `/` as its working directory. A leading `~/` is expanded, missing
  folders are created, and an existing file is replaced. Without `output` the file
  goes to the configured save folder under a new name.
* For images, `format` decides the file format, else the extension of `output`
  (`png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`), else the config. If `format` and the
  extension disagree, the extension is changed, so read `media.path` in the answer.
  WebP is limited to 16383 pixels a side and JPEG to 65535; a larger image is saved
  as PNG.
* The inline image is a PNG scaled down to `max_edge` pixels on its long side
  (default 1600, clamped to 16..8192). The saved file keeps its full size. To get
  positions in image pixels, use `ocr` boxes or the `width` and `height` of the media
  record, not the scaled picture.
* Unknown arguments are ignored without an error, so check spelling against
  `tools/list` or `GET /v1/tools`.

## Tool reference

`?` marks a field that can be missing. Optional arguments fall back to the config.

| Tool | Arguments | Returns |
|---|---|---|
| `capture` | `target` (default: the main display), `delay` (seconds), `format` (png/jpeg/webp/tiff), `quality` (1-100, JPEG only), `copy`, `output`, `label`, `shadow`, `hide_cursor` (default true), `inline_image` (default true), `max_edge` | `media`, `rect`, `window` (or null) + image |
| `list_displays` | – | list of displays |
| `list_windows` | `all` (also off-screen and system windows) | list of windows, front-most first |
| `ocr` | `source`, `languages` (list of codes such as `en-US`), `fast`, `region` (rect in pixels), `engine` (`vision` or a provider name) | `media_id`, `text`, `lines` (`[{text, bbox, confidence}]`; empty with an AI provider), `engine`, `truncated`? |
| `describe` | `source`, `prompt`, `provider`, `with_ocr` (images only) | `description`, `provider`, `model`, `ocr` (or null), `truncated`? |
| `annotate` | `annotation` (required), `source`, `output`, `copy`, `inline_image` (default true), `max_edge` | `media` + image |
| `annotate_schema` | – | example document |
| `scroll_capture` | `rect` (required, screen points), `max_frames` (default 40, clamped to 2..500), `step_lines` (default -8, negative = down, at most 100 either way, not 0), `settle_ms` (default 350, clamped to 50..5000), `horizontal`, `format`, `quality`, `copy`, `label`, `output`, `inline_image` (default false), `max_edge` | `media`, `stats` (`frames`, `stitched_pixels`, `stopped_reason`) |
| `record_start` | see [Recording](#recording) | status, `warning`? |
| `record_stop` | – | `media` |
| `record_status` | – | status |
| `transcribe` | `source`, `provider`, `language` (such as `en`) | `media_id`, `transcript` (`language`, `text`, `segments` `[{start, end, text}]`, `provider`), `srt` |
| `subtitles` | `source`, `format` (srt/vtt, default srt), `provider`, `language`, `output` | `media_id`, `path`, `segments` (a count), `text` |
| `edit_video` | see [Editing video](#editing-video) | `media` |
| `complete` | `prompt` (required), `provider`, `system` | `text`, `truncated`? |
| `history` | `limit` (default 20) | list of media, newest first; items whose file was deleted are hidden, not removed |
| `history_prune` | `dry_run` | `pruned` (media removed, or that would be), `dry_run`; files are never touched |
| `get_media` | `source`, `inline_image` (default true), `max_edge` | the media record + image for images |
| `delete_media` | `id` (required), `delete_file` (default false) | `deleted` (false when no item has the id) |
| `pin` | `source`, `frame` (rect in screen points; a negative `x` or `y` = top right corner, `w` and `h` 0 = the image's size), `opacity` (0-1) | `pinned` (media) |
| `copy` | `source` | `copied` (media id) |
| `sync` | `source` | `media` (new `path` or `url`), `sync` (`action`, `destination`, `path`, `url`, `sidecars?`) |
| `select_area` | – | `rect`, or null when the user cancels |
| `providers` | – | list of providers |
| `permissions` | – | `screen_recording`, `accessibility` (booleans), `microphone` (`authorized`, `denied`, `restricted` or `not_determined`; read without prompting) |

Notes:

* `copy` in `capture` and `scroll_capture` defaults to `[general]
  copy_to_clipboard`. If the image cannot be saved, it is put on the clipboard
  instead and the error starts with `not saved, but copied to the clipboard`. Send
  `"copy": false` to leave the user's clipboard alone. `annotate` copies when `copy`
  is true or the config says so.
* `ocr` on a video or GIF reads its first frame. `describe` samples 4 frames.
  `annotate` on a video or GIF draws on the first frame.
* `engine: "vision"` runs on this Mac. A provider name sends the image to that
  provider, and so does `[ocr] engine` when it names one.
* `history_prune` keeps entries on an unmounted volume or in an empty folder,
  entries with a synced URL, and entries less than a minute old.
* `delete_file` deletes for good, not to the Trash.
* The `action` of a sync is `copied`, `moved`, `uploaded` or `already there`. `sync`
  works also when automatic sync is off. With automatic sync on, new files are synced
  before the call returns; in move mode `media.path` is the new place.
* `scroll_capture` posts scroll events in the middle of `rect`, needs Accessibility
  access and scrolls back at the end. `stopped_reason` is `end of content`,
  `max frames`, `no measurable scroll`, `frame size changed` or `canvas limit` (200
  megapixels).

## Results

A media record:

```json
{
  "id": "3f9a1c7be204",
  "kind": "screenshot",
  "path": "/Users/you/Pictures/Bugle/Bugle 2026-01-15 at 10.30.00.png",
  "created_at": "2026-01-15T09:30:00Z",
  "width": 1600,
  "height": 1200,
  "duration_seconds": null,
  "label": null,
  "source": "area 100,100,800,600",
  "parent": null,
  "bytes": 184223
}
```

| Field | Meaning |
|---|---|
| `kind` | `screenshot`, `scroll_capture`, `annotated`, `video`, `gif`, `audio`, `subtitle` or `text` |
| `width`, `height` | pixels; null for a video straight from the recorder |
| `source` | how it was made, in words; can hold a window title |
| `parent` | the id it was made from |
| `url` | link to the copy in an S3 bucket; missing without one |
| `synced_as` | file name of the synced copy; missing without one |
| `events` | path of the recording's event track; missing without one |
| `failure` | why a recording ended early; missing when it did not |
| `warning` | what a recording lacks although it was asked for, such as system audio or the microphone; missing when nothing |

Other shapes:

* Display: `id`, `frame`, `scale` (2.0 on Retina), `is_main`.
* Window: `id`, `pid`, `owner` (the app), `title`, `frame`, `layer`, `on_screen`,
  `alpha`.
* Provider: `name`, `kind`, `model`, `base_url`, `roles` and `default_for` (lists of
  `vision`, `text`, `transcriber`), `ready`, `reason` (why it is not ready, or null).
  `ready` checks the settings only. It does not contact the server.
* Recording status: `state` (`idle`, `active`, `finishing`), `format`, `started_at`,
  `elapsed_seconds`, `frames`, `output`, `audio_levels?`, `failure?`.

## Targets and pickers

`target` is an object with a `kind`:

| `kind` | Other fields | Captures |
|---|---|---|
| `screen` | `display` | that display, or the main one |
| `window` | `id`, or `title` and/or `owner` | the window with the id, which must be one that `list_windows` returns without `all`; else the front-most window whose title and app name contain the texts, ignoring case; without any, the front-most window |
| `area` | `rect` (required) | a rectangle, which must touch a display |
| `interactive` | – | what the user drags |
| `pick_window` | – | the window the user clicks |
| `all_screens` | – | every display in one image; not for recordings |

`pick_window` (for `capture` and `record_start`) asks the user to click a window in
the menu-bar app's picker, for when the agent cannot tell which window is meant.

* It works only when the Bugle menu-bar app serves the API (**Start Agent API** in its
  menu, or `bugle-app --serve`). `bugle serve` and `bugle mcp` answer with an error
  naming that, HTTP status 503. The CLI run in a terminal, `bugle capture
  pick-window`, shows the picker itself.
* The `Host` and token checks run first, so a client without the token never gets the
  overlay on screen.
* The picker closes after 30 seconds. A cancel or timeout is HTTP 409 (`selection
  cancelled`).
* Requests are not queued: while another pick or area selection is open, or for 3
  seconds after the user dismissed a picker, a `pick_window` request is refused with
  HTTP 409 and an error starting with `busy:`. Retry later. In the menu-bar app's API, `select_area`
  and an `interactive` target wait for the open one instead.
* Abandoning the HTTP request does not close a picker that is already up. The user or
  the 30-second timeout does.
* Space does not switch to the area selection for API requests: the result is always a
  window. `pick_window` works whatever `[screenshots] window_picker` says.
* A `delay` counts from the click, not from the request. For `interactive` it runs
  before the selection.

A cancelled `interactive` selection is a 409 too. A cancelled `select_area` is a
success with `"rect": null`.

## Recording

`record_start` takes:

| Argument | Meaning |
|---|---|
| `target` | as above, but not `all_screens`; default the main display; at least 2x2 points |
| `format` | `mp4` (default), `mov` or `gif` |
| `fps` | GIF 1-30; mp4/mov 1-60, with the ScreenCaptureKit recorder only |
| `microphone`, `system_audio` | audio sources; not for GIF |
| `mix_audio` | one audio track instead of two |
| `microphone_gain`, `system_audio_gain` | 0-8, 1.0 = unchanged |
| `ducking`, `ducking_amount_db` | lower the system audio while the microphone is active, by 0-60 dB |
| `max_seconds` | stops capturing by itself; the system recorder takes whole seconds, at least 1 |
| `highlight_clicks` | shows clicks; needs macOS 15 with the ScreenCaptureKit recorder; not for GIF |
| `cursor_events` | writes `<file>.events.json` with the pointer and clicks |
| `hide_cursor` | leaves the pointer out of the frames; implies `cursor_events` |
| `output`, `label` | as for `capture` |

The gains and ducking apply only with both sources: to their shares of the mixed
track, or to each separate track without `mix_audio`. Defaults come from
`[recordings]`. For `microphone`, `system_audio`, `mix_audio`, `highlight_clicks`,
`cursor_events` and `hide_cursor` a `false` does not switch off what the config turns
on.

With `[recordings] backend = "auto"`, video uses the ScreenCaptureKit recorder when
system audio, `cursor_events` or `hide_cursor` is asked for, and the system's
`screencapture` otherwise. The ScreenCaptureKit recorder needs macOS 14. On macOS 13, or
with `backend = "system"`, Bugle records without system audio: the result of
`record_start` and the media record then have a `warning` that says so. The pointer stays
in the frames there, which only the log says.

One process records one thing at a time. A recording belongs to the process that
started it; `record_status` and `record_stop` act on that process's own engine. While
one runs, the Bugle menu-bar app on the same Mac (same config) shows it in the menu
bar within a second or two, whichever process started it (`bugle serve`, `bugle mcp`,
`bugle record`), but cannot stop another process's recording: its Stop
entry is disabled and names the recording process. Stop it with
`record_stop` on the server that started it. Once a recording stops capturing by itself
(its `max_seconds`, a GIF cap, or a failure), the menu bar stops showing it even before
that `record_stop`, which still returns its media record.

A recording that reached its `max_seconds` stays `finishing` until `record_stop`
collects it. The menu-bar app finishes one of its own by itself. `record_stop` then
returns that recording's `media`, or its error with the same status as a failed stop,
once, within 10 minutes and before the next start. While the app is still saving it,
`record_start` answers 409 `busy`; retry a moment later. With `bugle serve` and
`bugle mcp`, a new `record_start` saves the finished recording first. Its record is then
only in `history`.

A GIF is held in memory. It stops at 10 minutes or 1 GiB of frames, whichever comes
first, and the reason is in `failure`.

### Audio levels

While a recording captures audio with the ScreenCaptureKit recorder, `record_status`
(and the status `record_start` returns) carries `audio_levels`:

```json
{"microphone": {"peak_db": -18.2, "rms_db": -31.0}, "system_audio": null}
```

Values are dBFS (0 = full scale), floored at -100 for silence, measured as recorded
(before the gains and ducking). The peak falls at 20 dB/s once the signal drops and the
RMS is averaged over 0.3 s, so polling a few times a second is enough. A source the
recording does not capture (a microphone that could not be opened, or one whose sample
format the meter cannot read) is `null`. The field is absent when idle, finishing,
recording a GIF, or on the `screencapture` recorder, which does not report levels.

Without microphone access the ScreenCaptureKit recorder goes on without the microphone and
says so in `warning`. Check `permissions` first. The `screencapture` recorder does not
report it.

### When capture stops early

When the ScreenCaptureKit recorder stops capturing early, `record_status` turns
`finishing` and carries `failure`, a message saying why, and capture (microphone
included) ends at that moment. What `record_stop` returns then depends on the cause:

* The capture stream stopped (screen recording permission revoked, the recorded display
  unplugged or the window closed, or the user stopping it from the system's
  screen-sharing control): the recording is saved up to that point, and the media record
  carries the same `failure` (also when the menu-bar app already finished it). With
  nothing captured, it fails with `no frames were captured (<why>)`.
* Writing the file failed: nothing is kept, and `record_stop` fails with
  `recording failed: <cause>`.

### Event track

`cursor_events` writes a JSON file named after the whole file name, `clip.mp4.events.json`
for `clip.mp4`:

```json
{
  "format": "bugle-events",
  "version": 1,
  "area": {"x": 0, "y": 30, "w": 1280, "h": 720},
  "cursor_in_video": true,
  "duration": 12.4,
  "fps": 30,
  "events": [
    {"t": 0.0, "type": "move", "x": 640.0, "y": 360.0},
    {"t": 1.52, "type": "down", "button": "left", "x": 702.5, "y": 118.0},
    {"t": 1.61, "type": "up", "button": "left", "x": 702.5, "y": 118.0}
  ]
}
```

`t` is seconds on the video's timeline. `x` and `y` are points from the top left of
`area`, or of the window for a window recording. `button` is `left`, `right`
or `middle`. `area_changed: true` means that a recorded window was resized, so its
positions no longer match the frames. No keys are logged.

## Editing video

`edit_video` never changes its source; an `output` that is the source is refused.

| Argument | Meaning |
|---|---|
| `source` | a video (`.mp4`, `.mov`, `.m4v`) or GIF |
| `start`, `end` | seconds; negative = from the end |
| `cuts` | `[{"start", "end"}]`, ranges to remove; the rest is joined |
| `preset` | `original` (default), `lossless`, `high`, `hevc`, `1080p`, `720p`, `540p`, `gif`, `gif-small` |
| `fps` | re-encodes a video (at most 120), resamples a GIF (at most 50); not with `lossless` |
| `max_size` | long side of GIF output, in pixels, clamped to 16..8192 |
| `zoom` | factor above 1, at most 4: zoom in on clicks |
| `click_zooms` | `[{"t": 4.2, "zoom": 3}]`: the level of one click, by its time; overrides `zoom`; 1 leaves the click out |
| `smooth_cursor` | draws a smoothed pointer into a recording made with `hide_cursor` |
| `output`, `label` | as for `capture` |

The new record's `parent` is the source when that is a history item.

`original` copies video samples only when the cut starts on a keyframe and re-encodes
otherwise, so trimmed-off footage is not left in the file. `lossless` always copies:
faster and without quality loss, but a cut between keyframes keeps up to one keyframe
interval (2 s for recordings of the ScreenCaptureKit recorder) before the start in the
file, hidden by an edit list and recoverable. It takes video sources only.

`cuts` may overlap or reach outside `start..end`. The parts left are joined back to back,
audio included; kept parts under 10 ms are dropped. `original` copies only when every kept
part starts on a keyframe. A result shorter than 0.05 s is a 400. A GIF frame a cut splits
keeps the part shown on each side. A plain edit of a recording with an event track writes
the track along, trimmed the same way.

`output` decides between `.mp4` and `.mov`. A `.gif` output works with `original`, `gif`
and `gif-small`; the GIF presets refuse a video extension.

`zoom`, `click_zooms` and `smooth_cursor` read the recording's event track (made by
`record_start` with `cursor_events` or `hide_cursor`); without one they are a 400. They
re-render every frame (at the recording's frame rate, or at least 30 fps when the track
does not name one; at most 60 unless `fps` asks for more), so `lossless` is refused with them
and `original` and `high` encode H.264 (`hevc`: HEVC). The audio tracks are copied back in
untouched. Zoom follows clicks inside the recorded area only, and not one in the last 0.3 s,
which is usually the click that stopped the recording. `click_zooms` entries must each name
one of those clicks (within 0.05 s), else the edit is a 400 that lists the nearest ones.
Without `zoom` only the named clicks zoom. Their times are on the source recording's
timeline, even when `cuts` are present. The output of an effects edit has no event track.

One engine runs at most two edits at a time; a third is refused with a 409 `busy`. Try
again when one has finished.

## Annotation document

The `annotation` argument of `annotate`, also the file of `bugle annotate --spec`:

```json
{
  "crop": {"x": 0, "y": 0, "w": 800, "h": 500},
  "style": {"color": "blue", "stroke_width": 5},
  "shapes": [
    {"type": "ellipse", "rect": {"x": 50, "y": 50, "w": 200, "h": 120}, "fill": "#00FF0040"},
    {"type": "arrow", "from": {"x": 300, "y": 400}, "to": {"x": 150, "y": 180}, "arrow": "fancy", "color": "red"},
    {"type": "text", "at": {"x": 320, "y": 420}, "text": "Two\nlines", "background": "#000000B0", "color": "white"},
    {"type": "counter", "at": {"x": 100, "y": 100}},
    {"type": "redact", "rect": {"x": 500, "y": 300, "w": 200, "h": 80}, "mode": "secure_blur"},
    {"type": "spotlight", "rect": {"x": 40, "y": 40, "w": 300, "h": 200}, "dim": 0.5}
  ],
  "canvas": {"padding": 40, "background": "gradient:#1e3c72,#2a5298", "corner_radius": 16, "shadow": true},
  "scale": 1.0
}
```

Every top-level field is optional. They apply in this order:

1. `crop` cuts the image, in pixels. All shape coordinates count from the crop's corner.
2. `shapes` are drawn in the order given. `style` sets defaults for them.
3. `canvas` adds the space and background around the image.
4. `scale` resizes the final image, for example `0.5` for a Retina capture.

### Shapes

Coordinates are image pixels from the top left. Fields in bold are required.

| `type` | Fields | Style fields used |
|---|---|---|
| `rectangle` | **`rect`**, `radius` (default 0) | `color`, `fill`, `stroke_width`, `opacity` |
| `ellipse` | **`rect`** | `color`, `fill`, `stroke_width`, `opacity` |
| `line` | **`from`**, **`to`** | `color`, `stroke_width`, `opacity` |
| `arrow` | **`from`**, **`to`** (the head), `arrow`: `standard` (default), `double`, `slim`, `fancy` | `color`, `stroke_width`, `opacity` |
| `freehand` | **`points`** (list of points) | `color`, `stroke_width`, `opacity` |
| `text` | **`at`** (top left), **`text`**, `background` (a color behind the text) | `color`, `font_size`, `opacity` |
| `highlight` | **`rect`** | `color`, `opacity` |
| `counter` | **`at`** (the centre), `number` (default: one more than the last) | `color`, `font_size`, `opacity` |
| `redact` | **`rect`**, `mode`: `pixelate` (default), `blur`, `black_out`, `secure_blur`; `strength` (block size, or sigma for `blur`; 0 = automatic) | – |
| `spotlight` | **`rect`**, `dim` (0-1, default 0.6; darkens everything outside) | – |
| `image` | **`at`** (top left), **`path`** (absolute; `~` is not expanded), `scale` (default 1) | – |

* Style fields sit directly on the shape, not in a `style` object. A field that is not
  set comes from the document's `style`, then from `[markup]` in the config (by default
  `color` `#FF3B30`, `stroke_width` 4, `font_size` 28). `fill` has no default. `opacity` is
  0-255.
* A `highlight` multiplies the pixels by its color, like a marker pen. Without a `color`
  of its own or in the document's `style` it is yellow, whatever `[markup]` says.
* `text` breaks into lines at `\n`, `\r\n`, `\r`, U+2028 and U+2029. Chinese, Japanese,
  Korean and symbols work; emoji do not.
* `strength` applies to `pixelate` and `blur`. Use `black_out` for secrets: it replaces
  the pixels with solid black.

### Colors and canvas

A color is `#RGB`, `#RRGGBB`, `#RRGGBBAA` or a name: `red`, `orange`, `yellow`, `green`,
`blue`, `purple`, `pink`, `white`, `black`, `gray`, `transparent`.

| `canvas` field | Default | Meaning |
|---|---|---|
| `padding` | 48 | space on each side, in pixels |
| `background` | `none` | see below |
| `corner_radius` | 12 | rounds the image's corners |
| `shadow` | true | drop shadow; needs `padding` |
| `border`, `border_width` | none, 0 | a solid frame of that color and width |

`background` is `none` (transparent), a color, a preset (`sunset`, `ocean`, `forest`,
`candy`, `mono`, `midnight`, `peach`, `mint`), `gradient:#a,#b` with an optional angle in
degrees (`gradient:#a,#b,90`, default 135), an object
`{"from": "#a…", "to": "#b…", "angle": 90}` (also 135 by default), or `auto` for
`[markup] background` in the config. Anything else is a 400 that lists the choices.

### Limits

| What | Limit |
|---|---|
| `scale`, `image.scale` | 0.05 to 8 |
| `canvas.padding`, `canvas.border_width` | 2048 |
| output size, and the size of an `image` file | 100 megapixels |
| `stroke_width` | 0 to 256 |
| `font_size` | 4 to 512 |
| `redact.strength` | 100 for `blur`, 4096 otherwise |
| coordinates and sizes | 10,000,000 either way |
| shapes | 10,000 |
| freehand points, all shapes together | 100,000 |
| one `text` | 10,000 characters |

An error names the field, for example `annotation shapes[2].stroke_width: …`.

`annotate_schema` returns an example with every shape. Do not send it back unchanged: it
lists choices as text (`"standard | double | slim | fancy"`) and has an empty `crop`.

## Errors

HTTP statuses. Over MCP the same reasons arrive as `isError` results without a status.

| Status | When |
|---|---|
| 400 | malformed JSON, a missing or invalid argument, an id prefix that is too short or ambiguous, an area outside every display, a crop outside the image, a provider that is unknown, not ready or lacks the needed role, no sync destination |
| 401 | no token or a wrong one |
| 403 | no Screen Recording access, or no Accessibility access for `scroll_capture`; a `Host` that is not loopback; a web page on another origin without a token |
| 404 | unknown action, media id, file, display or window; a media item whose file is gone |
| 409 | the user cancelled; `busy:` (a picker is open, a recording that stopped by itself is being saved, two edits are running); `record_start` while recording; `record_stop` with nothing recording |
| 413 | the body is larger than 2 MB |
| 415 | no `Content-Type: application/json` |
| 500 | everything else |
| 501 | not supported on this system |
| 503 | `pick_window` without the menu-bar app |

These come as a 500 although the caller can do something about them, so look at the text:

* `loading …`, when the file of an `image` shape cannot be read
* a provider or sync destination that cannot be reached or answers with an error

`DELETE /v1/media/{id}` with an unknown id is a 200 with `"deleted": false`.

A text answer that a provider cut off at its `max_tokens` is a success, with
`"truncated": true` beside the text (`complete`, `describe`, and `ocr` with a provider).
The field is missing for a complete answer. An answer that was cut off before any text is
an error.

## Security

A connected client can do all of this without a further question to the user:

* capture and record the screen, with microphone and system audio, and read window titles
* open image, audio and video files anywhere the user can read, by path
* write to any path the user can write to, replacing files there
* delete captures and their files
* replace the clipboard
* send images, audio and text to the configured providers
* send any file the user can read to the configured sync destination: `sync` takes a path
  and does not check the file type. In move mode the original leaves its place

There is no action that clicks, types, or changes the config. The API cannot define a
provider; a `command` provider runs only the program the config names.

Permissions belong to the app that started the process: the terminal for the CLI and for
Claude Code in a terminal, the client for a desktop client, Bugle for the menu-bar app's
API. Without Screen Recording access `capture`, `record_start` and `scroll_capture` make
macOS ask and fail with 403. `scroll_capture` does the same for Accessibility.
`permissions` reads the state without asking.
