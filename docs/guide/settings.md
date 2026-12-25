# Settings

The Settings window holds the options most people change: where captures go, file formats, sound, shortcuts, sync and permissions. This page describes each section and each row, and says when a change takes effect.

## Open Settings

Click the Bugle icon in the menu bar and choose **Settings…**. While the menu is open, ⌘, does the same. You can also open Bugle again from Finder or Spotlight while it runs.

The window has six sections along the top: **General**, **Captures**, **Recording**, **Shortcuts**, **Sync** and **Permissions**.

![The Settings window with the section Captures open](../../site/img/settings.png)

## When a change takes effect

There is no Save button. Bugle writes each change to its [config file](config.md) at once.

- New shortcuts work immediately.
- Everything else applies from the next capture on, if Bugle is idle. During a capture or a save, Bugle waits until it is done.
- During a recording, the window says **Saved. The change takes effect when the recording ends.**
- While the Agent API runs, the window says that the API runs with the earlier settings. Stop the API, or click **Relaunch Bugle**.
- An editor window that is already open keeps the settings it started with.

If Bugle cannot write a change, the row says **Not saved** and gives the reason.

If the config file has a mistake, Bugle keeps the settings it has and shows a notice with the line. The window cannot save a change until you correct the file. See [Mistakes in the file](config.md#mistakes-in-the-file).

If the sync part of the file cannot work, for example because it names both a folder and a bucket, Bugle shows a notice when it starts or reads the file again. The section **Sync** shows the reason too.

## General

| Row | What it does | At first |
|---|---|---|
| **Save to:** | The folder for new captures. Click **Choose…** to pick another. Files you already have stay where they are. | `Bugle` in your Pictures folder |
| **Copy it to the clipboard** | Copies each new screenshot, scrolling capture and annotated copy, ready to paste. Recordings are not copied. | off |
| **Play a sound** | Plays a short sound after a screenshot, and when you stop a recording. | off |
| **Show a panel with actions for it** | Shows a small panel after each capture, with buttons such as **Copy** and **Annotate**. If this is off, a short notice appears instead. | on |
| **Panel position:** | The corner for that panel: **Bottom Right**, **Bottom Left**, **Top Right** or **Top Left**. Grey while the panel is off. | **Bottom Right** |
| **Open Bugle when you log in** | Starts Bugle with your Mac. | off |
| **Edit Config File…** | Opens the file that holds these settings and many more. Bugle creates it if it is not there yet. | |
| **Show Log** | Shows Bugle's log file. Look there for the reason when something fails. | |

**Open Bugle when you log in** can show a message:

- **Quit Bugle, move it to your Applications folder and open it from there.** Bugle runs from the disk image or from a temporary place, so macOS could not find it at the next login.
- **Allow Bugle in System Settings → General → Login Items.** macOS has the entry switched off. Switch it on there.

## Captures

These rows apply to screenshots.

| Row | What it does | At first |
|---|---|---|
| **Format:** | The type of file: **PNG**, **JPEG**, **WebP** or **TIFF**. PNG keeps every pixel. JPEG files are smaller and lose some detail. | **PNG** |
| **JPEG quality:** | From 1 to 100. Higher means better pictures and larger files. Grey for the other formats. | 90 |
| **Include the window's shadow** | Keeps the soft shadow around a window when you capture one. | on |
| **Save at standard resolution** | Saves half the width and height in pixels on a Retina display, for smaller files. | off |

## Recording

![The section Recording with rows for sound, video and pointer](../../site/img/settings-recording.png)

| Row | What it does | At first |
|---|---|---|
| **Record the microphone** | Records your voice with a video. The first time, macOS asks for permission. | off |
| **Record the Mac's own sound** | Records what your Mac plays. Needs macOS 14 or later. | off |
| **Video:** | **24**, **30** or **60 frames per second**. More frames look smoother and make larger files. | **30 frames per second** |
| **Highlight mouse clicks** | Marks each click in the video. | off |
| **Save clicks for zooming later** | Saves your clicks and the path of the pointer in a small file next to each recording. The [video editor](video-editor.md#zoom-in-on-clicks) can then zoom in on them. On and grey if `hide_cursor` is on in the config file. | off |

GIFs have no sound, and none of the rows here changes their speed or size. For that, see [Recordings](config.md#recordings) in the config file.

> The choice next to **Video:** works only when Bugle uses its own recorder. That is the case when **Record the Mac's own sound** or **Save clicks for zooming later** is on. Otherwise the recorder of macOS makes the video and picks the speed itself. The row says so. To always use Bugle's recorder, on macOS 14 or later, set `backend = "stream"` in the [config file](config.md#recordings).

On macOS 14, Bugle's own recorder cannot highlight clicks. The row then says **Needs macOS 15** and names the setting that turns that recorder on.

If the config file has `backend = "system"`, the Mac's own sound is not recorded, even if the row is on. The row shows a warning.

If the window says **macOS does not let Bugle use the microphone. Allow it under Permissions.**, open the section [Permissions](#permissions).

To make your voice or the Mac's sound louder or quieter, use **Audio Levels** in the Bugle menu. See [Record your screen](record.md).

## Shortcuts

These shortcuts work in every app.

![The section Shortcuts as it is at first, with a warning below each shortcut that macOS uses too](../../site/img/shortcuts.png)

| Row | At first |
|---|---|
| **Capture Area** | ⌘⇧4 |
| **Capture Window** | none |
| **Capture Screen** | ⌘⇧3 |
| **Scrolling Capture** | none |
| **Record Video** | ⌘⇧5 |
| **Record GIF** | none |
| **Record Window** | none |
| **Stop Recording** | none |
| **Annotate Latest** | none |
| **OCR Latest** | ⌘⇧2 |
| **Pin Latest** | none |

### Change a shortcut

1. Click the shortcut. It shows **Type shortcut…**.
2. Press the new keys, for example ⌃⌥W.

Press Esc to keep the old one. To remove a shortcut, click it and press Delete, or click the × next to it. The row then shows **None**.

A shortcut needs ⌘, ⌥ or ⌃ together with a key. Function keys such as F6 also work alone.

While you type a shortcut, Bugle's own shortcuts are off, so you can press one that is already in use. A combination that macOS itself uses does not reach Bugle until you turn it off in System Settings.

A few more commands, such as **Edit Latest Recording** and **Sync Latest**, can have a shortcut too. Set those in the config file: see [Hotkeys](config.md#hotkeys).

### When a shortcut has a warning

| Message | What it means |
|---|---|
| **macOS uses this shortcut too.** | macOS has its own screenshot command on these keys. |
| **Also set for** another command. **Only one of them works.** | Two Bugle commands have the same keys. Change one. |
| **macOS did not accept this shortcut: another app may hold it.** | Choose other keys, or quit the other app. |

If macOS uses the same keys, two buttons appear below the list. You need only one of them:

- **Open Keyboard Settings…** opens System Settings. Choose **Screenshots** in the list of keyboard shortcuts and turn off the ones that clash. If you do not see the list, click **Keyboard Shortcuts…** first.
- **Use ⌃⌥ Instead** gives Bugle other keys and leaves macOS as it is. If only one shortcut clashes, the button names the new keys, for example **Use ⌃⌥4 Instead**.

## Sync

| Row | What it does | At first |
|---|---|---|
| **Sync new captures automatically** | Sends each new capture to your folder or bucket right after it is saved. | off |
| **Folder:** | The folder that receives the captures. **Choose…** picks one, **Clear** forgets it. | **None** |
| **New captures:** | **Copy to the folder** keeps the original as well. **Move to the folder** does not. Grey without a folder. | **Copy to the folder** |

If sync is on but has no place to go, the window says **Choose a folder to start syncing.** If the config file sets both a folder and a bucket, the window says so, and nothing is synced until you remove one.

If a storage bucket is set in the config file, the row **Folder:** says **Set in the config file** and names the bucket.

[Sync your captures](sync.md) explains folders, buckets and links.

## Permissions

macOS decides what an app may see and hear. This section shows what it allows Bugle to do.

| Row | Needed for |
|---|---|
| **Screen Recording:** | every capture and every recording |
| **Accessibility:** | scrolling captures only |
| **Microphone:** | recording your voice only |

Each row says **Allowed** or **Not allowed**. **Microphone:** can also say **Not asked yet**. Click **Allow…** and switch Bugle on in System Settings. For the microphone, macOS asks you directly the first time. If you refused it then, click **Open Settings…** and switch it on there.

macOS applies a change to **Screen Recording:** only after Bugle restarts. The row then says **Allowed once Bugle relaunches**. Click **Relaunch Bugle**.

Bugle does not relaunch during a capture, a recording, a save or an export, or while an editor has unsaved changes. In the video editor, those are changes you have not exported. The window says what to finish first.

If a permission is on in System Settings and Bugle still says **Not allowed**, see [Troubleshooting](troubleshooting.md).

## More settings in the config file

The window shows only part of the settings. File names, GIF size, text recognition languages, AI providers, storage buckets and the Agent API are in the config file. Click **Edit Config File…** in **General**, and see [Config file](config.md) for the full list.
