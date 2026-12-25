# Changelog

What changed in each version of Bugle, newest first. Versions follow [semantic versioning](https://semver.org).

## [0.1.0] - Unreleased

The first release.

### Capture

* Screenshots of an area, a window or a screen, from the menu bar, a shortcut or the terminal, as PNG, JPEG, WebP or TIFF.
* Scrolling capture: a long page becomes one picture.
* A panel after each capture with Copy, Annotate, Pin, Sync and Reveal, and a history of everything you took.
* Pins that keep a capture floating above other windows.
* Text recognition on your Mac with Apple Vision.

### Record

* Areas, windows and screens as MP4, MOV or GIF, with the microphone and the Mac's own sound.
* A live level meter, one mixed audio track or two separate ones, and system sound that gets quieter while you speak.
* Highlighted clicks, and a separate track of pointer and clicks for zooming later.

### Edit

* A markup editor with arrows, lines, boxes, ellipses, a pen, text, highlights, numbered steps, a spotlight, crop,
  backgrounds, and redaction by pixelate, blur, black out or secure blur. It saves a copy.
* A video editor that trims, removes several parts at once, zooms in on clicks, smooths the pointer and exports H.264,
  HEVC or GIF.

### Agents, scripts and AI

* The `bugle` command for all of this, with JSON output.
* An API for agents over MCP and HTTP. The API started from the menu always needs a token.
* Descriptions of captures and subtitles for recordings from a local server, a program of yours, OpenAI or Anthropic.

### Storage and setup

* Sync to a folder of yours or an S3-compatible bucket, with a place per kind of capture if you like.
* A Settings window for the common settings and a commented config file for all of them.
* A welcome window that helps with permissions and with shortcuts macOS uses too.
* A universal app for Apple silicon and Intel.

### Known limits

* Tested on macOS 26 on Apple silicon only. Older macOS versions, Intel Macs, Retina displays and a second display have
  not been tried on real hardware.
* Recording the Mac's own sound needs macOS 14. Highlighting clicks in such a recording needs macOS 15.
* A GIF recording stops at 10 minutes or 1 GiB of frames. At the default settings a full screen reaches that after
  about 25 seconds. Lower `gif_frame_rate` or `gif_max_size` for longer ones, or record a video and export it as a GIF.
* Capture Screen in the menu always takes the main display.
* Zooming in on clicks needs a recording made with **Save clicks for zooming later** on, in Settings > Recording. It is
  off by default.
* Logging out or restarting the Mac discards unsaved annotations and video edits.
* After a crash during a recording an empty file with its name can be left in the save folder.
* After a crash during a recording the file may still play, but it is not in the history.
* Labels cannot show emoji.
* Pixelate and blur are for looks. Use black out or secure blur to hide something for good.
* Requests to OpenAI and Anthropic, and uploads to a real S3 bucket with keys from the config file, have not been tested
  against the real services.
* macOS uses ⇧⌘3, ⇧⌘4 and ⇧⌘5 too. Turn those off in System Settings or give Bugle other keys.
