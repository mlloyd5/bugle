# Privacy

Bugle works on your Mac and sends nothing anywhere until you set up a service that needs it. It has no account, no usage statistics, no crash reports and no advertising. This page lists what it stores, what can leave the Mac, and why it asks for each permission.

## What leaves your Mac

With the default settings, using the menu bar app sends nothing over the internet. Data leaves the Mac only in these cases:

| When | What is sent | Where |
|---|---|---|
| You set up an AI provider and use it | The picture, sound or text for that request | The provider you chose |
| You set up sync | The capture, and files that belong to it, such as subtitles | Your own folder or S3 bucket |
| You choose **Check for Updates…** | Bugle opens a web page in your browser and sends nothing itself | GitHub |
| You let an agent use Bugle | What the agent asks for | The agent, which may pass it on |

There is no Bugle server.

### AI providers

**OCR Latest** uses the text recognition built into macOS, and the picture stays on the Mac. It goes to an AI provider only if you name one as `engine` under `[ocr]` in the config file.

The other AI functions run only when you, a script or an agent asks for them with the `bugle` command, the Agent API or MCP:

| Function | What the provider gets |
|---|---|
| Describe | The picture, made smaller if it is large, or up to four frames of a recording, and your question. The recognized text too, if you ask for it |
| OCR with a provider | The picture, made smaller if it is very large |
| Transcribe and subtitles | The sound of the recording |
| Ask | Your text |

The default providers are servers on your own Mac. Bugle also knows the addresses of OpenAI and Anthropic. It uses them only when a request or the config file names one, and only with an API key that you supply. A provider can also be a program on your Mac that you name in the config file. Bugle then hands the data to that program. What a provider does with the data is up to that provider. [Text and AI](text-and-ai.md) shows how to choose one.

### Sync

Sync is off, and it has no destination until you choose one. With a folder, Bugle copies or moves files on your Mac. If a cloud service watches that folder, that service uploads them. With a bucket, Bugle uploads them itself. The settings of the bucket decide who can open the link. See [Sync your captures](sync.md).

## What Bugle stores

| Where | What |
|---|---|
| `~/Pictures/Bugle`, or the folder you chose | Screenshots, recordings and files that belong to them |
| `~/Library/Application Support/bugle/config.toml` | Your settings. API keys, bucket keys and the Agent API token are in it as plain text if you use them |
| `~/Library/Application Support/bugle/history.jsonl` | The list of captures |
| Next to the history file | Small helper files: a lock, a marker that the welcome window was shown, and the time, process and file name of a recording while it runs |
| `~/Library/Logs/Bugle` | Two log files of about 1 MB each at most |

The **history** has one line for each capture: the file's path, the time, the size, what was captured and, after an upload, its link. For a window, that includes the name of the app and the title of the window. It holds no pictures and no recognized text.

The **log** has actions, file names and errors. It has no tokens and no keys. Only your user account can read it.

If you turn on **Save clicks for zooming later** in the **Recording** settings, or `hide_cursor` in the config file, Bugle also writes the pointer's positions and clicks to a file next to each recording. It never records what you type on the keyboard. Both are off by default.

> When Bugle creates the config file, only your user account can read it. If you made the file yourself, run `chmod 600` on it.

### Delete your data

When you delete a capture in Finder, it disappears from **Recent Captures**, unless it was uploaded to a bucket. To delete a capture and its file with the command, use `bugle delete ID --file`. This deletes the file at once, without the Trash. Copies you synced stay where they are.

Either way, the capture's line stays in the history file for a while. Bugle cleans the file up when enough removed lines have gathered, and `bugle history prune` marks the lines of files you deleted in Finder as removed. To erase the history at once, quit Bugle and delete `history.jsonl`. Your captures stay.

[Uninstall Bugle](install.md#uninstall-bugle) lists every file and folder.

## Permissions

Bugle asks macOS for a permission only when you click a button, start something that needs it or turn on notifications.

| Permission | Why | When it is needed |
|---|---|---|
| Screen Recording | To take screenshots and record the screen | Always |
| Accessibility | To scroll the page for you | Only for scrolling captures |
| Microphone | To record your voice with the screen | Only if you turn on **Record the microphone** |
| Notifications | To show notices in Notification Center | Only if you set `system_notifications = true` in the config file |

Bugle reads the screen only for a capture or recording that you, a script or an agent starts. It also reads the list of open windows, so that you can pick one and to see whether macOS allows it to capture.

**Settings… → Permissions** shows what is allowed. You can take a permission back in **System Settings → Privacy & Security** at any time.

## Agents and the Agent API

The Agent API lets other programs use Bugle. It is off until you start it. Whoever can use it can see your screen, record it, read and delete your captures, read other pictures, sound and video files you can open, and write files as you. Give the token only to programs you trust.

- By default it listens on `127.0.0.1`, which other computers cannot reach. Bugle refuses to listen on any other address without a token.
- When you start it from the menu, every request must have a token. Bugle creates one the first time and saves it in the config file.
- Web pages in your browser cannot use it unless you turn on `cors` under `[api]` in the config file. They then need the token too.
- `bugle serve` in Terminal can run without a token. It then prints a warning, because every program on the Mac can use it.
- `bugle mcp` opens no port. Only the program that starts it can use it, and it needs no token.

An agent that runs on a cloud model sends what it gets from Bugle to that model. See [Connect an agent](agents.md).

## Check it yourself

Bugle is open source. The code that uses the network is in two files: [providers.rs](../../crates/bugle-ai/src/providers.rs) for AI and [sync.rs](../../crates/bugle-engine/src/sync.rs) for sync. The Agent API, which receives requests, is in [http.rs](../../crates/bugle-api/src/http.rs).

If you find a way around any of this, please report it as described in [Security](../../SECURITY.md).
