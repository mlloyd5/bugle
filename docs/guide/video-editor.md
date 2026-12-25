# Edit a recording

The video editor removes the start, the end or parts in between from a recording. It can also zoom in on your clicks, and it exports a video or a GIF. It always writes a new file, so the original stays as it was.

## Open the editor

After a recording, click **Edit** in the panel in the corner. Later, choose **Edit Latest Recording** from the Bugle menu. It opens the newest video or GIF.

Only one recording can be open at a time. If the editor is already open, Bugle brings that window to the front. Close it first to edit another one.

The top of the window shows the picture. Below it is the timeline, and the buttons are at the bottom. If the recording has sound, the timeline shows how loud it is, so you can find pauses.

![The video editor with a trimmed recording: the kept part is blue, a cut in the middle is struck out, and small marks show the clicks](../../site/img/video.png)

Click the play button or press Space to play. The preview has no sound. The sound is still in the exported video.

## Trim the start and the end

The colored part of the timeline is what you keep. It has a tab at each end.

1. Drag the left tab to where the clip should start.
2. Drag the right tab to where it should end.

You can also move the playhead, which is the upright line, and click **Set In** or **Set Out**. Click or drag in the timeline to move it. The arrow keys move it by one frame.

The text next to the play button shows the current time, the full length and the length of your clip.

## Cut out a part in the middle

1. Move the playhead to where the unwanted part begins.
2. Click **Cut** or press C. The button changes to **End Cut**.
3. Move the playhead to where the part ends.
4. Click **End Cut** or press C again.

The part is now crossed out in the timeline, and playback jumps over it. You can make as many cuts as you like.

To bring a part back, move the playhead into it and click **Restore** or press Delete. To give up a cut you have only started, press Esc.

There is no undo in this window. Use **Restore**, or drag the tabs back.

## Zoom in on clicks

The editor can zoom in on the place you click and move out again. For this it needs a list of your clicks, which Bugle saves only if you ask for it before you record. Turn on **Save clicks for zooming later** in **Settings… → Recording**. [Clicks and the pointer](record.md#clicks-and-the-pointer) says more. Without the list, the **Zoom** and **Click** menus are gray. They are also gray if you changed the size of a window while you recorded it.

Choose **1.5×**, **2×**, **2.5×** or **3×** in the **Zoom** menu. It applies to every click. The picture zooms in just before the click, stays there for a second and a half, and zooms out again. If the next click comes soon, the view moves over to it.

Each click has a small diamond under the timeline. A filled diamond zooms, an empty one does not. To treat one click differently:

1. Click its diamond. The **Click** menu is gray when the playhead is not near a click.
2. Choose a value in the **Click** menu. **Off** leaves this click out. **Default** follows the **Zoom** menu again.

You can also leave **Zoom** at **Off** and set a value for a few clicks only.

## Smooth pointer

**Smooth pointer** redraws the pointer along a calmer path, without small shakes. It works only with recordings made with `hide_cursor = true` in the [config file](record.md#clicks-and-the-pointer), because the original pointer must not be in the picture. For those recordings it is on when you open the editor.

If you turn off both **Smooth pointer** and every zoom, such a recording is exported without a pointer.

## Choose a format

The menu to the left of **Export** sets what kind of file you get.

| Choice | Result |
|---|---|
| **Original** | The same kind of file as the recording. The usual choice |
| **Lossless (copy)** | Copies the video as it is. Fast, no loss of quality. Not for GIFs |
| **H.264** | A video at full size that plays almost everywhere |
| **HEVC** | A video at full size, often in a smaller file. Older players may not open it |
| **1080p**, **720p**, **540p** | A video made smaller to fit that size. It is never made larger |
| **GIF** | A GIF with 12 frames per second and at most 1200 pixels on the long side. No sound |
| **GIF (small)** | A GIF with 8 frames per second and at most 480 pixels on the long side. No sound |

The size and speed of **GIF** come from the [config file](config.md). If the recording is a GIF, **GIF** keeps its own speed. You can also export it as a video.

**Lossless (copy)** cannot be used together with zoom or the smooth pointer. If you choose it, Bugle turns them off.

> Do not use **Lossless (copy)** to remove something private. A little of the video before a cut can stay hidden in the file, and others can get it out. All other choices really remove what you cut.

## Export

Click **Export** or press ⌘E. The button shows **Exporting…** and the window cannot be closed until it is done. Then the window closes and the panel shows the new file. It is in your save folder with your other captures.

If the export fails, Bugle says why. The window stays open with your cuts, so you can try again.

You cannot quit Bugle from its menu while an export runs.

## Keys

| Key | What it does |
|---|---|
| Space | Play or pause |
| ← and → | One frame back or forward |
| ↑ or Home | Go to the start of the clip |
| ↓ or End | Go to the end of the clip |
| I | Start the clip here |
| O | End the clip here |
| C | Start a cut, then end it |
| Delete | Restore the cut at the playhead |
| Esc | Pause, or give up the cut you started |
| ⌘E | Export |
| ⌘W | Close the window. Bugle asks first if you have changes that are not exported |

## What is not saved

Your cuts, zooms and choices exist only while the window is open.

If you close the window with changes you have not exported, Bugle asks **Export your changes?** Choose **Export**, **Cancel** to go on, or **Discard** to lose them. If you changed nothing, the window closes at once.

**Quit Bugle** does not work while there are such changes. Bugle tells you to export or close first. Logging out or restarting the Mac does not wait for you, and the changes are lost.

You cannot change the cuts, the zoom or the smooth pointer in an exported file. Start again from the original recording, which Bugle never changes.

The command line can make the same edits, and also work on video files that Bugle did not record. See [Command line](cli.md).
