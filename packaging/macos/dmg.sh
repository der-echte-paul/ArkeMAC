#!/bin/bash
# Build the local prototype in a fresh directory, without changing dist/Arke.app.
set -euo pipefail
cd "$(dirname "$0")/../.."

out=${ARKE_DMG_DIR:-"$PWD/dist"}
mkdir -p "$out"
work=$(mktemp -d "$out/.arke-dmg.XXXXXX")
stage="$work/contents"
mount="$work/verification"
mounted=false
cleanup() {
    # Never remove the temporary mount point while the volume is still attached.
    if "$mounted" && ! hdiutil detach "$mount" -quiet; then
        echo "Could not eject $mount. Keeping $work for inspection." >&2
        return 1
    fi
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP

mkdir "$stage" "$mount"
ARKE_APP_DIR="$stage" ARKE_BUILD_PROFILE="${ARKE_BUILD_PROFILE:-release-fast}" \
    packaging/macos/build.sh
app="$stage/Arke.app"
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
arch=$(lipo -archs "$app/Contents/MacOS/arke" | tr ' ' '-')
if [[ -n ${ARKE_SPARKLE_DIR:-} ]]; then
    version="$version-${ARKE_BUILD_NUMBER:?}"
fi
image="Arke-$version-macOS-$arch.dmg"
ln -s /Applications "$stage/Applications"

# Keep the previous image intact until the new one has passed verification.
hdiutil create -quiet -volname "Arke $version" -fs HFS+ -format UDZO \
    -srcfolder "$stage" "$work/$image"
hdiutil verify -quiet "$work/$image"
hdiutil attach -quiet -readonly -nobrowse -mountpoint "$mount" "$work/$image"
mounted=true
codesign --verify --deep --strict "$mount/Arke.app"
cmp "$app/Contents/MacOS/arke" "$mount/Arke.app/Contents/MacOS/arke"
if [[ $(readlink "$mount/Applications") != /Applications ]]; then
    echo "Missing or incorrect Applications shortcut" >&2
    exit 1
fi
hdiutil detach -quiet "$mount"
mounted=false
mv -f "$work/$image" "$out/$image"
echo "Verified $out/$image"
