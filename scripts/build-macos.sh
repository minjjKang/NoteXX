#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
check=false
install=false
package=false
dmg=false
for arg in "$@"; do
    case "$arg" in
        --check) check=true ;;
        --install) install=true ;;
        --dmg) dmg=true ;;
        --package) package=true; dmg=true ;;
        *) echo "Usage: $0 [--check] [--install] [--dmg] [--package]" >&2; exit 2 ;;
    esac
done
if pgrep -x NoteXX >/dev/null; then
    echo 'NoteXX에서 작업을 저장한 후 ⌘Q로 종료해 주세요.' >&2
    exit 1
fi
if ! command -v cargo >/dev/null && [[ -x .tools/cargo/bin/cargo ]]; then
    export CARGO_HOME="$PWD/.tools/cargo" RUSTUP_HOME="$PWD/.tools/rustup"
    export PATH="$CARGO_HOME/bin:$PATH"
fi
export MACOSX_DEPLOYMENT_TARGET=13.0 CARGO_TARGET_DIR="$PWD/target"
unset NOTEXX_SPARKLE_DIR
if $check; then
    cargo fmt --all -- --check
    cargo clippy --all-targets --locked -- -D warnings
    cargo test --locked
    cargo run --locked -- --headless-test
fi
NOTEXX_SPARKLE_DIR=$(scripts/sparkle.sh)
export NOTEXX_SPARKLE_DIR
cargo build --release --locked
arch=$(uname -m)
version=$(awk -F '"' '/^version =/ {print $2; exit}' Cargo.toml)
app=dist/NoteXX.app
icons=target/NoteXX.iconset
mkdir -p "$icons"
sips -s format png -z 1024 1024 assets/notexx.svg --out target/NoteXX-note.png >/dev/null
xcrun swift scripts/macos-icon.swift target/NoteXX-note.png target/NoteXX.png
for n in 16 32 128 256 512; do
    for scale in 1 2; do
        pixels=$((n * scale))
        suffix=''
        if [[ "$scale" == 2 ]]; then suffix='@2x'; fi
        sips -z "$pixels" "$pixels" target/NoteXX.png --out "$icons/icon_${n}x${n}$suffix.png" >/dev/null
    done
done
rm -rf "$app"
mkdir -p "$app/Contents"/{MacOS,Resources,Frameworks}
ditto "$NOTEXX_SPARKLE_DIR/Sparkle.framework" "$app/Contents/Frameworks/Sparkle.framework"
cp "$NOTEXX_SPARKLE_DIR/LICENSE" "$app/Contents/Resources/Sparkle-LICENSE.txt"
iconutil -c icns "$icons" -o "$app/Contents/Resources/NoteXX.icns"
sed "s/>VERSION</>$version</g;s/-ARCH.xml/-$arch.xml/" assets/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
cp target/release/NoteXX "$app/Contents/MacOS/"
cp THIRD-PARTY-NOTICES.txt docs/macos.md "$app/Contents/Resources/"
plugin="$app/Contents/PlugIns/NoteXX.docktileplugin"
mkdir -p "$plugin/Contents/MacOS"
sed "s/>VERSION</>$version</g" assets/DockTile.plist > "$plugin/Contents/Info.plist"
plutil -lint "$plugin/Contents/Info.plist"
xcrun clang -fobjc-arc -bundle -O2 -Wall -Werror -framework AppKit src/macos/DockTile.m \
    -o "$plugin/Contents/MacOS/NoteXXDockTile"
codesign --force --sign - "$plugin"
codesign --force --sign - "$app"
codesign --verify --deep --strict --verbose "$app"
if $check; then
    xcrun swift scripts/verify-dock.swift "$app"
fi
if $dmg; then
    scripts/package-dmg.sh "$app" "dist/NoteXX-$version-macos-$arch.dmg"
fi
if $package; then
    account=com.github.minjjKang.NoteXX
    bin="$NOTEXX_SPARKLE_DIR/bin"
    key=$("$bin/generate_keys" --account "$account" -p)
    [[ "$key" == "$(plutil -extract SUPublicEDKey raw "$app/Contents/Info.plist")" ]] || {
        echo '앱의 업데이트 서명 키와 키체인의 키가 다릅니다.' >&2
        exit 1
    }
    feed="appcast-macos-$arch.xml"
    archive="NoteXX-$version-macos-$arch.zip"
    stage=$(mktemp -d target/appcast.XXXXXXXX)
    ditto -c -k --sequesterRsrc --keepParent "$app" "$stage/$archive"
    "$bin/generate_appcast" --account "$account" --download-url-prefix \
        "https://github.com/minjjKang/NoteXX/releases/download/v$version/" -o "$stage/$feed" "$stage"
    xcrun swift scripts/verify-update.swift "$key" "$stage/$feed" "$stage/$archive" \
        "https://github.com/minjjKang/NoteXX/releases/download/v$version/$archive"
    mv "$stage/$feed" "$stage/$archive" dist/
    rmdir "$stage"
fi
if $install; then
    dest=/Applications/NoteXX.app
    if [[ -e "$dest" ]]; then
        id=$(plutil -extract CFBundleIdentifier raw "$dest/Contents/Info.plist")
        [[ "$id" == com.github.minjjKang.NoteXX ]] || { echo "다른 앱이 $dest 위치에 있습니다." >&2; exit 1; }
    fi
    stage=$(mktemp -d /Applications/.notexx.XXXXXXXX)
    ditto "$app" "$stage/NoteXX.app"
    codesign --verify --strict "$stage/NoteXX.app"
    if [[ -e "$dest" ]]; then mv "$dest" "$stage/previous.app"; fi
    if ! mv "$stage/NoteXX.app" "$dest"; then
        if [[ -e "$stage/previous.app" ]]; then mv "$stage/previous.app" "$dest"; fi
        exit 1
    fi
    rm -rf "$stage"
    echo "설치 완료  $dest"
fi
