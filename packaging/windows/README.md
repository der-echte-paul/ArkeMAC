# Windows updates in GitLab

For unattended updates, install `arke-setup.exe` or `arke-arm64-setup.exe` for the
current user. Arke checks shortly after startup and roughly hourly while running.
It downloads in the background on unmetered connections and waits for file
operations to finish. Closing the last window or quitting lets the update go in.
An all-users installation can require administrator approval.

The single exe updates itself in a writable location. Older builds using GitHub or lacking
an update source need a one-time replacement with a GitLab build. Existing update preferences are
respected. Choose Stable or Nightly in Settings → About. Switching to Stable while
ahead of it waits for a newer stable release.

## Permanent installer links

These links return the latest published installer for the selected channel and architecture.
A link returns 404 until its first publication. Intel Macs need a separate x86_64 build.
The publisher uploads the verified installer after the signed feed and checks an anonymous download byte for byte.
Allow repeated file uploads to the Generic package `installers` version `1.0.0`.
Automatic updates continue to use signed feeds and versioned downloads.

| Platform | Stable | Nightly |
| --- | --- | --- |
| Windows x64 | [Arke-Setup.exe](https://gitlab.tomcom.de/api/v4/projects/665/packages/generic/installers/1.0.0/latest/stable/windows-x64/Arke-Setup.exe) | [Arke-Setup.exe](https://gitlab.tomcom.de/api/v4/projects/665/packages/generic/installers/1.0.0/latest/nightly/windows-x64/Arke-Setup.exe) |
| Windows ARM64 | [Arke-Setup.exe](https://gitlab.tomcom.de/api/v4/projects/665/packages/generic/installers/1.0.0/latest/stable/windows-arm64/Arke-Setup.exe) | [Arke-Setup.exe](https://gitlab.tomcom.de/api/v4/projects/665/packages/generic/installers/1.0.0/latest/nightly/windows-arm64/Arke-Setup.exe) |
| macOS Apple Silicon | [Arke.dmg](https://gitlab.tomcom.de/api/v4/projects/665/packages/generic/installers/1.0.0/latest/stable/macos-arm64/Arke.dmg) | [Arke.dmg](https://gitlab.tomcom.de/api/v4/projects/665/packages/generic/installers/1.0.0/latest/nightly/macos-arm64/Arke.dmg) |
| macOS Intel | [Arke.dmg](https://gitlab.tomcom.de/api/v4/projects/665/packages/generic/installers/1.0.0/latest/stable/macos-x86_64/Arke.dmg) | [Arke.dmg](https://gitlab.tomcom.de/api/v4/projects/665/packages/generic/installers/1.0.0/latest/nightly/macos-x86_64/Arke.dmg) |

## WinRust

Arke works independently. The WinRust Windows watcher can also ask a per-user
installation in `%LOCALAPPDATA%\Programs\Arke` to prefetch a signed setup while
Arke is closed. The installer places the `winrust-update-v1` marker there.
WinRust invokes its own helper in the console user's session. The helper rejects
SYSTEM and elevated tokens, checks the marker and uninstaller, then invokes
`arke.exe --winrust-update`. This opens no window and exits after staging.
Arke checks the signature again on the next launch and before installation.

The watcher skips prefetch when automatic updates are disabled in WinRust,
when only notifications are requested or on a metered connection. Arke's own
update preference and channel govern its downloads, including prefetch.

## Publishing

Project 665 publishes from protected default-branch pipelines (Nightly) and
protected `vX.Y.Z` tags (Stable). Only push, web and scheduled pipelines qualify.
Nightly uses the next patch version with `-nightly.<CI_PIPELINE_IID>`.
Other builds remain previews. The two Windows jobs build the app and Inno Setup
installer. The two macOS signing jobs each consume one architecture's artifacts.

The existing protected GitLab file variable `ARKE_SPARKLE_UNLOCK_FILE` unlocks
two independent encrypted Minisign keys. Back it up separately. A release
requires anonymous reads of the GitLab Generic Package Registry and repeated
writes of the feed filename. The publisher checks the previous feed, refuses
rollbacks and verifies anonymous readback before replacing the feed.

Each `arke-windows-<channel>-<arch>-feed/1.0.0/latest.txt` contains a single line
with the version, pipeline IID, portable byte length and setup byte length,
followed by its Minisign signature. The signed comment binds the package name
and version. The app builds download URLs from the pinned registry and verifies
each asset's detached signature against its exact filename and version.
The keys authenticate updates within Arke. Windows Authenticode signing is separate.
