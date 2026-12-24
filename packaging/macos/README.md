# Arke for macOS

This local prototype uses Xcode with the Metal toolchain and the Rust version in
`rust-toolchain.toml`. Both scripts can find Homebrew's keg-only `rustup` and use
Cargo.lock. Run them from the repository root.

## Install from a disk image

```sh
./packaging/macos/dmg.sh
```

Open the resulting `dist/Arke-<version>-macOS-<arch>.dmg` in Finder. Quit any
running copy of Arke, drag **Arke.app** onto **Applications**, eject the image,
then open Arke from Applications.

The script uses the optimized `release-fast` profile for local testing. It builds
in a fresh directory, leaving `dist/Arke.app` alone. It verifies the compressed
image, mounts it read-only, checks the app signature, executable and Applications
link, then ejects it before replacing the previous image.

The app is ad-hoc signed for local use. It has no Developer ID signature or Apple
notarization. The image contains the architecture built on this Mac.

## Build the app only

```sh
./packaging/macos/build.sh
```

This writes a development build to `dist/Arke.app`. Set `ARKE_BUILD_PROFILE` to
`dev`, `release-fast` or `release` to choose a profile for either script.

## Automatic updates with Sparkle

The regular scripts above stay usable offline and create builds without Sparkle.
Use `update.sh` for macOS 12+ builds that update themselves. Install the first
such DMG once, then launch Arke from Applications. Sparkle checks about hourly,
downloads signed updates and normally installs them on quit. Use **Arke → Check
for Updates…** to check immediately or **Settings → About → Updates** to change
automatic updates. macOS can still ask for authorization.

Each installation follows the channel and architecture built into its HTTPS URL.
For example, the nightly arm64 app requests
`https://updates.example.com/arke/nightly/arm64/appcast.xml`. The signed XML
identifies the newer build and links to its signed DMG. Neither request uses
GitLab credentials. Use an HTTPS server reachable from the Macs, including
over a VPN if appropriate. Allow the feed to revalidate and serve both files
unchanged. Keep previous images available for in-flight downloads.

### One-time setup

Fetch the checksum-pinned [Sparkle SDK](https://sparkle-project.org/documentation/)
and create a dedicated signing key on a trusted Mac. Back up the key securely.
Use the same key for subsequent releases.

```sh
sdk=$(./packaging/macos/sparkle.sh)
"$sdk/bin/generate_keys" --account arke
export ARKE_SPARKLE_PUBLIC_KEY=$("$sdk/bin/generate_keys" --account arke -p)
export ARKE_SPARKLE_KEY_FILE="$HOME/.arke-sparkle.key"
(umask 077 && "$sdk/bin/generate_keys" --account arke -x "$ARKE_SPARKLE_KEY_FILE")
```

Set these **protected** CI/CD variables in GitLab. Use a trusted, protected
macOS shell runner for signing. Keep the private key outside the checkout,
logs and job artifacts.

| Variable | Value |
| --- | --- |
| `ARKE_UPDATE_BASE_URL` | HTTPS root, e.g. `https://updates.example.com/arke` |
| `ARKE_SPARKLE_PUBLIC_KEY` | Base64 public key from `generate_keys -p` |
| `ARKE_SPARKLE_KEY_FILE` | GitLab **File** variable containing the exported private key, or an absolute path on the trusted runner |
| `ARKE_UPDATE_ROOT` | Optional existing absolute path to the matching web directory mounted writable on the runner |

With the base URL set, protected default-branch builds publish **nightly**
and protected tags such as `v0.15.1` publish **stable**. GitLab's project
pipeline number becomes `CFBundleVersion`, so two builds of the same displayed
version are distinguishable. Other builds use the ordinary DMG script.

Without a web root, CI only generates artifacts. Deploy the contents of
`dist/updates/` under the HTTPS root, preserving paths and uploading DMGs
before XML. GitLab job artifacts expire and are unsuitable as the feed URL.
With a web root, the script verifies signatures, rejects older or repeated
build numbers and switches the feed after copying the image. Only one
publisher should write a channel at a time. CI uses a resource group for this.

Sparkle signatures protect the feed and download. The app itself still uses
ad-hoc signing for local use. For external distribution, arrange Developer ID
signing and notarization before generating the feed.

### Local check

Run `./packaging/macos/test-updates.sh` to test publishing, signature failures
and rollback protection with a temporary key. For a real DMG, use the exported
variables above and a separate test URL, leaving `ARKE_UPDATE_ROOT` unset.

```sh
ARKE_UPDATE_BASE_URL=https://updates.example.com/test \
ARKE_UPDATE_CHANNEL=nightly ARKE_BUILD_NUMBER=101 ./packaging/macos/update.sh
```

Install that build on a test Mac, repeat with build 102 and serve the resulting
files. Check for updates, quit and verify `CFBundleVersion` in the installed
app's `Contents/Info.plist`. Never reuse a test key or URL in production.

## Folder access

The first interactive launch offers an optional folder access assistant.
Reopen it from **Settings → General → Folder access**. Each Check button
tries to read just that directory. macOS can prompt for permission. Closing
the window skips the remaining checks. The assistant remembers only that it
has been shown. Results are snapshots, and reopening starts with unchecked
rows. Use **System Settings → Privacy & Security → Files and Folders** to
change grants. Checking Pictures does not request access to the Photos library.

The optional **Full Disk Access** button opens the corresponding macOS privacy
pane. This permission also covers sensitive data in other apps, including Mail
and Messages. For narrower access, keep using individual folder permissions.
To opt in, enable the installed Arke app in **Privacy & Security → Full Disk
Access**. If it is missing, use **+** to add it from Applications. Relaunch
Arke if macOS asks.

The file list skips automatic recursive size calculations for common private
folders and their ancestors. Selecting a preview, opening a folder, restoring
a tab or explicitly requesting properties can still require access.

## Protected files

Arke first tries each local file operation with your account's permissions.
If macOS denies a copy, move, rename or creation, check the paths in the
administrator prompt before approving. Only the requested transfer runs with
administrator privileges. Each selection or undo has its own authorization
session. macOS can ask again after its authentication timeout. Arke closes
the session when the operation ends and never sees your password. Cancel
stops the batch and leaves completed items in place.

Arke sends protected items to the Trash in one Finder request per selection. macOS
may ask for permission to control Finder under **Privacy & Security →
Automation**. If Finder cannot uniquely identify a new path, use Finder's **Put Back**
instead of Arke's Undo. Arke never substitutes permanent deletion. Protected
symbolic links are excluded from this Finder fallback to avoid resolving their
targets. System protections and privacy settings can still prevent changes.

To test the authorization dialogs with a disposable read-only folder, run
`ARKE_UNPORTED=1 cargo test -p arke-app --lib authorized_create_and_rename -- --ignored`
and approve both prompts. The test checks ownership by writing to the new file,
then renames it and checks Undo.
