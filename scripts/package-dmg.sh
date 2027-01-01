#!/bin/bash
set -euo pipefail

app=${1:?NoteXX.app 경로가 필요합니다.}
output=${2:?DMG 출력 경로가 필요합니다.}
stage=$(mktemp -d "$(dirname "$output")/.notexx-dmg.XXXXXXXX")
mount="$stage/mount"
mounted=false
cleanup() {
    if $mounted; then
        hdiutil detach "$mount" || return 1
    fi
    rm -rf "$stage"
}
trap cleanup EXIT

root="$stage/root"
mkdir "$root" "$mount"
ditto "$app" "$root/NoteXX.app"
ln -s /Applications "$root/Applications"

image="$stage/NoteXX.dmg"
hdiutil create -volname NoteXX -fs HFS+ -format UDZO -srcfolder "$root" "$image"
hdiutil verify "$image"
hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$image"
mounted=true
[[ "$(readlink "$mount/Applications")" == /Applications ]]
codesign --verify --deep --strict --verbose "$mount/NoteXX.app"
hdiutil detach "$mount"
mounted=false
mv -f "$image" "$output"
echo "DMG 생성 완료  $output"
