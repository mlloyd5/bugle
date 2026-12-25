# First steps

This page takes you from the first launch to a screenshot that is annotated and shared. It takes about five minutes. If Bugle is not on your Mac yet, start with [Install Bugle](install.md).

## Allow Screen Recording

The first time you open Bugle, a window with the heading **Welcome to Bugle** appears. macOS does not let any app see the screen without your permission, so this comes first. Bugle needs it for screenshots as well as for recordings.

![The welcome window with a row each for Screen Recording, Accessibility, shortcuts and startup](../../site/img/welcome.png)

1. Next to **Screen Recording**, click **Allow…**. macOS shows its own question and System Settings opens.
2. In System Settings, turn on **Bugle** in the list **Screen & System Audio Recording**. Older versions of macOS call the list **Screen Recording**.
3. Go back to the welcome window and click **Relaunch Bugle**. macOS applies the change only after Bugle restarts.

Bugle opens again with the window **Bugle is ready**, which shows where to find it and the main shortcuts. Close it when you have read it; it does not come back. If the window still asks for **Screen Recording**, the permission is missing: repeat the steps.

The other permissions can wait:

- **Accessibility** is only for [scrolling captures](capture.md).
- **Microphone** is only for recording your voice.

## Find Bugle in the menu bar

Bugle has no icon in the Dock. It lives in the menu bar, at the top right of the screen. Click its icon to see everything it can do. Choose **Open at Login** there if you want Bugle to start every time you log in.

![The Bugle menu with its commands for capturing, recording and editing, and two recent captures](../../site/img/menu.png)

> A full menu bar can hide the icon. Open Bugle again from the Applications folder: it says that it is running and opens Settings. The keyboard shortcuts work without the icon.

## Sort out the shortcuts

macOS has screenshot shortcuts of its own on ⌘⇧3, ⌘⇧4 and ⌘⇧5, and Bugle starts with the same ones. Choose **Settings…** in the Bugle menu and click **Shortcuts**. If the shortcuts clash, you see a warning there and two buttons. The welcome window has the same ones.

- Click **Use ⌃⌥ Instead**. Bugle then uses ⌃⌥3, ⌃⌥4 and ⌃⌥5, and the macOS shortcuts stay as they are.
- Click **Open Keyboard Settings…** and turn the macOS ones off under **Screenshots**. Bugle then has ⌘⇧3, ⌘⇧4 and ⌘⇧5 for itself.

If only one shortcut clashes, the button names that key, for example **Use ⌃⌥4 Instead**.

## Take your first screenshot

1. Press ⌘⇧4 (⌃⌥4 if you clicked **Use ⌃⌥ Instead**), or choose **Capture Area** in the menu. The screen turns darker.
2. Drag over the part you want. The size shows next to the area.
3. Let go. Bugle saves the screenshot.

![An area being selected: the rest of the screen is darker, and a label below the area says 600 × 430](../../site/img/selection.png)

To capture a whole window, press Space before you drag and click the window. Press Esc to cancel.

[Take screenshots](capture.md) describes the other ways to capture.

## Use the panel in the corner

After each capture a small panel appears in the bottom right corner of the screen.

![The panel with a small picture of the screenshot, its file name and the buttons Copy, Annotate, Pin and Reveal](../../site/img/panel.png)

| Button | What it does |
|---|---|
| **Copy** | Puts the screenshot on the clipboard, ready to paste into a mail or a chat |
| **Annotate** | Opens the editor |
| **Pin** | Keeps the picture floating above all windows. Double-click it to close it |
| **Sync** | Sends it to your sync folder or bucket. Shown only when you have set up [sync](sync.md) and the file is not there yet |
| **Reveal** | Shows the file in Finder |

Click the small picture to open the file. The panel closes when you click a button, or by itself after 8 seconds, but not while the pointer is over it. The screenshot is saved in any case. If you missed the panel, use **Annotate Latest**, **Pin Latest** or **Recent Captures** in the menu.

## Annotate and share it

1. Click **Annotate** in the panel, or choose **Annotate Latest** in the menu.
2. Press A for the arrow tool and drag an arrow on the picture.
3. Press T for the text tool, click the picture, type a few words and press Return.
4. Press ⌘C to copy the annotated picture. Paste it where you want it with ⌘V.
5. Press ⌘S to save it. Bugle writes a new file, leaves the original as it was and closes the editor.

⌘Z undoes a step.

> To hide something private, press B for the redact tool and change the style from **Pixelate** to **Black out** before you drag. What is under **Pixelate** or **Blur** can sometimes be guessed.

[Annotate a capture](annotate.md) covers every tool.

## Find your files

Bugle saves everything in the folder **Bugle** inside your Pictures folder. A file is named after the date and time, for example `Bugle 2026-01-31 at 14.05.09.png`.

- **Open Save Folder** in the menu opens the save folder.
- **Recent Captures** in the menu lists the last five. Click one to open it.
- To use another folder, open **Settings… → General** and click **Choose…** next to **Save to:**.

## Shortcuts worth knowing

| Shortcut | What it does |
|---|---|
| ⌘⇧4 | Capture an area |
| ⌘⇧3 | Capture the whole main screen |
| ⌘⇧5 | Choose an area and record it as a video. Press it again to stop |
| ⌘⇧2 | Copy the text in the latest capture |
| Space | While you choose an area, switch to picking a window, and back |

If you clicked **Use ⌃⌥ Instead**, the first three may be on ⌃⌥4, ⌃⌥3 and ⌃⌥5. The Bugle menu shows the keys in use. You can change them, and give keys to other actions such as **Capture Window**, in **Settings… → Shortcuts**.

## Where to go next

- [Record your screen](record.md), with or without sound
- [Edit a recording](video-editor.md)
- [Copy text from a picture](text-and-ai.md)
- [Settings](settings.md)
- [Privacy](privacy.md): what Bugle stores and what it sends
- [Troubleshooting](troubleshooting.md), if something does not work
