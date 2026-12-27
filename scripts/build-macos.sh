#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
check=false
install=false
package=false
for arg in "$@"; do
    case "$arg" in
        --check) check=true ;;
        --install) install=true ;;
        --package) package=true ;;
        *) echo "Usage: $0 [--check] [--install] [--package]" >&2; exit 2 ;;
    esac
done
ensure_stopped() {
    if ! pgrep -x 'NoteXX|NoteXX Pro' >/dev/null; then return; fi
    echo 'NoteXX에서 작업을 저장한 후 ⌘Q로 종료해 주세요.' >&2
    exit 1
}
ensure_stopped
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
account=com.github.minjjKang.NoteXX
names=("NoteXX" "NoteXX Pro")
ids=("$account" "$account.Pro")
build_app() {
    local index=$1 name=${names[$1]} variant=$2 asset=$3 feed=$4
    local app="dist/$name.app" icons="target/$variant.iconset"
    mkdir -p "$icons"
    sips -s format png -z 1024 1024 "$asset" --out "target/$variant.png" >/dev/null
    for n in 16 32 128 256 512; do
        for scale in 1 2; do
            pixels=$((n * scale))
            suffix=''
            if [[ "$scale" == 2 ]]; then suffix='@2x'; fi
            sips -z "$pixels" "$pixels" "target/$variant.png" --out "$icons/icon_${n}x${n}$suffix.png" >/dev/null
        done
    done
    rm -rf "$app"
    mkdir -p "$app/Contents"/{MacOS,Resources,Frameworks}
    ditto "$NOTEXX_SPARKLE_DIR/Sparkle.framework" "$app/Contents/Frameworks/Sparkle.framework"
    cp "$NOTEXX_SPARKLE_DIR/LICENSE" "$app/Contents/Resources/Sparkle-LICENSE.txt"
    iconutil -c icns "$icons" -o "$app/Contents/Resources/NoteXX.icns"
    local plist="$app/Contents/Info.plist"
    sed "s/>VERSION</>$version</g;s/appcast-macos-ARCH.xml/$feed/g" assets/Info.plist > "$plist"
    plutil -replace CFBundleIdentifier -string "${ids[$index]}" "$plist"
    plutil -replace CFBundleExecutable -string "$name" "$plist"
    plutil -replace CFBundleName -string "NoteXX $variant" "$plist"
    plutil -insert CFBundleDisplayName -string "NoteXX $variant" "$plist"
    if [[ "$variant" == Pro ]]; then
        # Only Light should be offered as an ordinary file editor.
        plutil -replace CFBundleDocumentTypes.0.LSHandlerRank -string None "$plist"
    fi
    plutil -lint "$plist"
    cp target/release/NoteXX "$app/Contents/MacOS/$name"
    cp THIRD-PARTY-NOTICES.txt docs/macos.md "$app/Contents/Resources/"
    codesign --force --sign - "$app"
    codesign --verify --deep --strict --verbose "$app"
}
light_feed="appcast-macos-$arch.xml"
pro_feed="appcast-macos-pro-$arch.xml"
build_app 0 Light assets/notexx.svg "$light_feed"
build_app 1 Pro assets/notexx-pro.svg "$pro_feed"

package_app() {
    local app="dist/${names[$1]}.app" feed=$2 archive=$3
    local stage
    stage=$(mktemp -d target/appcast.XXXXXXXX)
    ditto -c -k --sequesterRsrc --keepParent "$app" "$stage/$archive"
    "$bin/generate_appcast" --account "$account" --download-url-prefix \
        "https://github.com/minjjKang/NoteXX/releases/download/v$version/" -o "$stage/$feed" "$stage"
    xcrun swift scripts/verify-update.swift "$key" "$stage/$feed" "$stage/$archive" \
        "https://github.com/minjjKang/NoteXX/releases/download/v$version/$archive"
    mv "$stage/$feed" "$stage/$archive" dist/
    rmdir "$stage"
}
if $package; then
    bin="$NOTEXX_SPARKLE_DIR/bin"
    key=$("$bin/generate_keys" --account "$account" -p)
    [[ "$key" == "$(plutil -extract SUPublicEDKey raw assets/Info.plist)" ]] || {
        echo '앱의 업데이트 서명 키와 키체인의 키가 다릅니다.' >&2
        exit 1
    }
    package_app 0 "$light_feed" "NoteXX-$version-macos-$arch.zip"
    package_app 1 "$pro_feed" "NoteXX-Pro-$version-macos-$arch.zip"
fi

if $install; then
    for index in 0 1; do
        dest="/Applications/${names[$index]}.app"
        if [[ -e "$dest" ]]; then
            id=$(plutil -extract CFBundleIdentifier raw "$dest/Contents/Info.plist")
            [[ "$id" == "${ids[$index]}" ]] || { echo "다른 앱이 $dest 위치에 있습니다." >&2; exit 1; }
        fi
    done
    stage=$(mktemp -d /Applications/.notexx.XXXXXXXX)
    mkdir "$stage/previous"
    for name in "${names[@]}"; do
        ditto "dist/$name.app" "$stage/$name.app"
        codesign --verify --strict "$stage/$name.app"
    done
    ensure_stopped
    for name in "${names[@]}"; do
        dest="/Applications/$name.app"
        if { [[ -e "$dest" ]] && ! mv "$dest" "$stage/previous/"; } || ! mv "$stage/$name.app" "$dest"; then
            for prior in "${names[@]}"; do
                if [[ ! -e "$stage/$prior.app" ]]; then mv "/Applications/$prior.app" "$stage/"; fi
                if [[ -e "$stage/previous/$prior.app" ]]; then mv "$stage/previous/$prior.app" /Applications/; fi
            done
            exit 1
        fi
    done
    rm -rf "$stage"
    echo '설치 완료  /Applications/NoteXX.app · /Applications/NoteXX Pro.app'
fi
