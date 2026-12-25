# Install Bugle

Bugle is a free app for the Mac menu bar that takes screenshots and records the screen. This page covers downloading it, opening it the first time, updating it and removing it.

## What you need

- A Mac with macOS 13 or later. The download runs on Apple silicon and on Intel Macs.
- macOS 14 or later if you want to record the Mac's own sound.

Bugle has been tested by hand only on macOS 26 on Apple silicon. It is built for the older versions and for Intel, but expect a rough edge there, and please [report it](troubleshooting.md#report-a-bug).

## Download and install

1. Open the [latest release](https://github.com/mlloyd5/bugle/releases/latest) and download the file that ends in `.dmg`, for example `Bugle-0.1.0.dmg`.
2. Open the downloaded file. A window shows Bugle and a link to your Applications folder.
3. Drag **Bugle** onto **Applications**.
4. Eject the disk image.
5. Open Bugle from the Applications folder.

Do not run Bugle from inside the disk image. Bugle cannot turn on **Open at Login** there.

To check the download, get `SHA256SUMS.txt` from the same release page, put it next to the disk image and run this in Terminal:

```bash
cd ~/Downloads
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
```

It prints the file name and `OK`.

## Opening Bugle the first time

If the release notes say that the build is not notarized by Apple, macOS blocks Bugle until you approve it once:

1. Open Bugle. macOS says it could not verify it. Click **Done**, not **Move to Trash**.
2. Open **System Settings → Privacy & Security** and scroll down to **Security**.
3. Click **Open Anyway** next to the message about Bugle.
4. Confirm with **Open Anyway** and your password.

If macOS does not block Bugle, skip these steps.

Bugle then opens a welcome window that asks for the permission it needs. [First steps](first-steps.md) goes on from there.

## Install the bugle command

You need this only if you want to use Bugle from Terminal, from scripts or from an AI agent. The command is already inside the app, at `/Applications/Bugle.app/Contents/MacOS/bugle`. Make a link to it in a folder of your own:

```bash
mkdir -p ~/.local/bin
ln -sf /Applications/Bugle.app/Contents/MacOS/bugle ~/.local/bin/bugle
```

If Terminal then says `command not found: bugle`, add the folder to your `PATH` and open a new Terminal window:

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
```

Check that it works:

```bash
bugle --version
```

The link points into the app, so updating the app updates the command too.

> When you run `bugle` in Terminal, macOS uses the permissions of Terminal, not those of Bugle. `bugle permissions` shows what is allowed.

See [Command line](cli.md) for the commands and [Connect an agent](agents.md) for AI agents.

## Update Bugle

Bugle never looks for updates by itself. Choose **Check for Updates…** in its menu to open the release page in your browser. **About Bugle** shows the version you have.

To update:

1. Download the new disk image.
2. Choose **Quit Bugle** in the menu.
3. Drag the new **Bugle** onto **Applications** and let Finder replace the old one.
4. Open Bugle.

Your settings, history and captures stay, because they are not stored inside the app.

What happens to the permissions depends on the build:

- **Not notarized:** macOS treats each version as a new app. It may block it again, as described in [Opening Bugle the first time](#opening-bugle-the-first-time). In **System Settings → Privacy & Security → Screen & System Audio Recording**, turn Bugle off and on again. Do the same under **Microphone** and **Accessibility** if you use them. Then relaunch Bugle.
- **Signed and notarized:** macOS asks once more when you move from a build that was not notarized. After that, updates keep the permissions.

If Bugle is switched on in the list but still has no access, see [macOS asks for permission again](troubleshooting.md#macos-asks-for-permission-again).

## Uninstall Bugle

1. In the Bugle menu, turn off **Open at Login** if it is on.
2. Choose **Quit Bugle**.
3. Take Bugle off the permission lists of macOS. Run this in Terminal while Bugle is still in the Applications folder, because macOS has to find the app for it:

   ```bash
   tccutil reset All io.github.mlloyd5.bugle
   ```

4. Drag **Bugle** from the Applications folder to the Trash.
5. Delete what is left, if you want to. In Finder, choose **Go → Go to Folder…** and enter the path.

| Path | What it is |
|---|---|
| `~/Library/Application Support/bugle` | The config file (`config.toml`), the history list and a few small helper files |
| `~/Library/Logs/Bugle` | The log files |
| `~/Pictures/Bugle` | Your screenshots and recordings. Keep this folder if you want to keep them |
| `~/.local/bin/bugle` | The link to the command, if you made one |

If you chose another save folder in Settings, your captures are there. If you moved the history with `history_path` in the config file, look there too. An export that was interrupted can leave a hidden item in the save folder; its name starts with `.bugle-`. Copies in a sync folder or an S3 bucket stay until you delete them.

> The config file can hold passwords for services, such as API keys, bucket keys and the Agent API token. Delete it if you give the Mac away.

## Build from source

Bugle is open source under the MIT license. [Developing Bugle](../DEVELOPING.md) explains how to build and test it.
