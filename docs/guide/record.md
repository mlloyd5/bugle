# Record your screen

Bugle records an area, a window or the screen as a video or as a GIF. This page explains how to start and stop, how to record sound, and what happens to a recording if something goes wrong.

macOS must allow Bugle to record the screen first. [First steps](first-steps.md) shows how.

## Start a recording

| Menu item | What it records | Shortcut |
|---|---|---|
| **Record Video** | An area you drag, as an MP4 video | ⌘⇧5 |
| **Record GIF** | An area you drag, as a GIF | none |
| **Record Window** | A window you click, as an MP4 video | none |

1. Choose one of these from the Bugle menu.
2. Drag over the area, or click the window. Press Space to switch between the two. Press Esc to cancel.
3. The recording starts at once. There is no countdown.

A recorded window can move while you record. Bugle follows it.

To record the whole screen, choose **Record Video** and drag from one corner of the screen to the opposite corner. A recording covers one display, not several.

You can set shortcuts for the other two in **Settings…** under **Shortcuts**.

## The timer and how to stop

While Bugle records, the menu bar shows a dot and the time, for example `● 0:42`. To stop, do one of these:

- Press ⌘⇧5. This stops any recording, also a GIF or a window.
- Click the timer and choose **Stop Recording**.

The menu bar shows **Saving…** for a moment. Then a panel appears in the corner with the finished recording. Click **Edit** to trim it. [Edit a recording](video-editor.md) explains how. The other buttons are described under [The panel in the corner](capture.md#the-panel-in-the-corner).

You can choose the next recording while the menu bar shows **Saving…**. Bugle asks what to record as soon as the first one is saved. Only one recording can wait.

If the menu says **Recording in another Bugle process**, the recording was started from the command line or by an agent. Stop it there.

## Video or GIF

| | Video | GIF |
|---|---|---|
| File | `.mp4` (H.264) | `.gif` |
| Sound | Yes, if you turn it on | Never |
| Length | No limit set by Bugle | 10 minutes at most, often less |
| Size | Full size | Longest side 1200 pixels at most |
| Smoothness | Up to 60 frames per second | 12 frames per second |
| Good for | Almost everything | Short clips that play by themselves in a chat or a web page |

Bugle keeps a GIF in memory until you stop, and it stops by itself when that reaches 1 GB. With a large area this happens after about 15 to 30 seconds. A small area lasts longer. Bugle then says **Recording stopped early** and saves what it has.

> For anything longer than a few seconds, record a video. You can trim it afterwards and [export it as a GIF](video-editor.md#choose-a-format).

The size and speed of GIFs can be changed in the [config file](config.md).

## Record your voice

1. Open **Settings…** and choose **Recording**.
2. Turn on **Record the microphone**.
3. Start a video. The first time, macOS asks if Bugle may use the microphone. Allow it.

Bugle uses the microphone that is chosen in System Settings under **Sound**.

If macOS does not allow the microphone, Bugle still records the picture and says **Recording without microphone**. Turn Bugle on in System Settings under **Privacy & Security**, then **Microphone**, and record again.

## Record the Mac's own sound

Open **Settings…**, choose **Recording** and turn on **Record the Mac's own sound**. Videos then contain what you hear from your apps. Bugle's own sounds are left out.

This needs macOS 14 or later. On macOS 13 the setting is off and cannot be turned on. So far Bugle has been tested on macOS 26 only.

When you record both the microphone and the Mac's own sound, the file has two sound tracks. That is handy if you want to change them separately in a video app. Some players or web sites may play only one of the tracks. If a sound is missing there, ask for a single track in the [config file](config.md):

```toml
[recordings]
mix_audio = true
```

## Set the levels

When the Mac's own sound is recorded, you can check the sound while you record. Small bars next to the timer show how loud it is. Open the menu to see a line for each sound under **Stop Recording**. A `!` means it is too loud and may crackle.

**Audio Levels** in the menu changes how loud each sound is in the file:

| Item | What it does |
|---|---|
| **Microphone** | Makes your voice quieter or louder, from muted to 400%, or up to 800% with **Custom…** |
| **System Audio** | The same for the Mac's own sound |
| **Duck System Audio While Talking** | Turns the Mac's own sound down while you speak |
| **Ducking Amount** | How far it is turned down |

The levels work only when both sounds are turned on in the settings. A change applies to the next recording, not to the one that is running. Bugle remembers it.

## Clicks and the pointer

The pointer is always in a recording, unless you turn it off as shown below.

To show where you click, open **Settings…**, choose **Recording** and turn on **Highlight mouse clicks**. This works for videos, not for GIFs. When Bugle uses its own recorder, it needs macOS 15 or later. [Frames per second](#frames-per-second) lists when that is, for example when you record the Mac's own sound.

Bugle can also save a list of your pointer positions and clicks next to the recording. The [video editor](video-editor.md#zoom-in-on-clicks) uses it to zoom in where you click. Turn on **Save clicks for zooming later** in the same section before you record. The list is a small file that ends in `.events.json`. It never contains what you type.

The editor can also draw the pointer along a smoother path. For that, the pointer must be left out of the recording. This needs macOS 14 or later and a line in the [config file](config.md):

```toml
[recordings]
hide_cursor = true     # leaves the pointer out, so the editor can draw a smoother one
```

This saves the clicks too, so **Save clicks for zooming later** is then on and gray.

> With `hide_cursor`, the recorded video has no pointer in it. You get the pointer back when you export the recording from the video editor.

## Frames per second

**Video:** in the **Recording** settings offers 24, 30 and 60 frames per second. macOS has a recorder of its own, and Bugle uses that one for a plain recording. It picks its own speed, so this setting then has no effect.

The setting applies when Bugle uses its own recorder. That happens when you record the Mac's own sound, turn on **Save clicks for zooming later** or use `hide_cursor`. To use Bugle's recorder every time, on macOS 14 or later, add this to the [config file](config.md):

```toml
[recordings]
backend = "stream"
```

## If you quit while recording

Choose **Quit Bugle** and Bugle stops the recording, saves it and then quits. A long GIF can take a while to save. Wait until the icon is gone from the menu bar.

Bugle also tries to save when you log out or restart the Mac, but it has at most a minute for that and this has not been tested. Stop the recording yourself first.

## If Bugle or the Mac crashes

What is left depends on how the recording was made:

| Recording | After a crash |
|---|---|
| Video with Bugle's own recorder | The file in your save folder should play up to about the last ten seconds |
| Video with the macOS recorder, the default | Do not count on it |
| GIF | Lost, because it was only in memory |

A rescued video is not listed under **Recent Captures**. Choose **Open Save Folder** to find it. For long or important recordings, use `backend = "stream"` as shown above. This is how Bugle is built to work. It has not been tested with a real crash.

## If a recording stops by itself

A recording can end early, for example because the window was closed, the display was unplugged or a GIF reached its limit. Bugle saves the part it recorded.

For a GIF that reached its limit, and for videos made with Bugle's own recorder, it says **Recording stopped early** and gives the reason. The macOS recorder gives no reason, so you only see the usual panel with the recording.

A GIF of a window does not end when you close that window. Stop it yourself.
