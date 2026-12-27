#!/bin/bash
# Use the upstream universal framework and its matching release tools.
set -euo pipefail
cd "$(dirname "$0")/.."
version=2.11.1
sha256=d1ab0b72bb04127d1bc3c530a65521a69399149c772d18937e4b5a18a73ade98
dest=".tools/Sparkle-$version"
if [[ ! -d "$dest/Sparkle.framework" ]]; then
    mkdir -p .tools
    archive=".tools/Sparkle-$version.tar.xz"
    curl -fLsS --retry 2 "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz" -o "$archive"
    echo "$sha256  $archive" | shasum -a 256 -c - >&2
    stage=$(mktemp -d .tools/sparkle.XXXXXXXX)
    tar -xf "$archive" -C "$stage"
    codesign --verify --deep --strict "$stage/Sparkle.framework"
    mv "$stage" "$dest"
fi
echo "$PWD/$dest"
