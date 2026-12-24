#!/bin/bash
# Build one self-contained, signed Sparkle feed. Never mix old build artifacts into it.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${ARKE_UPDATE_BASE_URL:?Set the HTTPS base URL for Sparkle}"
base=${ARKE_UPDATE_BASE_URL%/}
channel=${ARKE_UPDATE_CHANNEL:-nightly}
arch=$(uname -m)
if [[ ! $base =~ ^https://[a-zA-Z0-9.-]+(:[0-9]+)?(/[a-zA-Z0-9._~-]+)*$ ||
      ! $channel =~ ^(stable|nightly)$ ||
      ! ${ARKE_BUILD_NUMBER:-} =~ ^[1-9][0-9]*$ ||
      ! ${ARKE_SPARKLE_PUBLIC_KEY:-} =~ ^[a-zA-Z0-9+/]{43}=$ ]]; then
    echo "Expected an HTTPS base URL, stable/nightly channel, positive build number and Sparkle public key" >&2
    exit 2
fi
if [[ -n ${ARKE_UPDATE_ROOT:-} && ( $ARKE_UPDATE_ROOT != /* || ! -d $ARKE_UPDATE_ROOT ) ]]; then
    echo "ARKE_UPDATE_ROOT must be an existing absolute directory on the runner" >&2
    exit 2
fi
if [[ ! -s ${ARKE_SPARKLE_KEY_FILE:-} ]]; then
    echo "ARKE_SPARKLE_KEY_FILE must point to a Sparkle private key file" >&2
    exit 2
fi

export ARKE_SPARKLE_DIR
ARKE_SPARKLE_DIR=$(packaging/macos/sparkle.sh)
prefix="$base/$channel/$arch/"
export ARKE_FEED_URL="${prefix}appcast.xml"
out="$PWD/dist/updates/$channel/$arch"
mkdir -p "$out"
stage=$(mktemp -d "$out/.stage.XXXXXX")
trap 'rm -rf "$stage"' EXIT

ARKE_DMG_DIR="$stage" packaging/macos/dmg.sh
bin="$ARKE_SPARKLE_DIR/bin"
"$bin/generate_appcast" --ed-key-file "$ARKE_SPARKLE_KEY_FILE" \
    --download-url-prefix "$prefix" "$stage"
packaging/macos/publish.sh "$stage" "$out" "$prefix"
