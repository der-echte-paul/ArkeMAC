#!/bin/bash
# Test publication using Sparkle's actual signatures, without building or installing Arke.
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p target
work=$(mktemp -d "$PWD/target/arke-update-test.XXXXXX")
trap 'rm -rf "$work"' EXIT
export ARKE_SPARKLE_DIR
ARKE_SPARKLE_DIR=$(packaging/macos/sparkle.sh)
export ARKE_SPARKLE_KEY_FILE="$work/key"
export ARKE_UPDATE_ROOT="$work/web" ARKE_UPDATE_CHANNEL=nightly
arch=$(uname -m)
prefix="https://updates.example.invalid/nightly/$arch/"
dest="$ARKE_UPDATE_ROOT/nightly/$arch"
mkdir -p "$work/stage" "$ARKE_UPDATE_ROOT"
# New Sparkle private keys use a base64-encoded 32-byte random seed.
(umask 077; head -c 32 /dev/urandom | base64 > "$ARKE_SPARKLE_KEY_FILE")

fixture() {
    export ARKE_BUILD_NUMBER=$1
    image="Arke-0.15.0-$1-macOS-$arch.dmg"
    feed="$work/stage/appcast.xml"
    echo "fixture $1" > "$work/stage/$image"
    sign=("$ARKE_SPARKLE_DIR/bin/sign_update" --ed-key-file "$ARKE_SPARKLE_KEY_FILE")
    attributes=$("${sign[@]}" "$work/stage/$image")
    cat > "$feed" <<XML
<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
<channel><item><sparkle:version>$1</sparkle:version>
<enclosure url="$prefix$image" $attributes /></item></channel></rss>
XML
    "${sign[@]}" "$feed"
}
publish() {
    packaging/macos/publish.sh "$work/stage" "$work/dist" "$prefix"
}
reject() {
    if publish; then
        echo "Unexpected publication" >&2
        exit 1
    fi
    cmp "$work/current.xml" "$dest/appcast.xml"
}
fixture 101
publish
fixture 102
cp "$feed" "$work/current.xml"
publish
cmp "$work/current.xml" "$dest/appcast.xml"
cmp "$work/dist/$image" "$dest/$image"
fixture 101
reject
fixture 102
reject
fixture 103
echo tampered >> "$work/stage/$image"
reject
fixture 104
sed -i '' 's/updates.example.invalid/tampered.example.invalid/' "$feed"
reject
echo "Sparkle publication tests passed"
