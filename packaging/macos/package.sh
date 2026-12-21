#!/bin/sh
# 生成 macOS 应用包 CEMCL.app 与 DMG 镜像，只能在 macOS 上运行。
#
# 依赖：Rust 工具链及 MACOS_TARGETS 中各目标（rustup target add ...）、Xcode 命令行工具。
# 环境变量：
#   VERSION                  覆盖版本，默认读取工作区 Cargo.toml
#   MACOS_TARGETS            构建目标，默认同时构建两种架构并用 lipo 合并为通用二进制
#   MACOSX_DEPLOYMENT_TARGET 最低系统版本，默认 11.0
#   MACOS_SIGN_IDENTITY      codesign 身份，默认 "-"（临时签名，未公证）
#   SKIP_BUILD=1             跳过 cargo build
#   CARGO_TARGET_DIR、DIST_DIR 同 Linux 脚本
set -eu

ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$ROOT"

if [ -z "${VERSION:-}" ]; then
    VERSION=$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
fi
[ -n "$VERSION" ] || { echo "error: cannot determine version" >&2; exit 1; }

MACOS_TARGETS=${MACOS_TARGETS:-aarch64-apple-darwin x86_64-apple-darwin}
MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-11.0}
export MACOSX_DEPLOYMENT_TARGET
SIGN_IDENTITY=${MACOS_SIGN_IDENTITY:--}
TARGET_DIR=${CARGO_TARGET_DIR:-target}
DIST_DIR=${DIST_DIR:-$ROOT/dist}

binaries=""
count=0
for target in $MACOS_TARGETS; do
    if [ "${SKIP_BUILD:-0}" != 1 ]; then
        cargo build --release -p app --bin cemcl --target "$target"
    fi
    binaries="$binaries $TARGET_DIR/$target/release/cemcl"
    count=$((count + 1))
done

if [ "$count" -gt 1 ]; then
    ARCH_LABEL=universal
else
    case $MACOS_TARGETS in
        aarch64*) ARCH_LABEL=arm64 ;;
        x86_64*) ARCH_LABEL=x64 ;;
        *) ARCH_LABEL=$MACOS_TARGETS ;;
    esac
fi

STAGE="$TARGET_DIR/package/macos"
APP="$STAGE/CEMCL.app"
rm -rf "$STAGE"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$DIST_DIR"

# shellcheck disable=SC2086 # binaries 是空格分隔的路径列表，路径来自 target 目录，不含空格。
lipo -create -output "$APP/Contents/MacOS/cemcl" $binaries
strip -x "$APP/Contents/MacOS/cemcl"

sed -e "s/@VERSION@/$VERSION/g" -e "s/@MIN_MACOS@/$MACOSX_DEPLOYMENT_TARGET/g" \
    packaging/macos/Info.plist > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# 由 512px 源图生成 icns；1024px 尺寸为放大结果。
ICONSET="$STAGE/cemcl.iconset"
mkdir -p "$ICONSET"
SRC_ICON=crates/frontend/res/pic/icon.png
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$SRC_ICON" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" "$SRC_ICON" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns -o "$APP/Contents/Resources/cemcl.icns" "$ICONSET"
cp LICENSE "$APP/Contents/Resources/LICENSE"

codesign --force --deep --sign "$SIGN_IDENTITY" "$APP"
codesign --verify --deep --strict "$APP"

DMG_ROOT="$STAGE/dmg"
mkdir -p "$DMG_ROOT"
cp -R "$APP" "$DMG_ROOT/"
ln -s /Applications "$DMG_ROOT/Applications"

DMG="$DIST_DIR/CEMCL-$VERSION-macos-$ARCH_LABEL.dmg"
rm -f "$DMG"
hdiutil create -volname "CEMCL $VERSION" -srcfolder "$DMG_ROOT" -fs HFS+ -format UDZO -ov "$DMG"

echo "Package written to $DMG"
