#!/bin/bash
# Build a signed Sparkle update for this project's GitLab Generic Package Registry.
set -euo pipefail
cd "$(dirname "$0")/../.."
source packaging/macos/registry.sh
case "${1:-}" in
    --publish) : "${CI_JOB_TOKEN:?Publishing requires a GitLab CI job token}" ;;
    "") ;;
    *) echo "Usage: $0 [--publish]" >&2; exit 2 ;;
esac
if [[ ! ${ARKE_SPARKLE_PUBLIC_KEY:-} =~ ^[a-zA-Z0-9+/]{43}=$ ]]; then
    echo "ARKE_SPARKLE_PUBLIC_KEY must contain a Sparkle public key" >&2
    exit 2
fi
if [[ ! -s ${ARKE_SPARKLE_KEY_FILE:-} ]]; then
    echo "ARKE_SPARKLE_KEY_FILE must point to a Sparkle private key file" >&2
    exit 2
fi

export ARKE_SPARKLE_DIR
ARKE_SPARKLE_DIR=$(packaging/macos/sparkle.sh)
out="$PWD/dist/updates/$channel/$arch"
mkdir -p "$out"
stage=$(mktemp -d "$out/.stage.XXXXXX")
trap 'rm -rf "$stage"' EXIT

ARKE_DMG_DIR="$stage" ARKE_CHANNEL="$channel" packaging/macos/dmg.sh
"$ARKE_SPARKLE_DIR/bin/generate_appcast" --ed-key-file "$ARKE_SPARKLE_KEY_FILE" \
    --download-url-prefix "$prefix" "$stage"
packaging/macos/publish.sh "$stage" "$out" "$@"
