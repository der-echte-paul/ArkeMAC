#!/bin/bash
# Fetch the pinned Sparkle SDK and print its absolute path for build.sh and CI.
set -euo pipefail
cd "$(dirname "$0")/../.."
version=2.11.1
digest=d1ab0b72bb04127d1bc3c530a65521a69399149c772d18937e4b5a18a73ade98
sdk="$PWD/target/arke-sparkle/$version"
archive="Sparkle-$version.tar.xz"
mkdir -p "$sdk"
cd "$sdk"
if [[ ! -f $archive ]]; then
    curl --fail --location --proto '=https' --retry 3 \
        "https://github.com/sparkle-project/Sparkle/releases/download/$version/$archive" \
        -o "$archive.part"
    mv "$archive.part" "$archive"
fi
echo "$digest  $archive" | shasum -a 256 -c - >&2
tar -xf "$archive" Sparkle.framework bin LICENSE
echo "$sdk"
