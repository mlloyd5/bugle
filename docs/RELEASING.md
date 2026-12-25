# Releasing Bugle

Releases are built by GitHub Actions ([`release.yml`](../.github/workflows/release.yml)), never on a personal Mac: a local
build carries the builder's home folder in its panic messages, and only the hosted runner has both Rust targets.

## Once per repository

Before the first merge to `main` with the site in it, in the repository's Settings:

* **Pages → Source: GitHub Actions**, or the *Site* workflow fails. If it already did, start it again with
  `gh workflow run Site`. From then on every merge that touches the page or the guide publishes them. For the first
  release that is before there is anything to download, so go through the steps below without a long break.
* The bundle id is final. See [below](#the-bundle-id).
* **Private vulnerability reporting: on**, in the security section. [`SECURITY.md`](../SECURITY.md) sends people there.

## Steps

1. Pick the version, set it in `[workspace.package]` in `Cargo.toml` and run `cargo update --workspace`.
2. If `Cargo.lock` changed otherwise, run `cargo xtask notices`.
3. In [`CHANGELOG.md`](../CHANGELOG.md), turn *Unreleased* into `## [X.Y.Z] - YYYY-MM-DD`. That section becomes the
   release notes.
4. Run `cargo xtask check` and `cargo xtask bundle --smoke-vm`, and merge to `main` with CI green.
5. Optional dry run: `gh workflow run Release`. It builds everything and makes no release.
6. Tag it: `git tag vX.Y.Z && git push origin vX.Y.Z`.
7. The workflow builds the universal app, starts it on macOS 15 and on Intel, and leaves a **draft** release with the disk
   image, the zip and `SHA256SUMS.txt`. Download the disk image in a browser, install it, take a screenshot and make a
   recording.
8. Open <https://mlloyd5.github.io/bugle/> and check that it is up, then publish the draft. *Check for Updates…* and the web page's download button go to the latest published release.

A tag that does not match the version in `Cargo.toml`, or has no changelog section with a date, stops the workflow.

## Signing and notarization

Without the secrets below the app is signed ad hoc. It works, but macOS blocks it until people approve it by hand, and
because an ad-hoc app has no stable identity, every update loses its Screen Recording, Microphone and Accessibility
permissions. Both go away with a Developer ID, which needs a paid
[Apple Developer Program](https://developer.apple.com/programs/) membership.

1. Create a **Developer ID Application** certificate, and export it with its private key from Keychain Access as a
   password-protected `.p12`.
2. In App Store Connect → Users and Access → Integrations, create a team API key with the *Developer* role, and download
   the `.p8` file.
3. Add the repository secrets (Settings → Secrets and variables → Actions):

| Secret | Value |
|---|---|
| `DEVELOPER_ID_P12_BASE64` | `base64 -i certificate.p12` |
| `DEVELOPER_ID_P12_PASSWORD` | the password of the `.p12` |
| `NOTARY_KEY_P8` | the contents of the `.p8` file |
| `NOTARY_KEY_ID` | the key's ID |
| `NOTARY_ISSUER` | the issuer ID shown above the keys |

With them set, the workflow signs, notarizes and staples the app and the disk image, and fails if Gatekeeper would not
accept them. The first signed release still asks people for the permissions once more; later ones keep them.

With the first notarized release, take "not notarized" and the *Open Anyway* step out of `site/index.html`.

## The bundle id

macOS ties permissions and the login item to `bundle_id` in the root `Cargo.toml`. Changing it after a release makes every
user grant them again.
