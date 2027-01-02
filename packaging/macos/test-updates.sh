#!/bin/bash
# Test publication with real Sparkle signatures and a local stand-in for GitLab.
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p target
work=$(mktemp -d "$PWD/target/arke-update-test.XXXXXX")
trap 'rm -rf "$work"' EXIT
export ARKE_SPARKLE_DIR
ARKE_SPARKLE_DIR=$(packaging/macos/sparkle.sh)
export ARKE_SPARKLE_KEY_FILE="$work/key"
export CI_API_V4_URL=https://gitlab.example.invalid/gitlab/api/v4 CI_PROJECT_ID=42
export CI_JOB_TOKEN=fixture-token ARKE_UPDATE_CHANNEL=nightly
export registry="$work/registry"
arch=$(uname -m)
root="$CI_API_V4_URL/projects/42/packages/generic"
package="arke-macos-nightly-$arch"
current="$registry/$package-feed/1.0.0/appcast.xml"
mkdir -p "$work/stage" "$registry" "$work/bin"
# Exercise encryption with an independent test pair, never the release seed.
umask 077
swift -e '
import CryptoKit
import Foundation
let key = Curve25519.Signing.PrivateKey()
try key.rawRepresentation.base64EncodedData().write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
print(key.publicKey.rawRepresentation.base64EncodedString())
' "$work/seed" > "$work/pub"
head -c 32 /dev/urandom | base64 > "$work/unlock"
swiftc packaging/macos/sparkle-key.swift -o "$work/key-tool"
"$work/key-tool" seal "$work/unlock" "$work/pub" "$work/seed" "$work/encrypted"
if "$work/key-tool" open "$work/pub" "$work/pub" "$work/encrypted" "$work/bad"; then
    echo "Decrypted with the wrong key" >&2
    exit 1
fi
[[ ! -e $work/bad ]]
"$work/key-tool" open "$work/unlock" "$work/pub" "$work/encrypted" "$ARKE_SPARKLE_KEY_FILE"
cmp "$work/seed" "$ARKE_SPARKLE_KEY_FILE"

# Store successful PUT bodies by URL. GETs must always be anonymous.
cat > "$work/bin/curl" <<'STUB'
#!/bin/bash
set -euo pipefail
upload="" header="" follow=false
while [[ $# -gt 1 ]]; do
    case "$1" in
        --upload-file) upload=$2; shift ;;
        --output) output=$2; shift ;;
        --location) follow=true ;;
        --header)
            if [[ $2 == @- ]]; then read -r header; else header=$2; fi
            shift ;;
        --proto|--connect-timeout|--max-time|--write-out|--retry) shift ;;
        -q|--silent|--show-error) ;;
        *) echo "Unexpected curl argument $1" >&2; exit 1 ;;
    esac
    shift
done
base="$CI_API_V4_URL/projects/42/packages/generic/"
[[ $1 == "$base"* ]]
path="$registry/${1#"$base"}"
if [[ -n $upload ]]; then
    [[ $header == "JOB-TOKEN: fixture-token" && $follow == false ]]
    if [[ ${failure:-} == rejected ]]; then echo 403; exit; fi
    mkdir -p "$(dirname "$path")"
    cp "$upload" "$path"
    echo 201
else
    [[ $header == "Cache-Control: no-cache" ]]
    if [[ ${failure:-} == private ]]; then echo 401; exit; fi
    if [[ ! -f $path ]]; then echo 404; exit; fi
    cp "$path" "$output"
    if [[ ${failure:-} == corrupt && $path == *.dmg ]]; then echo changed >> "$output"; fi
    echo 200
fi
STUB
chmod +x "$work/bin/curl"
export PATH="$work/bin:$PATH"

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
<enclosure url="$root/$package/0.0.$1/$image" $attributes /></item></channel></rss>
XML
    "${sign[@]}" "$feed"
}
publish() {
    packaging/macos/publish.sh "$work/stage" "$work/dist" --publish
}
reject() {
    if publish; then
        echo "Unexpected publication" >&2
        exit 1
    fi
    cmp "$work/current.xml" "$current"
    cmp "$work/current.dmg" "$nightly"
    [[ ! -e $stable ]]
}
latest="$registry/installers/1.0.0/latest"
nightly="$latest/nightly/macos-$arch/Arke.dmg"
stable="$latest/stable/macos-$arch/Arke.dmg"
fixture 100
packaging/macos/publish.sh "$work/stage" "$work/dist"
[[ ! -e $current && ! -e $latest ]]
fixture 101
publish
cmp "$work/dist/$image" "$registry/$package/0.0.101/$image"
cmp "$work/dist/$image" "$nightly"
fixture 102
cp "$feed" "$work/current.xml"
publish
cmp "$work/current.xml" "$current"
cmp "$work/dist/$image" "$registry/$package/0.0.102/$image"
cmp "$work/dist/$image" "$nightly"
cp "$nightly" "$work/current.dmg"
fixture 101
reject
fixture 102
reject
fixture 103
echo tampered >> "$work/stage/$image"
reject
fixture 104
sed -i '' 's/gitlab.example.invalid/forged.example.invalid/' "$feed"
reject
fixture 105
failure=private reject
fixture 106
failure=rejected reject
fixture 107
failure=corrupt reject
fixture 108
ARKE_UPDATE_CHANNEL=stable reject
export ARKE_UPDATE_CHANNEL=stable
package="arke-macos-stable-$arch"
fixture 109
publish
cmp "$work/dist/appcast.xml" "$registry/$package-feed/1.0.0/appcast.xml"
cmp "$work/current.xml" "$current"
cmp "$work/dist/$image" "$stable"
cmp "$work/current.dmg" "$nightly"
echo "Sparkle registry publication tests passed"
