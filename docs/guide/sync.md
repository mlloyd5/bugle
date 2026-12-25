# Sync your captures

Bugle can put every new capture into a folder that iCloud Drive or Dropbox keeps in sync, or upload it to a storage bucket of yours. There is no Bugle cloud and no Bugle account. Sync is off until you turn it on.

## Sync to a folder

1. Choose **Settings…** in the Bugle menu, then **Sync**.
2. Click **Choose…** next to **Folder:** and pick a folder, for example one in iCloud Drive or Dropbox.
3. Next to **New captures:**, pick **Copy to the folder** or **Move to the folder**.
4. Tick **Sync new captures automatically**.

Take a screenshot to try it. The panel that appears shows the file name, an arrow and the folder.

Bugle only puts the file into the folder. The upload to your other devices is the work of iCloud Drive, Dropbox or whichever service owns the folder.

## Copy or move

| Choice | Your save folder | The sync folder |
|---|---|---|
| **Copy to the folder** | keeps the original | gets a copy |
| **Move to the folder** | no longer has the file | has the only copy |

After a move, Bugle still finds the capture: it stays in **Recent Captures** and in your history under its new place. If you later delete it with its file in Bugle, the file in the sync folder is the one that goes.

After a copy, the two files are separate. If you delete or change one, the other stays as it is.

If the sync folder already has a file of that name, the new one gets a number, such as `Bugle 2026-12-24 at 10.15.00 2.png`. A capture never overwrites a file in the folder.

All files go directly into the sync folder. If your [file names](config.md#file-names) create subfolders in the save folder, the sync folder does not get them.

## What is synced, and when

With **Sync new captures automatically** on, Bugle syncs what it saves:

- screenshots and scrolling captures
- annotated copies
- recordings and GIFs, and the clips you export from the [video editor](video-editor.md)
- subtitles of a synced recording
- the `.events.json` file of a recording, if you turned on `cursor_events` or `hide_cursor` in the [config file](config.md#recordings)

Captures from the menu, from the `bugle` command and from an agent are all treated the same.

Bugle saves the file in your save folder first and syncs it right after that. The panel appears when both are done. A large recording on a slow connection can therefore take a while. If you choose another capture command in the meantime, Bugle says **Still finishing the last action**.

Bugle does not sync captures that are older than the setting.

### Sync one capture yourself

This works as soon as there is a folder or a bucket, even if automatic sync is off:

- Click **Sync** on the panel after a capture. The button is there when the file has not been synced.
- Choose **Sync Latest** in the Bugle menu. The item is grey until you set a folder or a bucket.
- Run `bugle sync` in Terminal, with a file or an id from `bugle history`. See [Command line](cli.md).

### Choose which kinds are synced

By default, all the kinds above are synced. To leave some out, edit the list in the config file:

```toml
[sync]
kinds = ["screenshot", "scroll_capture", "annotated"]
```

You can also give each kind its own place, for example a separate folder for GIFs. See [A place for each kind](config.md#a-place-for-each-kind).

### Subtitles

Subtitle files (`.srt` and `.vtt`) next to a recording go with it, under the same name. This also works if you write the subtitles after the recording was synced. In a folder, a file with that name that did not come from Bugle is not replaced.

## Sync to a storage bucket

Bugle can upload to any storage that speaks the S3 protocol: Amazon S3, Cloudflare R2, Backblaze B2, or a server of your own such as MinIO or Garage. You set this up in the config file.

1. Create a bucket at your provider, and an access key that can write to it. You get two values: the access key and the secret key.
2. In Bugle, choose **Settings…**, **General**, **Edit Config File…**.
3. In the `[sync]` section, set `enabled = true`. Remove the `folder` line if there is one, because you can use a folder or a bucket, not both.
4. Below the `[sync]` section, add:

   ```toml
   [sync.s3]
   endpoint = "https://s3.eu-west-1.amazonaws.com"
   bucket = "my-captures"
   region = "eu-west-1"
   prefix = "bugle"
   access_key = "your access key"
   secret_key = "your secret key"
   ```

5. Save the file. **Settings…**, **Sync** now names the bucket.

Then take a screenshot to test it.

| Provider | `endpoint` | `region` |
|---|---|---|
| Amazon S3 | `https://s3.REGION.amazonaws.com` | the region of the bucket |
| Cloudflare R2 | `https://ACCOUNT.r2.cloudflarestorage.com` | `auto` |
| MinIO on your Mac | `http://127.0.0.1:9000` | `us-east-1` for most servers of your own |

`prefix` is a folder in the bucket. Leave it out to upload to the top level.

An upload always keeps the file on your Mac. The choice between copy and move is only for folders.

> A file in the bucket with the same name is replaced. This can happen if your [file names](config.md#file-names) use subfolders, because only the last part of the name is used in the bucket. Keep the date and the time in that last part.

### Where to keep the keys

Bugle first looks for two environment variables, `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`. If both are set, it uses them. If not, it uses `access_key` and `secret_key` from the config file.

An app that you open from Finder does not see the variables of your shell. For the menu-bar app, put the keys in the config file. A config file that Bugle creates can be read only by your user account. If you made it yourself, run `chmod 600` on it.

### Large files

Bugle uploads files of 64 MB or more in parts. If a request fails because of the network or a busy server, Bugle tries it up to six times. If Bugle or your Mac stops during an upload, unfinished parts can stay in the bucket, and your provider may charge for them. Add a rule to the bucket that removes incomplete multipart uploads after a day.

## Links

After an upload to a bucket, Bugle copies the link to the file to your clipboard, shows it on the panel, and keeps it in the history. If **Copy it to the clipboard** is on in **Settings…**, **General**, Bugle does not copy links. You find it later with `bugle history --json`.

**A link opens for other people only if the bucket allows it.** Bugle uploads the file and does not change who can read it. Your bucket's own settings decide. If the bucket is private, the link gives an error in a browser. If the bucket is public, everyone who has the link can open the file, and the link does not expire.

By default, a link starts with the `endpoint` and the name of the bucket. If people reach your files at another address, such as your own domain or a public address that your provider gives the bucket, set `public_url` in the `[sync.s3]` section:

```toml
[sync.s3]
public_url = "https://captures.example.com"
```

Files that go to a folder have no link from Bugle. Use the sharing of iCloud Drive or Dropbox.

## When a sync fails

The capture itself is safe. It is in your save folder before the sync starts.

- After a failed sync, the panel shows the file name followed by **(sync failed)**.
- Click **Sync** on that panel to try again. If it fails again, Bugle shows the reason.
- The reason is also in the log: **Settings…**, **General**, **Show Log**.

Bugle does not try again later by itself. Once the cause is gone, sync the capture with **Sync Latest** or `bugle sync`.

| Problem | What to check |
|---|---|
| `no S3 credentials` | Put both keys in the config file. |
| `403`, `AccessDenied` or a similar answer | The keys, the bucket name and whether the key may write. |
| **Settings…**, **Sync** says that the file sets both `folder` and `s3` | Remove one of the two from the config file. Until then nothing is synced, and the panel does not mention it. |
| **Settings…**, **Sync** says **Choose a folder to start syncing.** | Sync is on, but no folder or bucket is set. |

## Turn sync off

Untick **Sync new captures automatically**. To forget the folder as well, click **Clear** next to it. For a bucket, remove the `[sync.s3]` section from the config file. What was already synced stays where it is.

[Sync](config.md#sync) in the config file reference lists every setting.
