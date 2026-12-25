# Connect an agent

Bugle can be the eyes of an AI agent: the agent takes a screenshot, reads the text in it, marks something up, or records the screen while it works. It connects through MCP, which most AI apps support, or through an HTTP API on your Mac.

## Choose a way to connect

| | MCP | HTTP API |
|---|---|---|
| Good for | Claude Code, Claude Desktop and other MCP clients | scripts and your own programs |
| Who starts it | the client, when it needs Bugle | you, from Bugle's menu or with `bugle serve` |
| Protection | only the client that started it can use it | a secret token |
| Permissions belong to | the app that runs the client | Bugle, when you start it from the menu |

Both offer the same tools. Bugle's MCP server talks over standard input and output, so you cannot give an MCP client the address of the HTTP API.

The examples below use the command inside the app, `/Applications/Bugle.app/Contents/MacOS/bugle`. Change the path if you keep Bugle somewhere else.

## Claude Code

Run this in a terminal:

```bash
claude mcp add --scope user bugle -- /Applications/Bugle.app/Contents/MacOS/bugle mcp
```

`--scope user` makes Bugle available in all your projects. Leave it out to add Bugle to the current project only.

Start Claude Code and ask: "Take a screenshot of the front window and tell me what you see."

To use a separate config file, for example one with its own save folder:

```bash
claude mcp add bugle -e BUGLE_CONFIG=/path/to/agent.toml -- /Applications/Bugle.app/Contents/MacOS/bugle mcp
```

The file must exist, or Bugle stops with an error.

## Claude Desktop

1. Open `~/Library/Application Support/Claude/claude_desktop_config.json` in a text editor. Create the file if it is not there.
2. Add Bugle:

   ```json
   {
     "mcpServers": {
       "bugle": {
         "command": "/Applications/Bugle.app/Contents/MacOS/bugle",
         "args": ["mcp"]
       }
     }
   }
   ```

   If the file already has `mcpServers`, add only the `bugle` part to it.
3. Quit Claude and open it again.

## Another MCP client

Every client asks for the same two things:

- Command: `/Applications/Bugle.app/Contents/MacOS/bugle`
- Arguments: `mcp`

Choose the type "stdio" or "local" if the client asks. You do not run `bugle mcp` yourself. The client starts it and stops it.

Bugle reads its config file when it starts. Restart the client after you change the file.

## Allow access

macOS gives permissions to the app that starts Bugle. For Claude Code that is your terminal app. For a desktop client it is that client.

1. Ask the agent to take a screenshot. The first time, macOS asks for Screen Recording access and the capture fails.
2. Turn on the app in **System Settings → Privacy & Security**, in the section for screen recording.
3. Quit and reopen the app, then try again.

Scrolling captures also need Accessibility, and recordings with your voice need Microphone. The agent can check all three with the `permissions` tool.

When you start the HTTP API from Bugle's menu, Bugle's own permissions count.

## Start the HTTP API

**From the menu.** Click the Bugle icon in the menu bar and choose **Start Agent API**. The item shows the address, normally `127.0.0.1:4848`. Bugle confirms with **Agent API running**. Choose **Stop Agent API** to end it.

The first time, Bugle makes a random token and saves it in your config file. While the API runs, choose **Copy Agent API Token** in the menu to copy it. To replace the token, stop the API, delete the `token` line under `[api]` in the config file and start the API again.

**From a terminal.** This does not need the menu-bar app:

```bash
BUGLE_TOKEN='a long secret' bugle serve
```

Press Ctrl-C to stop. `bugle serve` does not make a token for you. It uses `BUGLE_TOKEN`, or `token` under `[api]` in the config file. Without one it warns you and any program on your Mac can use it.

The menu and `bugle serve` use the same address, so run only one of them, or give the second another port with `--bind 127.0.0.1:4849`.

One target needs the menu-bar app's API: only there can an agent ask you to click the window it should capture (`pick_window`).

## Your first request

Paste your token into the first line:

```bash
TOKEN='paste the token here'
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:4848/v1/permissions
```

The answer shows which permissions Bugle has:

```json
{"accessibility":true,"microphone":"not_determined","ok":true,"screen_recording":true}
```

Take a screenshot of the front window:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"target": {"kind": "window"}, "inline_image": false}' \
  http://127.0.0.1:4848/v1/capture
```

The answer names the new file and its id. Bugle has saved the capture in your save folder. Download it to `shot.png`:

```bash
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:4848/v1/media/latest/file -o shot.png
```

Without `"inline_image": false` the answer also holds the picture itself, as base64 text.

A failed request answers with `"ok": false` and the reason in `error`. The status is 401 when the token is missing or wrong.

## Tools

**Look**

| Tool | What it does |
|---|---|
| `capture` | takes a screenshot of a screen, window or area |
| `scroll_capture` | captures a long page as one image |
| `list_displays` | lists the displays |
| `list_windows` | lists the open windows with app, title and position |
| `select_area` | asks you to drag a rectangle |
| `permissions` | tells which macOS permissions are there |

**Understand**

| Tool | What it does |
|---|---|
| `ocr` | reads the text in an image and where it is |
| `describe` | describes an image or recording with your AI provider |
| `complete` | asks your AI provider a question without an image |
| `transcribe` | turns the speech in a recording into text |
| `subtitles` | writes a subtitle file for a recording |
| `providers` | lists the AI providers in your config |

**Record and edit**

| Tool | What it does |
|---|---|
| `record_start` | starts a recording |
| `record_status` | tells whether it runs, for how long, and how loud it is |
| `record_stop` | stops it and saves the file |
| `edit_video` | trims, cuts, zooms or converts a recording into a new file |
| `annotate` | draws on a copy of an image |
| `annotate_schema` | shows how to write annotations |

**Manage**

| Tool | What it does |
|---|---|
| `history` | lists recent captures |
| `history_prune` | removes entries whose file is gone |
| `get_media` | returns the details of a capture, and the image |
| `delete_media` | removes a capture from the history, and the file if asked |
| `copy` | puts a capture on your clipboard |
| `pin` | keeps an image on top of all windows |
| `sync` | sends a capture to your own folder or bucket |

The arguments and results are in the [agent reference](../AGENTS.md). With the API running, `/v1/openapi.json` describes the tools for programs that read OpenAPI.

## A good way to work

Give your agent these steps if it does not find them by itself:

1. Call `list_windows` and pick the window by app and title.
2. Call `capture` with that window's id. Look at the image and keep the `id` in the answer.
3. Call `ocr` with the id for exact text and its position. This is more reliable than reading small text in a scaled picture.
4. Call `annotate` with the id to show you what it means. The original stays as it is.
5. For something that moves, call `record_start` with `max_seconds`, do the steps, then call `record_stop`. Call `record_stop` even when the time is up. Over MCP that is what finishes the file and adds it to the history.

Three things save trouble:

- Use ids instead of `latest`. You may take a screenshot of your own in between.
- Positions for captures are screen points. Positions in `ocr` and `annotate` are image pixels. On a Retina display one point is usually two pixels.
- Give full paths for `output`. A client may start Bugle in a folder it cannot write to.

## What an agent can do

An agent that is connected to Bugle can:

- see your screen and the titles of your windows at any time, without asking you each time
- record the screen, your microphone and the Mac's sound
- open image, audio and video files by path, not only Bugle's captures
- save results to any path you can write to, and replace files there
- delete captures and their files, which do not go to the Trash
- replace what is on your clipboard
- send captures to the AI provider in your config
- send captures, and any other file you can read, to the sync destination in your config. In move mode the file leaves its folder

Bugle has no tool that clicks, types or runs programs you did not set up. It scrolls only for a scrolling capture. The agent may have other tools for that.

What an agent sees goes to the AI service behind it, under that service's terms. Close or hide what it should not see.

To keep control:

- Connect only agents you trust, and let the client ask before each call if it can.
- Look at the menu bar. While something records with the same config, Bugle's icon shows it when the app runs, also for a recording that an agent started.
- Stop the API when you do not need it, and remove Bugle from the client you no longer use.
- Keep the token secret. Anyone on your Mac who has it can do all of the above.

> The API listens only on your own Mac. If you set another address with `bind`, Bugle insists on a token. The connection is not encrypted, so use it only on a network you trust.

## Web pages

Web pages cannot use the API by default. If you write a page that should, set `cors = true` under `[api]` in the config file. This works only with a token, which the page must send.
