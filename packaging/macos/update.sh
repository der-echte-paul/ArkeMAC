#!/bin/bash
# Build a signed Sparkle update for this project's GitLab Generic Package Registry.
set -euo pipefail
cd "$(dirname "$0")/../.."
source packaging/macos/registry.sh
case "${1:-}" in
    --publish)
        [[ $api == https://gitlab.tomcom.de/api/v4 && $CI_PROJECT_ID == 665 ]] || {
            echo "Refusing to publish outside the Arke GitLab registry" >&2
            exit 2
        }
        : "${CI_JOB_TOKEN:?Publishing requires a GitLab CI job token}"
        : "${ARKE_CODESIGN_UNLOCK_FILE:?Refusing to publish an ad-hoc app}"
        ;;
    "") ;;
    *) echo "Usage: $0 [--publish]" >&2; exit 2 ;;
esac
# Keep the decrypted seed outside the checkout, the DMG and GitLab's artifacts.
# A separately supplied key pair still works for local tests and other forks.
if [[ -n ${ARKE_SPARKLE_UNLOCK_FILE:-} ]]; then
    export ARKE_SPARKLE_PUBLIC_KEY
    ARKE_SPARKLE_PUBLIC_KEY=$(cat packaging/macos/sparkle.pub)
elif [[ ! -s ${ARKE_SPARKLE_KEY_FILE:-} ]]; then
    echo "Set ARKE_SPARKLE_UNLOCK_FILE to the GitLab File variable for the encrypted key" >&2
    exit 2
fi
if [[ ! ${ARKE_SPARKLE_PUBLIC_KEY:-} =~ ^[a-zA-Z0-9+/]{43}=$ ]]; then
    echo "ARKE_SPARKLE_PUBLIC_KEY must contain a Sparkle public key" >&2
    exit 2
fi
export ARKE_SPARKLE_DIR
ARKE_SPARKLE_DIR=$(packaging/macos/sparkle.sh)
out="${ARKE_UPDATE_DIR:-$PWD/dist/updates}/$channel/$arch"
mkdir -p "$out"
stage=$(mktemp -d "$out/.stage.XXXXXX")
secret_dir=""
cleanup() {
    if [[ -n $secret_dir ]]; then
        rm -f "$secret_dir/sparkle.key"
        rmdir "$secret_dir"
    fi
    rm -rf "$stage"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP

ARKE_DMG_DIR="$stage" ARKE_CHANNEL="$channel" packaging/macos/dmg.sh
if [[ -n ${ARKE_SPARKLE_UNLOCK_FILE:-} ]]; then
    secret_dir=$(mktemp -d "${TMPDIR:-/private/tmp}/arke-sign.XXXXXXXX")
    export ARKE_SPARKLE_KEY_FILE="$secret_dir/sparkle.key"
    swift packaging/macos/sparkle-key.swift open "$ARKE_SPARKLE_UNLOCK_FILE" \
        packaging/macos/sparkle.pub packaging/macos/sparkle.key.enc "$ARKE_SPARKLE_KEY_FILE"
fi
"$ARKE_SPARKLE_DIR/bin/generate_appcast" --ed-key-file "$ARKE_SPARKLE_KEY_FILE" \
    --download-url-prefix "$prefix" "$stage"
packaging/macos/publish.sh "$stage" "$out" "$@"
