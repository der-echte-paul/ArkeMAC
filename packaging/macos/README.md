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
