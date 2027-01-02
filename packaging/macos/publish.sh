#!/bin/bash
# Verify one freshly generated update, then optionally publish it. GitLab's
# macos-updates resource group serializes the read/check/write sequence.
set -euo pipefail
source "$(dirname "$0")/registry.sh"
source_dir=$1
out=$2
feed="$source_dir/appcast.xml"
verify() {
    "${ARKE_SPARKLE_DIR:?}/bin/sign_update" --verify --ed-key-file "${ARKE_SPARKLE_KEY_FILE:?}" "$@"
}
version() {
    xmllint --xpath 'string(/rss/channel/item/*[local-name()="version"])' "$1"
}

verify "$feed"
build=$(version "$feed")
url=$(xmllint --xpath 'string(/rss/channel/item/enclosure/@url)' "$feed")
name=${url##*/}
if [[ $build != "$ARKE_BUILD_NUMBER" || $url != "$prefix$name" ||
      $name != Arke-*-"$build"-macOS-"$arch".dmg ]]; then
    echo "Unexpected Sparkle version or URL" >&2
    exit 1
fi
signature=$(xmllint --xpath 'string(/rss/channel/item/enclosure/@*[local-name()="edSignature"])' "$feed")
verify "$source_dir/$name" "$signature"
mkdir -p "$out"
mv "$source_dir/$name" "$out/"
mv "$feed" "$out/"
echo "Signed $out/appcast.xml for $ARKE_FEED_URL"

[[ ${3:-} == --publish ]] || exit 0
: "${CI_JOB_TOKEN:?Publishing requires a GitLab CI job token}"
work=$(mktemp -d "$out/.registry.XXXXXX")
trap 'rm -rf "$work"' EXIT
request=(curl -q --silent --show-error --proto '=https' --connect-timeout 15 --max-time 600 --write-out '%{http_code}')
# Anonymous downloads may redirect to GitLab object storage. Never forward a
# job token to a redirect target or put one in a URL or command-line argument.
download() {
    "${request[@]}" --location --retry 2 --header 'Cache-Control: no-cache' --output "$work/${1##*/}" "$1"
}
upload() {
    local status
    status=$(printf 'JOB-TOKEN: %s\n' "$CI_JOB_TOKEN" | "${request[@]}" \
        --header @- --upload-file "$1" --output /dev/null "$2")
    if [[ $status != 201 ]]; then
        echo "GitLab upload failed (HTTP $status) for $2. Check package permissions and Generic duplicates." >&2
        exit 1
    fi
    status=$(download "$2")
    if [[ $status != 200 ]] || ! cmp -s "$1" "$work/${2##*/}"; then
        echo "Anonymous download failed or differs (HTTP $status) for $2. Check public package access." >&2
        exit 1
    fi
}

status=$(download "$ARKE_FEED_URL")
case "$status" in
    404) ;; # First publication for this channel and architecture.
    200)
        verify "$work/appcast.xml"
        previous=$(version "$work/appcast.xml")
        if [[ ! $previous =~ ^[1-9][0-9]*$ || $previous -ge $build ]]; then
            echo "Refusing to replace build $previous with $build" >&2
            exit 1
        fi
        ;;
    *) echo "Cannot read current Sparkle feed (HTTP $status). Check anonymous package access." >&2; exit 1 ;;
esac

# Advertise an update only after the entire DMG is publicly downloadable.
upload "$out/$name" "$prefix$name"
upload "$out/appcast.xml" "$ARKE_FEED_URL"
echo "Published $ARKE_FEED_URL (build $build)"
# Keep manual downloads separate from the immutable DMG referenced by Sparkle.
installer="$api/projects/$CI_PROJECT_ID/packages/generic/installers/1.0.0/latest/$channel/macos-$arch/Arke.dmg"
upload "$out/$name" "$installer"
echo "Installer $installer"
