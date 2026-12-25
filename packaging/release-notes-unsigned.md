
### Opening Bugle the first time

This build is not notarized by Apple, so macOS blocks it until you approve it once:

1. Open the disk image and drag **Bugle** to **Applications**.
2. Open Bugle. macOS says it could not verify it: click **Done**, not *Move to Trash*.
3. Open **System Settings → Privacy & Security**, scroll down to **Security** and click **Open Anyway**.
4. Confirm with **Open Anyway** and your password.

Updating from an earlier build that is not notarized: macOS treats each one as a new app, so turn Bugle off and on again
under Screen & System Audio Recording (and Microphone and Accessibility, if you use them).

`SHA256SUMS.txt` has the checksums: `shasum -a 256 -c SHA256SUMS.txt --ignore-missing`
