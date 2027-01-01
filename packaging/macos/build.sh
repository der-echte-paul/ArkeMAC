#!/bin/bash
# Build and sign the macOS app after embedding its resources and frameworks.
set -euo pipefail
cd "$(dirname "$0")/../.."
if ! command -v cargo >/dev/null && command -v brew >/dev/null; then
    export PATH="$(brew --prefix rustup)/bin:$PATH"
fi
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-$(awk -F'"' '/^channel = / {print $2}' rust-toolchain.toml)}"
export CARGO_PROFILE_DEV_DEBUG=0
profile=${ARKE_BUILD_PROFILE:-dev}
case "$profile" in
    dev) output=debug ;;
    release|release-fast) output=$profile ;;
    *) echo "Unknown Arke build profile: $profile" >&2; exit 2 ;;
esac
ARKE_UNPORTED=1 cargo build --locked --profile "$profile" --bin arke
version=$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)
app="${ARKE_APP_DIR:-dist}/Arke.app"
icons=target/Arke.iconset
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
cp "${CARGO_TARGET_DIR:-target}/$output/arke" "$app/Contents/MacOS/arke.new"
mv -f "$app/Contents/MacOS/arke.new" "$app/Contents/MacOS/arke"
for size in 16 32 128 256; do
    sips -z "$size" "$size" packaging/linux/icons/arke-256.png --out "$icons/icon_${size}x${size}.png" >/dev/null
done
cp "$icons/icon_256x256.png" "$icons/icon_128x128@2x.png"
iconutil -c icns "$icons" -o "$app/Contents/Resources/Arke.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
    <key>CFBundleName</key><string>Arke</string>
    <key>CFBundleIdentifier</key><string>local.arke.prototype</string>
    <key>ArkeSupportsTrash</key><true/>
    <key>CFBundleExecutable</key><string>arke</string>
    <key>CFBundleIconFile</key><string>Arke.icns</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>NSDesktopFolderUsageDescription</key><string>Arke benötigt Zugriff, um Dateien auf dem Schreibtisch anzuzeigen und zu verwalten.</string>
    <key>NSDocumentsFolderUsageDescription</key><string>Arke benötigt Zugriff, um Dateien im Ordner Dokumente anzuzeigen und zu verwalten.</string>
    <key>NSDownloadsFolderUsageDescription</key><string>Arke benötigt Zugriff, um Dateien im Ordner Downloads anzuzeigen und zu verwalten.</string>
    <key>NSAppleEventsUsageDescription</key><string>Arke benötigt Finder, um geschützte Objekte mit Ihrer Zustimmung in den Papierkorb zu verschieben.</string>
    <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
/usr/libexec/PlistBuddy -c "Merge packaging/macos/archives.plist" "$app/Contents/Info.plist"
if [[ -n ${ARKE_SPARKLE_DIR:-} ]]; then
    plist="$app/Contents/Info.plist"
    mkdir -p "$app/Contents/Frameworks"
    ditto "$ARKE_SPARKLE_DIR/Sparkle.framework" "$app/Contents/Frameworks/Sparkle.framework"
    cp "$ARKE_SPARKLE_DIR/LICENSE" "$app/Contents/Resources/Sparkle-LICENSE"
    plutil -replace CFBundleVersion -string "${ARKE_BUILD_NUMBER:?}" "$plist"
    plutil -insert LSMinimumSystemVersion -string 12.0 "$plist"
    plutil -insert SUFeedURL -string "${ARKE_FEED_URL:?}" "$plist"
    plutil -insert SUPublicEDKey -string "${ARKE_SPARKLE_PUBLIC_KEY:?}" "$plist"
    plutil -insert SURequireSignedFeed -bool YES "$plist"
    plutil -insert SURequireFeedBundleIdentifier -bool YES "$plist"
    plutil -insert SUVerifyUpdateBeforeExtraction -bool YES "$plist"
    plutil -insert SUAllowsPackageUpdates -bool NO "$plist"
    plutil -insert SUEnableAutomaticChecks -bool YES "$plist"
    plutil -insert SUAutomaticallyUpdate -bool YES "$plist"
    plutil -insert SUScheduledCheckInterval -integer 3600 "$plist"
fi
plutil -lint "$app/Contents/Info.plist"
packaging/macos/sign.sh "$app"
echo "Built $app"
