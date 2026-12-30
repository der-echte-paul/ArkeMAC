#!/bin/bash
# Use the same private identity across local builds and protected CI updates.
set -euo pipefail
app=${1:?Expected an app bundle}
identity=6F297D17B0757F15D26177F238349E4FC59F3C76
unlock=${ARKE_CODESIGN_UNLOCK_FILE:-}
if [[ -z $unlock && -z ${CI:-} && -f $HOME/.config/arke-signing/sparkle-unlock ]]; then
    unlock="$HOME/.config/arke-signing/sparkle-unlock"
fi

if [[ -z $unlock ]]; then
    echo "Ad-hoc build. macOS folder permissions may reset after rebuilding." >&2
    codesign --force --sign - "$app"
    codesign --verify --deep --strict "$app"
    exit 0
fi

# Never put the long-lived unlock secret on a command line. Rewrap the key
# through a pipe for security import, which expects a legacy PKCS#12 file.
umask 077
work=$(mktemp -d "${TMPDIR:-/private/tmp}/arke-codesign.XXXXXXXX")
keychain="$work/signing.keychain-db"
cleanup() {
    if [[ -f $keychain ]]; then
        security delete-keychain "$keychain"
    fi
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
password=$(/usr/bin/openssl rand -hex 32)
unpack() {
    /usr/bin/openssl pkcs12 -in "$(dirname "$0")/arke.p12" -passin "file:$unlock" -nodes "$@"
}
unpack -nokeys > "$work/cert.pem"
unpack -nocerts | /usr/bin/openssl pkcs12 -export -in "$work/cert.pem" -inkey /dev/stdin \
    -descert -passout "pass:$password" -out "$work/import.p12"
security create-keychain -p "$password" "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$work/import.p12" -k "$keychain" -x -T /usr/bin/codesign -P "$password"
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
codesign --force --keychain "$keychain" --sign "$identity" "$app"
codesign --verify --deep --strict -R="identifier \"local.arke.prototype\" and certificate leaf = H\"$identity\"" "$app"
