#!/bin/bash
# Validate the fresh feed and image before moving either into dist.
# If a static web root is mounted, switch its feed last. GitLab serializes publishers.
set -euo pipefail
source_dir=$1
out=$2
prefix=$3
feed="$source_dir/appcast.xml"
sign="${ARKE_SPARKLE_DIR:?}/bin/sign_update"
verify() {
    "$sign" --verify --ed-key-file "${ARKE_SPARKLE_KEY_FILE:?}" "$@"
}
version() {
    xmllint --xpath 'string(/rss/channel/item/*[local-name()="version"])' "$1"
}

verify "$feed"
build=$(version "$feed")
url=$(xmllint --xpath 'string(/rss/channel/item/enclosure/@url)' "$feed")
name=${url##*/}
if [[ $build != "${ARKE_BUILD_NUMBER:?}" || $url != "$prefix$name" || $name != Arke-*-"$build"-macOS-"$(uname -m)".dmg ]]; then
    echo "Unexpected Sparkle version or URL" >&2
    exit 1
fi
signature=$(xmllint --xpath 'string(/rss/channel/item/enclosure/@*[local-name()="edSignature"])' "$feed")
verify "$source_dir/$name" "$signature"
mkdir -p "$out"
mv "$source_dir/$name" "$out/"
mv "$feed" "$out/"
echo "Signed $out/appcast.xml for ${prefix}appcast.xml"

[[ -n ${ARKE_UPDATE_ROOT:-} ]] || exit 0
dest="$ARKE_UPDATE_ROOT/${ARKE_UPDATE_CHANNEL:-nightly}/$(uname -m)"
mkdir -p "$dest"
if [[ -f $dest/appcast.xml ]]; then
    verify "$dest/appcast.xml"
    previous=$(version "$dest/appcast.xml")
    if [[ ! $previous =~ ^[1-9][0-9]*$ || $previous -ge $build ]]; then
        echo "Refusing to replace build $previous with $build" >&2
        exit 1
    fi
fi
stage=$(mktemp -d "$dest/.publish.XXXXXX")
trap 'rm -rf "$stage"' EXIT
cp "$out/$name" "$out/appcast.xml" "$stage/"
verify "$stage/appcast.xml"
verify "$stage/$name" "$signature"
chmod 644 "$stage/$name" "$stage/appcast.xml"
mv "$stage/$name" "$dest/"
mv "$stage/appcast.xml" "$dest/"
echo "Published ${prefix}appcast.xml (build $build)"
