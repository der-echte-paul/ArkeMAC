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

### GitLab setup

GitLab hosts both the feed and the DMGs in the project's Generic Package
Registry. The Mac needs HTTPS access to GitLab and any redirected object
storage URLs. The source repository can stay private.

1. In **Settings → General → Visibility, project features, permissions**,
   enable **Package registry** and, for private/internal projects,
   [**Allow anyone to pull from package registry**](https://docs.gitlab.com/user/packages/package_registry/#allow-anyone-to-pull-from-package-registry).
   This exposes **all packages in this project** to anonymous downloads.
   If the setting is unavailable, check the instance policy with your admin.
2. Allow repeated uploads of `appcast.xml` to the same package version.
   [Generic duplicates](https://docs.gitlab.com/user/packages/generic_packages/#disable-publishing-duplicate-package-names)
   are allowed by default. If your group restricts them in **Settings →
   Packages and registries**, allow the feed packages, e.g.
   `arke-macos-nightly-arm64-feed` and `arke-macos-stable-arm64-feed`.
3. Protect the default branch for **nightly** builds and the release tags
   (e.g. `v*`) for **stable** builds. Use a trusted macOS shell runner
   tagged `macos` with the build tools listed above. The pipeline initiator
   must be able to publish packages.
4. Under **Settings → CI/CD → Variables**, add one variable named
   `ARKE_SPARKLE_UNLOCK_FILE`. Choose **File**, **Protected** and
   **Masked and hidden**. Disable variable expansion. Paste the single
   base64 line from the separate unlock file into **Value**. On the Mac
   where this key was created, copy it without displaying it in Terminal.

   ```sh
   tr -d '\r\n' < "$HOME/.config/arke-signing/sparkle-unlock" | pbcopy
   ```

The public key in `sparkle.pub` goes into Arke. The private Sparkle seed in
`sparkle.key.enc` is encrypted with AES-256-GCM. Keep the unlock file
outside the repository and store a secure backup. The original signing key
is also in the signing Mac's login Keychain under the Sparkle account
`arke`. Keep that key across releases so installed apps trust new versions.

After building the DMG, the signing job decrypts the seed into a temporary
directory, checks that the public key matches and removes the temporary
file on exit. Only run protected pipelines with trusted code and runners.

GitLab supplies `CI_API_V4_URL`, `CI_PROJECT_ID`, `CI_PIPELINE_IID` and
`CI_JOB_TOKEN`. The job uses the token only for uploads. No custom server
URL, web directory or personal access token is required.

### Publication and first installation

Run a new pipeline on the protected default branch. For stable releases,
push a protected tag matching `vX.Y.Z`. Merge request pipelines, other refs
and projects without signing variables use the regular DMG build. A wrong
unlock key stops publication.

Each installation follows one channel and CPU architecture. For example,
a nightly arm64 build with pipeline number 1234 uses these paths below
`$CI_API_V4_URL/projects/$CI_PROJECT_ID/packages/generic/`:

- `arke-macos-nightly-arm64-feed/1.0.0/appcast.xml` is the permanent feed.
- `arke-macos-nightly-arm64/0.0.1234/Arke-0.15.1-1234-macOS-arm64.dmg`
  is the versioned download. Sparkle compares the pipeline number stored
  in `CFBundleVersion` even when the displayed version stays the same.

The job verifies the current feed signature and rejects older or repeated
build numbers. It uploads the DMG first and downloads it anonymously for a
byte comparison before publishing the new signed feed. It checks the feed
the same way. The GitLab resource group serializes publishers. Keep the
feed and referenced images available when configuring retention policies.

Install the first DMG from **Deploy → Package registry** once, then launch
Arke from Applications. After a second successful pipeline, choose
**Arke → Check for Updates…**. To verify the installed build after restart,
run `plutil -extract CFBundleVersion raw /Applications/Arke.app/Contents/Info.plist`.
The app itself still uses ad-hoc signing for local use. For external
distribution, arrange Developer ID signing and notarization before
generating the feed.

### Local check

Run `./packaging/macos/test-updates.sh` to test publication with temporary
keys and a simulated registry. To build a signed DMG locally, substitute
your instance and project ID below. Without `--publish` the script only
writes files to `dist/updates/`. A separate test pair can also be supplied
through `ARKE_SPARKLE_PUBLIC_KEY` and `ARKE_SPARKLE_KEY_FILE` with
`ARKE_SPARKLE_UNLOCK_FILE` unset.

```sh
ARKE_SPARKLE_UNLOCK_FILE="$HOME/.config/arke-signing/sparkle-unlock" \
CI_API_V4_URL=https://gitlab.example.com/api/v4 CI_PROJECT_ID=42 \
ARKE_UPDATE_CHANNEL=nightly ARKE_BUILD_NUMBER=101 ./packaging/macos/update.sh
```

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
