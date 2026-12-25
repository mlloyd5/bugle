# Text and AI

Bugle can read the text in a capture and put it on your clipboard. That happens on your Mac and needs no account. Bugle can also describe captures, answer questions and write subtitles, but for that you connect an AI service of your own, on your Mac or online.

## Copy text from the screen

1. Capture the part of the screen that has the text, for example with **Capture Area** (⌘⇧4).
2. Choose **OCR Latest** in the Bugle menu, or press ⌘⇧2.

Bugle reads your newest capture and copies the text. A notice says **OCR copied**, with the number of lines and the first line of the text. Paste the text where you need it. If Bugle finds nothing to read, the notice says **No text found** and the clipboard stays as it was.

**OCR Latest** always uses the newest item in your history. If that is a recording or a GIF, Bugle reads its first frame.

By default, macOS does the reading. No text and no picture leaves your Mac.

### When the text is wrong

- Capture a smaller area, so that there is less to misread.
- Name the languages. Bugle detects the language by itself, but a fixed list can help. Set `languages` in the [config file](config.md#ocr).
- Turn off language correction for codes, serial numbers and commands. It can replace an unusual word with a common one. The key is `language_correction`.

In Terminal you can do more, such as read any image file or only a part of it:

```bash
bugle ocr ~/Desktop/receipt.png --lang de-DE,en-US
```

[Command line](cli.md) explains how to set up the `bugle` command.

## What needs an AI provider

A provider is a program or an online service that runs an AI model. Bugle does not include a model.

| Feature | Command | Needs |
|---|---|---|
| Read text | **OCR Latest**, `bugle ocr` | nothing |
| Describe a capture or recording | `bugle describe` | a model that can see images |
| Ask a question about a capture | `bugle describe --prompt "…"` | a model that can see images |
| Ask a question without a picture | `bugle ask "…"` | a text model |
| Print what is said in a recording | `bugle transcribe` | a speech model |
| Write a subtitle file | `bugle subtitles` | a speech model |

The Bugle menu has no items for the AI features. You use them in Terminal, or let an AI agent use them for you: see [Connect an agent](agents.md).

You set up providers in the config file. To open it, choose **Settings…** in the Bugle menu, then **General**, then **Edit Config File…**. A new file already lists five providers:

| Name | What it is | Address | Used for |
|---|---|---|---|
| `llama` | llama.cpp on your Mac | `http://127.0.0.1:8080/v1` | images and text, the default |
| `whisper` | whisper.cpp on your Mac | `http://127.0.0.1:8178` | speech, the default |
| `ollama` | Ollama on your Mac | `http://127.0.0.1:11434` | images and text |
| `openai` | OpenAI, online | `https://api.openai.com/v1` | images and text |
| `anthropic` | Anthropic, online | `https://api.anthropic.com` | images and text |

A provider in this list does nothing until you use it. The first three work only while that program runs on your Mac. The last two need a key.

`bugle providers` prints the list. `bugle providers --json` also says for each one whether its settings are complete (`ready`) and, if not, what is missing (`reason`). It does not contact the provider.

These five are there even if your config file does not list them. A provider in the file with one of these names replaces the built-in one completely, so it needs all its keys. See [AI providers](config.md#ai-providers).

## Use a model on your Mac

With a local model, nothing leaves your Mac and there is no charge. You install the program and the model yourself. Neither is part of Bugle.

### Ollama

1. Install Ollama and start it.
2. Get a model that can see images. The config file names `llava`:

   ```bash
   ollama pull llava
   ```

3. Make Ollama the default in the config file:

   ```toml
   [ai]
   default_vision = "ollama"
   default_text = "ollama"
   default_transcriber = "whisper"
   ```

   A file that Bugle created already has these lines. Change the names there, do not add a second `[ai]` section.

4. Try it:

   ```bash
   bugle describe latest
   ```

To use another model, change `model` under `[ai.providers.ollama]`.

### llama.cpp

Start `llama-server` with a model that can see images, and with the extra file (`--mmproj`) that belongs to it:

```bash
llama-server -m llava.gguf --mmproj mmproj.gguf --port 8080
```

This matches the `llama` provider, which is the default. You need no change in the config file.

LM Studio, vLLM and other servers that speak the OpenAI protocol work too. Set `base_url` and `model` under `[ai.providers.llama]` to match your server.

### whisper.cpp

Ollama and Anthropic cannot turn speech into text here. For subtitles, run the server of whisper.cpp:

```bash
whisper-server -m ggml-base.en.bin --port 8178
```

This matches the `whisper` provider, which is the default for speech. A model with `.en` in its name knows only English. Use another model for other languages.

> Bugle sends the sound of a recording as an M4A file. If the server answers that it cannot read the audio, install ffmpeg and start the server with `--convert` as well. `whisper-server --help` lists its options.

You can also have Bugle run a program of your own instead of asking a server. See [Run your own program](config.md#run-your-own-program).

## Use OpenAI or Anthropic

You need an account with the company and an API key. The company charges you for what you use.

1. Create an API key on the company's website.
2. Open the config file: **Settings…**, **General**, **Edit Config File…**.
3. Find the section of the provider and add a line with your key:

   ```toml
   [ai.providers.openai]
   api_key = "your key"
   ```

   For Anthropic, the section is `[ai.providers.anthropic]`. Leave the other lines as they are. If your file has no such section, copy the values of `kind`, `base_url`, `model` and `max_tokens` from the [table](config.md#providers-that-are-already-there) as well.

4. To use this provider without naming it each time, change the defaults in `[ai]`:

   ```toml
   default_vision = "openai"
   default_text = "openai"
   ```

5. Save the file.

If you skip step 4, name the provider in the command: `bugle describe latest --provider openai`.

To use another model, change `model` in the same section. `max_tokens` limits the length of an answer. It also counts what the model writes while it thinks, so a low value can leave you with no answer at all.

### Where to keep the key

| Place | How | Seen by |
|---|---|---|
| Config file | `api_key = "…"` | the app and the `bugle` command |
| Environment variable | `OPENAI_API_KEY` or `ANTHROPIC_API_KEY` | only programs you start from a shell where it is set |

An app that you open from Finder, or that opens at login, does not see the variables of your shell. If Bugle says that a key is missing although you set the variable, this is why. Put the key in the config file.

If both are there, the variable wins. Another variable name is possible: change `api_key_env`.

The config file is plain text. A file that Bugle creates can be read only by your user account. If you made the file yourself, protect it:

```bash
chmod 600 ~/Library/Application\ Support/bugle/config.toml
```

If you ask someone for help, send the output of `bugle config show` and not the file. It prints keys as `***`.

## Describe a capture

```bash
bugle describe latest
bugle describe latest --prompt "What does the error message say, and what can I try?"
bugle describe latest --with-ocr
```

Instead of `latest`, you can give a file, or an id from `bugle history`.

`--with-ocr` first reads the text on your Mac and gives it to the model together with the picture. This helps with small text. It works for images only.

For a recording or a GIF, Bugle sends up to four frames, spread over its length. The model does not hear the sound.

## Ask a question

```bash
bugle ask "Write a friendly reply that says the report comes on Friday"
```

`bugle ask` sends your text, never a picture. To tell the model how to answer, add standing instructions with `--system "…"`. The provider's `system_prompt` is only for pictures and is not sent. Each question stands alone: the model does not remember the one before.

## Transcribe and subtitle a recording

The recording needs sound. See [Record your screen](record.md) for how to record your microphone and the sound of the Mac.

```bash
bugle transcribe latest
bugle subtitles latest --language de
```

- `transcribe` prints the text with its times.
- `subtitles` writes a file next to the recording, with the same name and the ending `.srt`. Add `--format vtt` for the web format. A subtitle file that is already there is replaced.
- `--language` tells the model which language is spoken. Give it if the recording is not in English.

If you sync your recordings, the subtitles go along. See [Subtitles](sync.md#subtitles).

### Speech through OpenAI

The `openai` provider in the config file cannot transcribe, because its model is a chat model. OpenAI returns the times that subtitles need only for its `whisper-1` model. Add a second provider for it:

```toml
[ai.providers.openai-whisper]
kind = "openai"
base_url = "https://api.openai.com/v1"
model = "whisper-1"
api_key = "your key"
```

Then run `bugle subtitles latest --provider openai-whisper`, or set `default_transcriber = "openai-whisper"` in the `[ai]` section.

> OpenAI plans to shut down `whisper-1` on 26 February 2027. A whisper.cpp server on your Mac has no such date.

## Read text with an AI model

A vision model can read text where macOS fails, such as handwriting or unusual fonts. Name it for one command:

```bash
bugle ocr latest --engine ollama
```

To make **OCR Latest** use it too, set `engine` in the `[ocr]` section of the config file to the name of a provider. From then on, **OCR Latest** sends the capture to that provider. Set it back to `"vision"` to read on your Mac again.

## What is sent, and what it costs

Bugle contacts a provider only when you, or an agent you connected, use one of these features. It sends directly from your Mac to the address in your config file.

| Feature | What Bugle sends |
|---|---|
| `describe`, image | the picture, made smaller if its longer side is over 1600 pixels, and the question. With `--with-ocr`, the text in the picture too. |
| `describe`, recording or GIF | up to four frames, at most 1280 pixels on the longer side, and the question |
| `ocr` with a provider | the picture, at most 2000 pixels on the longer side |
| `ask` | your text |
| `transcribe`, `subtitles` | the whole sound track |

With a provider on your Mac, all of this stays on your Mac. An online provider receives it under its own terms, and you pay that company. Bugle does not count or limit what you spend. Look at a capture for private details before you send it, and hide them with **Redact** in the [editor](annotate.md).

[Privacy](privacy.md) lists everything that can leave your Mac.

## When it does not work

| Message | What to do |
|---|---|
| `request failed (is the server running?)` | Start the program on your Mac, or check `base_url`. |
| `is not ready: missing an API key` | Add `api_key` to the provider in the config file. |
| `unknown provider` | The name after `--provider`, or in `[ai]`, is neither built in nor a section in the file. |
| `does not support transcriber` or `cannot transcribe with model` | This provider cannot turn speech into text. Use [whisper.cpp](#whispercpp). |
| `the reply hit max_tokens before any text was written` | Raise `max_tokens` of that provider. |
| `the reply hit max_tokens and is cut off`, or the notice **OCR copied, but the end is missing** | The end of the answer is missing. Raise `max_tokens` of that provider. For Ollama, raise `num_predict` or `num_ctx` of the model instead. |
| `has no audio track` | The recording has no sound. |
| `timed out` | A local model can be slow the first time. Raise `timeout_seconds` of that provider. |
