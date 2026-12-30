#!/bin/bash
# Build two real Sparkle updates without publishing or replacing an installation.
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p target
work=$(mktemp -d "$PWD/target/arke-signing-test.XXXXXXXX")
mount="$work/mount"
mounted=false
cleanup() {
    if "$mounted" && ! hdiutil detach -quiet "$mount"; then
        echo "Could not eject $mount. Keeping $work for inspection." >&2
        return 1
    fi
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
mkdir "$mount"
export ARKE_SPARKLE_UNLOCK_FILE=${ARKE_SPARKLE_UNLOCK_FILE:-$HOME/.config/arke-signing/sparkle-unlock}
export ARKE_CODESIGN_UNLOCK_FILE="$ARKE_SPARKLE_UNLOCK_FILE"
export CI=true CI_API_V4_URL=https://gitlab.example.invalid/api/v4 CI_PROJECT_ID=42
export ARKE_UPDATE_CHANNEL=nightly ARKE_UPDATE_DIR="$work/updates"
unset CI_JOB_TOKEN
out="$ARKE_UPDATE_DIR/nightly/$(uname -m)"
for build in 101 102; do
    ARKE_BUILD_NUMBER=$build ARKE_COMMIT="test-$build" packaging/macos/update.sh
    hdiutil attach -quiet -readonly -nobrowse -mountpoint "$mount" "$out"/Arke-*-"$build"-macOS-*.dmg
    mounted=true
    app="$work/$build/Arke.app"
    ditto "$mount/Arke.app" "$app"
    hdiutil detach -quiet "$mount"
    mounted=false
    [[ $(plutil -extract CFBundleVersion raw "$app/Contents/Info.plist") == "$build" ]]
    codesign --verify --deep --strict "$app"
    codesign -d -vvv -r- "$app" > "$work/$build.txt" 2>&1
    sed -n 's/^designated => //p' "$work/$build.txt" > "$work/$build.req"
    grep -F 'certificate leaf' "$work/$build.req"
    grep '^CDHash=' "$work/$build.txt" > "$work/$build.hash"
    cat "$work/$build.hash"
done
if cmp -s "$work/101.hash" "$work/102.hash"; then
    echo "Expected two different builds" >&2
    exit 1
fi
codesign --verify --strict --verbose -R="$(cat "$work/101.req")" "$work/102/Arke.app"
codesign --verify --strict --verbose -R="$(cat "$work/102.req")" "$work/101/Arke.app"
echo "Both builds satisfy each other's designated requirement."
