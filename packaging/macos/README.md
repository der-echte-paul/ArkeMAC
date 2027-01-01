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

The image contains the architecture built on this Mac. The private builds use
a self-signed certificate. Gatekeeper can still warn about a downloaded copy.

## Build the app only

```sh
./packaging/macos/build.sh
```

This writes a development build to `dist/Arke.app`. Set `ARKE_BUILD_PROFILE` to
`dev`, `release-fast` or `release` to choose a profile for either script.

## Open downloaded archives in Arke

On macOS 12 or later, launch the installed copy of Arke and open **Settings →
General → File associations**. Choose ZIP, RAR, 7Z or TAR and click **Set Arke
as default**. Confirm the types macOS asks about. If you decline a change,
Arke stops asking and shows which formats it now opens. Finder and the Chrome
downloads list will open those archives in tabs without extracting them.

The TAR group includes TAR, TGZ, TBZ, TBZ2, TXZ and TZST. Its separate option
for TAR.GZ, TAR.BZ2, TAR.XZ and TAR.ZST also affects standalone compressed files
because macOS uses the last extension. Arke selects those files in their folder.
To choose a different default, select a file in Finder, open **Get Info →
Open with**, pick the app and click **Change All**.

To check document delivery without changing a preference, quit Arke and run
`open -a /Applications/Arke.app example.zip example.tar.gz` with two existing
archives. Check both tabs, then open a third archive the same way while Arke
is running. The original files should remain in place with no extracted folder.

## Photo thumbnails

The modified macOS and Windows builds (2027-01-01) share PhotoView's SQLite
file `.photoview.db` in each writable photo folder. Arke creates the file when
it first generates or copies a thumbnail. File name, byte size and modification
time identify an image. Moving the folder preserves the cache. Read-only folders
can still use existing previews. If the file is busy or unavailable, browsing
continues in RAM.

The old local thumbnail packs are left untouched. Other media and photo-wall
metadata now stay in RAM. When Arke renames a photo, it changes the name in
the database. When it moves a photo to another folder, it transfers the stored
preview unchanged to the destination database. This also applies to undo.
Copying a photo keeps its original preview and stores the same compressed
bytes under the copy's actual name, including duplicates in the same folder.
The size and modification time must still match. If a preview is missing,
outdated or unavailable, the next request can generate one as usual. These
optimizations apply to operations performed directly by Arke.

When folders merge, Arke handles each recognized PhotoView database and its
SQLite side files automatically at every depth. The conflict dialog still asks
about images. Only previews for transferred images join the destination cache,
under the final names. Skipped images keep their previews on both sides.
After a move, Arke removes an empty source cache if nothing else remains in
its folder. An explicitly selected database or an unrelated file with the same
name follows the usual file conflict rules.

Arke removes previews of deleted files. Both apps check for missing originals
on opening a folder, including after external changes or a busy database. A hidden
file still counts as present. Empty or substantially depleted databases are
compacted when possible. Cleanup never creates a new database.
To clear a folder's cache before sharing it, close both apps and remove its
`.photoview.db`. The two apps can regenerate it.

## Show an item in its folder

Pass the exact file or bundle name and its parent directory as separate arguments.
For example, TopBar uses the equivalent of this launch.

```sh
open -n -a Arke --args '--select-item=My App.app' --place /Applications
```

Arke selects the entry when the directory loads. A plain `--place` opens the folder
without a selection. Put `--place` last so older versions still open the folder.

## Trash on macOS

Open **Trash** from the sidebar, or use `open -n -a Arke --args --trash`. Arke
shows the current user's Trash and readable bins on mounted local volumes.
It skips Finder's housekeeping files. Select items to restore or permanently
delete them. **Empty Trash** asks before removing the listed items. Newly
arrived files are outside the confirmed selection.

When Arke moves an item to the Trash and can identify it, it keeps its original
path in the local `trash-origins` state directory. It discards the record after
restoring or purging the item, or on a subsequent scan if Finder removed it.
If any selected item lacks an original location, choose one destination folder
for the selection. Existing files are never replaced. You can also use Finder's
**Put Back** when Finder knows the original location.

TopBar checks the bundle's `ArkeSupportsTrash` flag before using `--trash`
or `--ask-empty-trash`. The latter opens the regular confirmation dialog.
If Arke cannot read the user's Trash, either launch opens Finder for manual
management. Arke never deletes anything automatically on launch.

## Keep folder permissions across builds

The local scripts look for `~/.config/arke-signing/sparkle-unlock`. To use
another location, set `ARKE_CODESIGN_UNLOCK_FILE` to the file path. Without
either, a local preview is signed ad hoc and prints a warning. A wrong
unlock file stops the build.

`arke.p12` contains the self-signed **Arke Private Code Signing** certificate
and its encrypted private key (AES-256, PBKDF2). Back up the unlock file
separately. It unlocks both the code signing identity and the independent
Sparkle signing key. Keep it out of Git and build artifacts. The signing
script imports the identity into a temporary keychain, signs the finished
bundle and checks the certificate fingerprint and bundle ID before cleanup.
It does not change system trust settings.

After switching from an ad-hoc installation, allow folder access again if
macOS asks. Keep the same certificate and `local.arke.prototype` bundle ID
for subsequent builds. Replacing the certificate, including when it expires
in December 2046, may require another approval.

Run `./packaging/macos/test-signing.sh` on a signing Mac to build two
successive Sparkle DMGs. It checks that their code hashes differ and that
each app satisfies the other app's macOS designated requirement. It uses
a temporary output directory and never publishes, installs or launches Arke.
To check the actual macOS prompt, open Downloads in the first installed
build, grant access, then open it again after updating to the next build.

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

The protected nightly and stable jobs pass the same file to the app signer
as `ARKE_CODESIGN_UNLOCK_FILE`. Previews use ad-hoc signing. Publication
requires the private identity and fails if the key cannot be unlocked.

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
For public distribution, arrange Developer ID signing and notarization
before generating the feed.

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
