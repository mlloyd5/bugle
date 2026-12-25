# Command line

Bugle comes with a command, `bugle`, that does from a terminal or a script what the menu-bar app does with clicks: capture, record, read text, annotate, edit recordings and look things up in the history.

## Set up the command

The command is inside the app. [Install the bugle command](install.md#install-the-bugle-command) shows how to link it, so that you can type `bugle` in any terminal window. Then try it:

```bash
bugle --version
```

`bugle --help` lists every command. `bugle capture --help` explains one command with all its options.

The menu-bar app does not have to run. The command and the app use the same config file and the same history, so a capture made in one shows up in the other.

## Permissions

macOS gives permissions to the app that runs a command. When you use `bugle` in a terminal, the terminal app needs the permission, not Bugle.

| Permission | Needed for |
|---|---|
| Screen Recording | every capture and recording |
| Accessibility | `bugle scroll`, which sends scroll events |
| Microphone | `bugle record start --mic` |

```bash
bugle permissions
bugle permissions --request
```

The first command prints what is allowed, as JSON. The second asks macOS for Screen Recording and Accessibility. You find the switches in **System Settings → Privacy & Security**. Quit and reopen the terminal app after you change them.

Without Screen Recording, `bugle capture`, `bugle record start` and `bugle scroll` make macOS ask and then fail. Run them again once you have allowed it.

## Capture

```bash
bugle capture                                  # drag over an area
bugle capture screen                           # the main display
bugle capture window --app Safari              # Safari's front window
bugle capture pick-window                      # click a window
bugle capture area --rect 100,100,800,600      # x,y,width,height
bugle capture all                              # every display in one image
```

Bugle prints the file, its id and its size:

```text
/Users/you/Pictures/Bugle/Bugle 2026-01-15 at 10.30.00.png  [3f9a1c7be204]  1600x1200
```

You can leave out the first word. `--rect` means an area, `--app`, `--title` and `--window-id` mean a window, and `--display` means a screen. With none of these, Bugle lets you drag an area in a terminal. In a script, or when the output goes to a file or another command, it captures the main display at once.

While you drag an area in a terminal, press Space to pick a window instead. You can turn this off with `window_picker` in the [config file](config.md).

| Option | What it does |
|---|---|
| `--display ID` | captures this display; `bugle displays` lists the ids |
| `-w`, `--window-id ID` | captures this window; `bugle windows` lists the ids |
| `-t`, `--title TEXT` | captures the front-most window whose title contains the text |
| `-a`, `--app NAME` | captures the front-most window of an app whose name contains this |
| `-r`, `--rect X,Y,W,H` | captures this rectangle, in screen points |
| `-d`, `--delay SECONDS` | waits first |
| `-f`, `--format FORMAT` | `png`, `jpeg`, `webp` or `tiff`; without it, the ending of the `--output` file decides, then your config |
| `-q`, `--quality 1-100` | JPEG quality |
| `-c`, `--copy` | also copies the image |
| `-o`, `--output PATH` | saves to this file or folder; an existing file is replaced |
| `-l`, `--label TEXT` | stores a note in the history |
| `--no-shadow` | leaves out the window shadow |
| `--cursor` | includes the mouse pointer |
| `--ocr` | also prints the text in the capture |
| `--describe` | also describes the capture with your AI provider |
| `--pin`, `--open` | pins or opens the result; `--pin` keeps the command running until you close the pin |

Screen positions are in points and start at the top left of the main display. A display to the left of it has negative positions. An area outside every display is an error.

Three commands help you find the values:

```bash
bugle select              # drag a rectangle; prints x,y,w,h
bugle displays            # ids, sizes and scale factors
bugle windows             # ids, apps and titles, front-most first
bugle windows --all       # also off-screen and system windows
```

Bugle can capture and record only windows from the plain list. The extra ones that `--all` shows are for information.

See [Take screenshots](capture.md) for the same tasks in the app.

## Scrolling capture

```bash
bugle scroll                                               # drag the area to scroll
bugle scroll --rect 0,120,1200,800 --max-frames 60
```

Bugle waits two seconds, scrolls the area step by step and joins the pictures into one tall image. Keep the pointer still over the area until it finishes. Bugle then scrolls back.

| Option | What it does |
|---|---|
| `-r`, `--rect X,Y,W,H` | the area, in screen points |
| `--max-frames N` | stops after this many pictures (default 40, at most 500) |
| `--step LINES` | lines per step (default `-8`; negative scrolls down) |
| `--settle-ms MS` | waits this long after each step (default 350); raise it for slow pages |
| `--horizontal` | scrolls sideways |
| `-d`, `--delay SECONDS` | waits before it starts (default 2) |
| `-c`, `-o` | copies the result, or saves it to a path |

## Record

```bash
bugle record start                                   # drag an area, Ctrl-C to stop
bugle record start screen --seconds 30
bugle record start window --app Xcode --mic
bugle record start area --rect 0,30,1280,720 -f gif --fps 10 -s 8
bugle record start screen --system-audio --mic --mix-audio --duck
```

The recording runs until you press Ctrl-C or the time is up. Bugle then finishes the file and prints it. You choose what to record as for `bugle capture`, except that a recording covers one display, not `all`.

| Option | What it does |
|---|---|
| `-f`, `--format` | `mp4` (default), `mov` or `gif` |
| `-s`, `--seconds N` | stops by itself |
| `--fps N` | frames per second: 1 to 30 for a GIF, 1 to 60 for video |
| `-m`, `--mic` | records the microphone |
| `--system-audio` | records the sound of the Mac |
| `--mix-audio` | puts both sources on one audio track |
| `--mic-gain`, `--system-gain` | loudness of each source, 0 to 8; `1.0` leaves it as it is |
| `--duck`, `--no-duck` | lowers the system audio while you speak, or not |
| `--duck-amount DB` | how far it is lowered, 0 to 60 dB |
| `--clicks` | highlights mouse clicks |
| `--cursor-events` | writes the pointer and clicks to a file, for zooming later |
| `--hide-cursor` | leaves the pointer out, so that an edit can draw it back smoothly |
| `-o`, `--output PATH` | saves to this file or folder; an existing file is replaced |
| `-l`, `--label TEXT` | stores a note in the history |
| `--subtitles` | writes subtitles when the recording is done |

> `--system-audio`, `--cursor-events` and `--hide-cursor` use ScreenCaptureKit, which Bugle can record with on macOS 14 or later. On macOS 13 the video has no system audio, which `bugle` tells you when it starts, and still shows the pointer; `--cursor-events` works there too. `--fps` only affects video made this way. Together with any of these three, `--clicks` needs macOS 15.

The levels and `--duck` need both the microphone and system audio.

A GIF has no sound, and `--clicks` does nothing for it. It is kept in memory until you stop. It stops by itself after 10 minutes or 1 GiB of pictures.

A recording belongs to the command that started it. `bugle record stop` and `bugle record status` cannot reach it from another terminal. They only explain this. See [Record your screen](record.md) for recording in the app.

## Name a capture

Commands that work on a capture take a source. It can be:

- `latest`, the newest capture whose file still exists. This is the default.
- An id from `bugle history`, or its first four or more characters.
- A path to a file.

```bash
bugle ocr
bugle ocr 3f9a
bugle ocr ~/Desktop/receipt.png
```

`bugle delete` is the exception: it wants an id and refuses `latest`.

## Read text

```bash
bugle ocr
bugle ocr --lang en-US,de-DE
bugle ocr --region 0,0,800,200 --copy
bugle ocr --json
```

Your Mac reads the text with Apple Vision. Nothing is sent anywhere unless you choose an AI provider as the engine.

| Option | What it does |
|---|---|
| `--lang LANGS` | the languages to expect, separated by commas |
| `--region X,Y,W,H` | reads only this part of the image, in pixels |
| `--fast` | faster but less accurate |
| `--engine NAME` | `vision`, or the name of an AI provider |
| `-c`, `--copy` | copies the text |

`--json` adds the position of each line in the image. An AI provider returns the text only.

## Annotate

```bash
bugle annotate --box 100,100,400,200 --text "120,60:Look here"
bugle annotate --arrow 200,300,500,150 --counter 150,400 --counter 300,400
bugle annotate --redact 600,500,300,100
bugle annotate --canvas sunset --padding 60 --open
```

Bugle draws on a copy and saves it as a new capture. Positions are pixels in the image, not points on the screen, and start at the top left of the image.

| Option | What it does |
|---|---|
| `--arrow X1,Y1,X2,Y2` | an arrow from the first point to the second |
| `--box X,Y,W,H` | an outline |
| `--text X,Y:TEXT` | text at a point |
| `--redact X,Y,W,H` | pixelates an area |
| `--highlight X,Y,W,H` | marks an area like a marker pen |
| `--counter X,Y` | a numbered circle: 1, 2, 3 in the order you give them |
| `--crop X,Y,W,H` | crops first; the other positions then count from the crop's corner |
| `--canvas BACKGROUND` | puts a background around the image |
| `--padding PIXELS` | the space around the image (48 with `--canvas`) |
| `--color COLOR` | the color, such as `red` or `"#336699"` |
| `--stroke PIXELS` | the line width |
| `-o`, `-c`, `--open` | saves to a path, copies or opens the result |
| `-s`, `--spec FILE` | reads the annotations from a JSON file; `-` reads standard input |

You can repeat `--arrow`, `--box`, `--text`, `--redact`, `--highlight` and `--counter`.

A highlight is yellow, unless you give a `--color`. Everything else is red unless you changed that in the config file.

A background is one of `sunset`, `ocean`, `forest`, `candy`, `mono`, `midnight`, `peach` and `mint`, a color, a gradient such as `"gradient:#1e3c72,#2a5298"`, `none`, or `auto` for the one in your config file.

### Annotations in a file

A JSON file can hold more shapes and give each its own style:

```json
{
  "style": {"color": "blue", "stroke_width": 5},
  "shapes": [
    {"type": "ellipse", "rect": {"x": 50, "y": 50, "w": 200, "h": 120}, "fill": "#00FF0040"},
    {"type": "arrow", "from": {"x": 300, "y": 400}, "to": {"x": 150, "y": 180}, "arrow": "fancy", "color": "red"},
    {"type": "text", "at": {"x": 320, "y": 420}, "text": "Start here", "background": "#000000B0", "color": "white"},
    {"type": "highlight", "rect": {"x": 40, "y": 300, "w": 200, "h": 30}, "color": "yellow"},
    {"type": "redact", "rect": {"x": 500, "y": 300, "w": 200, "h": 80}, "mode": "black_out"}
  ],
  "canvas": {"padding": 40, "background": "ocean", "corner_radius": 16, "shadow": true}
}
```

```bash
bugle annotate latest --spec notes.json --open
```

| Shape | Its fields |
|---|---|
| `rectangle` | `rect`, `radius`, `fill` |
| `ellipse` | `rect`, `fill` |
| `line` | `from`, `to` |
| `arrow` | `from`, `to`, `arrow`: `standard`, `double`, `slim` or `fancy` |
| `freehand` | `points`, a list of `x` and `y` |
| `text` | `at`, `text`, `background` |
| `highlight` | `rect` |
| `counter` | `at`, `number` |
| `redact` | `rect`, `mode`: `pixelate`, `blur`, `black_out` or `secure_blur` |
| `spotlight` | `rect`, `dim` from 0 to 1; darkens everything else |
| `image` | `at`, `path`, `scale`; pastes another image |

The shapes from `rectangle` to `counter` also take `color`, `stroke_width`, `font_size` and `opacity` (0 to 255), as far as they apply. `bugle annotate --schema` prints an example with every shape. The exact rules and limits are in the [agent reference](../AGENTS.md#annotation-document).

> For passwords and other secrets use `black_out`. It paints solid black over the area, so nothing of the original is left in the new image. The original capture stays as it was.

See [Annotate a capture](annotate.md) for the editor in the app.

## Edit a recording

```bash
bugle edit --start 2.5 --end -1                       # trim both ends
bugle edit --cut 3..5 --cut 1:02..1:10                # remove two parts
bugle edit -s 0:05 -e 0:12 -p 720p -o ~/Desktop/clip.mp4
bugle edit -p gif-small                               # a small GIF for a chat
bugle edit --zoom                                     # zoom in on each click
```

The result is a new file. Times are seconds (`12.5`) or minutes and seconds (`1:05`). A minus sign counts from the end.

| Option | What it does |
|---|---|
| `-s`, `--start TIME` | where the result begins |
| `-e`, `--end TIME` | where it ends |
| `--cut START..END` | removes a part; you can repeat it |
| `-p`, `--preset NAME` | the output, see below |
| `--fps N` | the frame rate |
| `--max-size PIXELS` | the long side of a GIF |
| `--zoom`, `--zoom=FACTOR` | zooms in on clicks, 2x or up to 4x |
| `--click-zoom TIME=FACTOR` | sets the zoom of one click; `1` leaves that click out; you can repeat it |
| `--smooth-cursor` | draws the pointer along a smooth path |
| `-o`, `--label`, `--open` | path, note, and opening the result |
| `--list-presets` | prints the presets |

| Preset | Result |
|---|---|
| `original` | same format as the source (default) |
| `lossless` | copies the video without loss; see the note |
| `high` | H.264 in the source size |
| `hevc` | HEVC in the source size |
| `1080p`, `720p`, `540p` | H.264, made smaller to fit |
| `gif` | a GIF with the frame rate and size from your config |
| `gif-small` | a GIF with 8 frames per second, at most 480 pixels on the long side |

> `lossless` can keep up to a few seconds from before a cut inside the file. Players hide them, but other tools can bring them back. Do not use it to remove something private. `original` re-encodes the video when needed, so nothing you cut off stays in the file.

`--zoom` and `--click-zoom` need a recording made with `--cursor-events` or `--hide-cursor`. `--smooth-cursor` needs one made with `--hide-cursor`. See [Edit a recording](video-editor.md) for the editor in the app.

## Describe, ask and transcribe

These commands use the AI providers in your config file. See [Text and AI](text-and-ai.md) for how to set one up, and for what is sent where.

```bash
bugle providers                                  # what is configured, and what it can do
bugle describe                                   # describe the latest capture
bugle describe -p "What does the error say?" --with-ocr
bugle ask "Give me three titles for a bug report about a slow login"
bugle transcribe                                 # print what is said in a recording
bugle subtitles latest -f vtt                    # write a subtitle file next to it
```

| Command | Options |
|---|---|
| `describe` | `-p`/`--prompt TEXT`, `--provider NAME`, `--with-ocr` |
| `ask` | `--provider NAME`, `--system TEXT` |
| `transcribe` | `--provider NAME`, `--language CODE` |
| `subtitles` | `-f`/`--format srt` or `vtt`, `--provider NAME`, `--language CODE`, `-o`/`--output FILE` |

For a recording, `describe` looks at up to four pictures spread over its length. `--with-ocr` also gives the model the text Bugle reads in an image. `transcribe` prints SRT subtitles.

## History

```bash
bugle history
bugle history -n 5
bugle delete 3f9a              # forget the capture, keep the file
bugle delete 3f9a --file       # also delete the file
bugle history prune --dry-run
bugle history prune
```

`bugle history` lists the newest 20 captures with their ids. It hides captures whose file is gone. `history prune` removes those entries for good and never touches a file. It keeps entries that are less than a minute old, that were uploaded, or whose disk is not connected. With `--dry-run` it only lists what it would remove.

> `bugle delete --file` deletes the file at once. It does not go to the Trash.

## Copy, open and pin

```bash
bugle copy                     # put the latest capture on the clipboard
bugle open                     # open it in its default app
bugle pin                      # keep it on top of all windows
bugle pin 3f9a --at 1200,80,600,300 --opacity 0.9
```

`bugle copy` copies an image as a picture and a recording as a file. `bugle pin` runs until you close the pin with Esc or a double-click. Add `&` to get the prompt back at once.

## Sync

```bash
bugle sync                     # send the latest capture to your folder or bucket
bugle sync 3f9a
```

This works even when automatic sync is off, but it needs a destination. See [Sync your captures](sync.md).

## Config file

```bash
bugle config path              # where the file is
bugle config init              # write one with the defaults, unless there is one
bugle config show              # print the settings in use
```

`config show` prints tokens and keys as `***`. Add `--reveal` to see them.

To use another file, add `--config FILE` to any command or set `BUGLE_CONFIG`. The file must exist. Only `config init` and `config path` accept one that does not. See [Config file](config.md) for all settings.

## Serve agents

```bash
bugle mcp                      # for MCP clients, which start it themselves
BUGLE_TOKEN='a long secret' bugle serve
bugle serve --bind 127.0.0.1:4849
```

`bugle serve` runs an HTTP API until you press Ctrl-C. It uses the token from `BUGLE_TOKEN`, from `--token`, or from `[api] token` in the config file. Other users of the Mac can read command lines, so `--token` is the worst place for a secret. Without a token `bugle serve` starts, but warns you that any program on this Mac can use it.

See [Connect an agent](agents.md).

## Use it in scripts

Add `--json` to get JSON instead of text:

```bash
bugle capture screen --json
```

The new capture is in `media`, with its `id` and `path`. This script captures the screen and prints the file name, using the Python that comes with Apple's command line tools:

```bash
bugle capture screen --json | python3 -c 'import sys, json; print(json.load(sys.stdin)["media"]["path"])'
```

`copy`, `open`, `pin` and `config` ignore `--json`. An answer of an AI provider that was cut off has `"truncated": true`. `permissions` always prints JSON.

Results go to standard output. Warnings and progress go to standard error. `-v` adds details there.

| Exit code | Meaning |
|---|---|
| 0 | it worked |
| 1 | it failed; the reason is on standard error |
| 2 | the command line was wrong, such as an unknown option |

`bugle delete` also exits with 1 when no capture has the id, and `bugle select` when you cancel. With `--json`, a cancelled `bugle select` prints `null` and exits with 0.
