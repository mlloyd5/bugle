# Troubleshooting

Find what you see in the headings below. If nothing here helps, look in [the log file](#look-in-the-log-file) and [report a bug](#report-a-bug).

## macOS blocks Bugle

macOS says it could not verify Bugle, or offers to move it to the Trash. This happens with builds that are not notarized by Apple.

1. Click **Done**, not **Move to Trash**.
2. Open **System Settings → Privacy & Security** and scroll down to **Security**.
3. Click **Open Anyway**, then confirm with **Open Anyway** and your password.

You do this once for each version you install. [Install Bugle](install.md#opening-bugle-the-first-time) has the details.

## There is no icon in the menu bar

Bugle has no Dock icon and no main window, so it is easy to think that it is not running.

- Open Bugle again from the Applications folder. If it was already running, it says **Bugle is already running** and opens Settings.
- A full menu bar hides icons, most often on MacBooks with a notch. Quit another menu bar app, or make the front app's menus shorter by switching to another app.
- The shortcuts work while the icon is hidden. See [First steps](first-steps.md#shortcuts-worth-knowing).

## Captures are empty or do not start

Bugle needs the Screen Recording permission. When it is missing, a capture opens a window with the heading **Bugle needs your permission** instead.

1. Click **Allow…** next to **Screen Recording**.
2. Turn on **Bugle** in System Settings.
3. Click **Relaunch Bugle**. Without a relaunch the change has no effect.

**Settings… → Permissions** shows the state of all three permissions at any time.

If you use the `bugle` command, macOS looks at the permissions of the app you run it from, such as Terminal. Allow that app under **Screen & System Audio Recording** and restart it. `bugle permissions` shows what the command is allowed to do.

## macOS asks for permission again

You updated Bugle, and it is switched on in System Settings but still has no access. macOS treats each build that is not notarized as a new app, so the old switch belongs to the old version.

1. Open **System Settings → Privacy & Security → Screen & System Audio Recording**.
2. Turn Bugle off and on again. Do the same under **Microphone** and **Accessibility** if you use them.
3. Choose **Quit Bugle** in the menu and open it again.

If that does not help, remove the old entries in Terminal. Then open Bugle and allow it again:

```bash
tccutil reset ScreenCapture io.github.mlloyd5.bugle
tccutil reset Accessibility io.github.mlloyd5.bugle
tccutil reset Microphone io.github.mlloyd5.bugle
```

## A shortcut does nothing or opens the macOS tool

Open **Settings… → Shortcuts**. A warning under a shortcut tells you what is wrong.

| Warning | What to do |
|---|---|
| **macOS uses this shortcut too.** | Click **Use ⌃⌥ Instead**, or click **Open Keyboard Settings…** and turn the macOS shortcut off under **Screenshots** |
| **macOS did not accept this shortcut: another app may hold it.** | Choose other keys, or change them in the other app |
| **Also set for …** | Two actions have the same keys. Only one of them works, so change one |

Three more causes:

- The action has no shortcut yet. Only **Capture Area**, **Capture Screen**, **Record Video** and **OCR Latest** have one at the start.
- You are choosing an area or a window at that moment. Press Esc first.
- Bugle says **Still finishing the last action**. Wait a moment and try again.

## A recording has no sound

Bugle records no sound until you ask for it. Open **Settings… → Recording** and turn on **Record the microphone**, **Record the Mac's own sound**, or both. The change counts from the next recording.

- **The microphone is missing.** Bugle says **Recording without microphone** when macOS does not allow it. Allow Bugle under **Settings… → Permissions**.
- **The Mac's own sound is missing.** This needs macOS 14 or later. It also does not work with `backend = "system"` under `[recordings]` in the config file. In both cases the checkbox is gray.
- **One of two sounds is missing.** The microphone and the Mac's sound are saved as two separate tracks, and some players play only the first one. Set `mix_audio = true` under `[recordings]` in the [config file](config.md) to get one track.
- **A level is set to zero.** Look at **Audio Levels** in the menu. The levels count only when you record both sounds.
- **It is a GIF.** GIFs never have sound. Use **Record Video**.

## A recording stopped by itself

The notice **Recording stopped early** gives the reason. A GIF stops when it needs too much memory. With a large area that happens after about 15 to 30 seconds. Every GIF stops after 10 minutes. What was recorded until then is saved. For anything longer than a few seconds, use **Record Video**.

## A scrolling capture stops early or looks wrong

**Scrolling Capture** needs the Accessibility permission as well as Screen Recording, because Bugle scrolls the page for you. Allow it under **Settings… → Permissions**.

- Keep the pointer still while it runs. Bugle scrolls at the center of the area, so the center must be over the part that moves.
- Choose only the part that scrolls. Leave out toolbars, sidebars and headers that stay in place.
- The area must be on one display, and no other window may cover it.
- It stops when the page no longer moves, and after 40 steps at the latest. For a longer page, use `bugle scroll` with a higher limit. See [Command line](cli.md).
- Pages that load more content as you scroll, or that have moving parts, can confuse it. Scroll through the page once by hand first.

## No text is found, or an AI request fails

**OCR Latest** reads text on your Mac and needs no internet. **No text found** means what it says: try a larger or sharper capture.

Everything else on this list concerns AI providers, which you set up yourself. See [Text and AI](text-and-ai.md).

| Message | What to do |
|---|---|
| `request failed (is the server running?)` | Bugle cannot reach the provider. By default it looks for a model server on your own Mac. Start that server, or choose another provider |
| `provider '…' is not ready: missing an API key` | Put the key in the config file as `api_key`. An app opened from Finder does not see variables from your shell |
| `HTTP 401` | The provider did not accept the key |
| `unknown provider '…'` | The name is not in the config. `bugle providers` lists the names |
| `the reply hit max_tokens before any text was written …` | Raise `max_tokens` for that provider in the config |
| `cannot find the program '…'` | Give the full path of the program in `command` |

## A capture did not sync

The notice says **(sync failed)** after the file name. The capture is safe: the file is still on your Mac.

1. For a folder, check that its disk is connected and that you can save files there. For a bucket, check the internet connection.
2. Click **Sync** in the panel, or choose **Sync Latest** in the menu, to try again.
3. If it fails again, Bugle shows the reason. It is also in the [log file](#look-in-the-log-file).

If **Sync Latest** is gray, Bugle has no destination it can use. Open **Settings… → Sync** and choose a folder. If you see a warning there that the file sets both `folder` and `s3`, which Bugle also says when it starts, the config file has two destinations: remove one. [Sync your captures](sync.md) explains both.

## An agent cannot connect

- **The connection is refused.** The Agent API runs only after you choose **Start Agent API** in the menu, and it stops when you quit Bugle.
- **`401 missing or invalid token`.** Choose **Copy Agent API Token** in the menu and give the token to the agent. It goes in the header `Authorization: Bearer <token>`.
- **Bugle says "Could not start the Agent API".** Another program may use port 4848, for example a `bugle serve` you started earlier. Stop it, or set another address with `bind` under `[api]` in the config.
- **The agent uses `bugle mcp` and gets no pictures.** The permissions are those of the app that started the command. Allow that app under **Screen & System Audio Recording**.

[Connect an agent](agents.md) has the full setup.

## Bugle does not quit

Something would be lost. Bugle brings the window forward and says what to do:

- **An editor has annotations you have not saved.** Save them or close the window. See [Annotate a capture](annotate.md).
- **The video editor has changes you have not exported.** Click **Export**, or close the window and choose **Discard**.
- **An export is running.** Wait until it is done.

If a recording is still being saved, Bugle quits by itself afterwards.

## Bugle can't read its config file

The config file has a mistake, and the message names the line. You see it when Bugle starts. Click one of these:

- **Open Config File** to correct it. Save the file and open Bugle again.
- **Use Defaults This Time** to start without your settings. The file stays as it is.
- **Quit**.

If you make the mistake while Bugle runs, it keeps the settings it has and tells you the line. Correct the file and save it; Bugle reads it again by itself.

A message about an **unknown key** means that a name is misspelled or in the wrong section. Bugle ignores that line. [Config file](config.md) lists the names.

To start over, quit Bugle, move `~/Library/Application Support/bugle/config.toml` to the Desktop and open Bugle again. It then uses the default settings.

## A changed setting has no effect

Bugle reads most changes within a few seconds. It holds them back while it records, saves or captures, and while the Agent API runs. Settings then shows a message that says what it is waiting for. Stop the Agent API, or click **Relaunch Bugle**.

## Look in the log file

Open **Settings… → General** and click **Show Log**. Finder shows the file `~/Library/Logs/Bugle/bugle.log`. When it reaches about 1 MB, Bugle renames it to `bugle.previous.log` and starts a new one.

The log lists what Bugle did, with file names and errors. It never contains tokens or API keys.

The `bugle` command does not write to this file. It prints its messages in Terminal, and `--verbose` prints more.

## Report a bug

Open an issue at [github.com/mlloyd5/bugle/issues](https://github.com/mlloyd5/bugle/issues). Please include:

- the version of Bugle, from **About Bugle** in the menu or `bugle --version`
- the version of macOS, and whether the Mac has Apple silicon or an Intel processor
- what you did, what you expected and what happened
- the lines of the log from that moment

> Issues are public. Read the log lines before you paste them: file names can say more than you want. If you add settings, use `bugle config show`, which hides tokens and keys, and never the file itself.

Report a security problem privately instead, as described in [Security](../../SECURITY.md).
