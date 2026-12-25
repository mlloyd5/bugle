# Take screenshots

Bugle takes pictures of an area, a window, a whole screen or a long page that scrolls. This page explains each kind, the panel that appears in the corner afterwards, and where the files go.

All of it starts from the Bugle icon in the menu bar. macOS must allow Bugle to record the screen first. [First steps](first-steps.md) shows how.

| Menu item | What you get | Shortcut |
|---|---|---|
| **Capture Area** | The part of the screen you drag over | ⌘⇧4 |
| **Capture Window** | One window, even if another covers it | none |
| **Capture Screen** | The whole main display | ⌘⇧3 |
| **Scrolling Capture** | A page that is longer than the screen | none |

You can change these shortcuts, and add the missing ones, in **Settings…** under **Shortcuts**. macOS uses ⌘⇧3, ⌘⇧4 and ⌘⇧5 for its own screenshots. [Settings](settings.md) explains what to do about that.

## Capture an area

1. Choose **Capture Area** or press ⌘⇧4. The screen gets darker and the pointer becomes a cross.
2. Drag over the part you want. A label shows its size.
3. Let go. Bugle takes the picture at once.

Press Esc to cancel. A click without a drag does nothing, so you can try again.

If you want a window instead, press Space before you start to drag. Press Space again to go back to dragging.

The selection works on every display, but the picture comes from one of them. Keep the area on a single display.

The size label counts in points. On a Retina display the saved picture has twice as many pixels each way, unless you turn on **Save at standard resolution** in the settings.

## Capture a window

1. Choose **Capture Window**.
2. Move the pointer over a window. Bugle colors it blue and shows its app, title and size.
3. Click. Bugle saves that window.

The picture shows the window alone, without anything that lies on top of it. It includes the window's shadow. To leave the shadow out, open **Settings…**, choose **Captures** and turn off **Include the window's shadow**.

To cancel, press Esc, right-click, or click where no window is blue. Press Space to drag an area instead. The picker also closes by itself after 30 seconds.

You can pick ordinary windows only. Menus, very small windows, floating panels and Bugle's own windows cannot be picked. Capture those as an area. An open menu is not part of its window's picture either.

## Capture the whole screen

Choose **Capture Screen** or press ⌘⇧3. Bugle saves the main display straight away.

With more than one display, use **Capture Area** and drag across the display you want. The command line can also capture a chosen display, or all of them in one picture. See [More from the command line](#more-from-the-command-line).

## Capture a page that scrolls

**Scrolling Capture** scrolls down for you and joins what it sees into one tall picture. It needs the Accessibility permission as well, because it has to scroll in another app. If that permission is missing, Bugle opens a window that helps you turn it on.

1. Scroll the page to where the picture should start.
2. Choose **Scrolling Capture**.
3. Drag over the part that scrolls. Leave out toolbars and sidebars that stay in place. You can also press Space and click a window. Nothing may cover that window.
4. Take your hand off the mouse and wait. Bugle scrolls and takes a picture after each step.

Bugle stops at the end of the page, or after 40 pictures. It also stops when it can no longer follow the page or the result gets extremely large. Then it scrolls back and saves what it has. There is no button to stop it earlier.

If the result is not right, try a smaller area that holds only the moving text. Pages that load slowly or play animations can confuse the join. The command line has options for slower pages, longer pages and sideways scrolling.

## The panel in the corner

After a capture, a small panel appears at the bottom right of the screen your pointer is on. It shows the picture and these buttons:

| Button | What it does |
|---|---|
| **Copy** | Puts the picture on the clipboard, ready to paste |
| **Annotate** | Opens the editor for arrows, text and redactions. See [Annotate a capture](annotate.md) |
| **Pin** | Keeps the picture floating on the screen |
| **Sync** | Sends the file to your own folder or bucket. See [Sync your captures](sync.md) |
| **Reveal** | Shows the file in Finder |

A recording has **Edit** in place of **Annotate** and **Pin**. **Sync** appears only when you have set up a place to sync to and the file is not there yet.

Click the picture to open the file in its usual app. Click **×** to close the panel. The panel also closes when you use a button, or by itself after eight seconds. It waits while the pointer is on it.

Up to four panels stack up. A fifth closes the oldest. Closing a panel never deletes the file.

To move the panel to another corner, open **Settings…**, choose **General** and change **Panel position:**. Turn off **Show a panel with actions for it** to get a short notice instead. The eight seconds can be changed in the [config file](config.md).

## Copy to the clipboard

Click **Copy** in the panel. A picture is copied as a picture, so you can paste it into a message or a document. A recording is copied as a file.

To copy every capture without a click, open **Settings…**, choose **General** and turn on **Copy it to the clipboard**. Bugle still saves the file.

## Pin a picture on the screen

A pinned picture floats above your other windows, so you can look at it while you work. Click **Pin** in the panel, or choose **Pin Latest** from the menu for the newest item.

- Drag the picture to move it.
- Scroll over it to make it larger or smaller.
- Double-click it to close it. You can also click it once and press Esc.

You can pin several pictures. They stay on every desktop until you close them or quit Bugle. The file stays where it was saved.

> Pinned pictures show up in your screenshots and recordings. Bugle's corner panels and notices do not.

## Files, names and formats

Bugle saves to the `Pictures/Bugle` folder in your home folder. A file is named after the time you took it, for example `Bugle 2026-12-24 at 14.30.05.png`. If the name is taken, Bugle adds a number. It does not replace the older file.

To use another folder, open **Settings…**, choose **General** and change **Save to:**.

To use another format, open **Settings…** and choose **Captures**:

| Format | Good for |
|---|---|
| PNG | Text and app windows. Nothing is lost. This is the default |
| JPEG | Photos and small files. You can set the quality from 1 to 100. It cannot store transparency, so turn off the window shadow, which would turn black |
| WebP | Web pages |
| TIFF | Apps that ask for it |

WebP and JPEG have a size limit. If a very long capture is too large for them, Bugle saves it as PNG.

You can also change the pattern of the file names and sort captures into subfolders. That is done in the [config file](config.md).

If Bugle cannot save a picture, for example because the disk is full, it puts the picture on the clipboard and tells you. Paste it somewhere to keep it.

## Find earlier captures

Open **Recent Captures** in the menu to see the last five items. Click one to open it. Choose **Open History Folder** to see the folder with all your files.

If you delete or move a file in Finder, it drops out of the list after a moment. Bugle does not delete old captures by itself.

## More from the command line

Some things are not in the menu. They work with the `bugle` command, which [Command line](cli.md) explains:

```bash
# Wait five seconds, then capture the screen
bugle capture screen --delay 5

# Click a window, then wait three seconds, so you can get it ready
bugle capture pick-window --delay 3

# All displays in one picture
bugle capture all

# One display; the first command lists their numbers
bugle displays
bugle capture screen --display 2

# The same area every time: left, top, width, height
bugle capture --rect 100,100,800,600

# Include the pointer, which is left out otherwise
bugle capture screen --cursor
```

The self-timer exists only here. The app has no command to repeat the last area, so use `--rect` for that. `bugle select` lets you drag an area and prints its numbers.
