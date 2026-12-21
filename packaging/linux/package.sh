#!/bin/sh
# 生成 Linux 安装包：deb、rpm 与 Arch（.pkg.tar.zst）。
#
# 依赖：Rust 工具链、nfpm、strip（binutils）。
# 环境变量：
#   VERSION          覆盖包版本，默认读取工作区 Cargo.toml
#   PACKAGERS        要生成的格式，默认 "deb rpm archlinux"
#   SKIP_BUILD=1     跳过 cargo build，直接使用已有的 release 二进制
#   CARGO_TARGET_DIR 与 cargo 相同
#   DIST_DIR         输出目录，默认 <仓库>/dist
set -eu

ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$ROOT"

if [ -z "${VERSION:-}" ]; then
    # 工作区版本是根 Cargo.toml 中第一条 version 字段（[workspace.package]）。
    VERSION=$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)
fi
[ -n "$VERSION" ] || { echo "error: cannot determine version" >&2; exit 1; }

case $(uname -m) in
    x86_64 | amd64) NFPM_ARCH=amd64 ;;
    aarch64 | arm64) NFPM_ARCH=arm64 ;;
    *) echo "error: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac

TARGET_DIR=${CARGO_TARGET_DIR:-target}
DIST_DIR=${DIST_DIR:-$ROOT/dist}
PACKAGERS=${PACKAGERS:-deb rpm archlinux}

command -v nfpm >/dev/null 2>&1 || {
    echo "error: nfpm not found, see https://nfpm.goreleaser.com/install/" >&2
    exit 1
}

if [ "${SKIP_BUILD:-0}" != 1 ]; then
    cargo build --release -p app --bin cemcl
fi

# 在暂存目录剥离符号，避免修改 cargo 的产物和 release 配置。
# nfpm.yaml 不展开 contents 路径，暂存目录固定为仓库下的 target/package/linux。
STAGE="$ROOT/target/package/linux"
rm -rf "$STAGE"
mkdir -p "$STAGE" "$DIST_DIR"
cp "$TARGET_DIR/release/cemcl" "$STAGE/cemcl"
strip "$STAGE/cemcl"

export VERSION NFPM_ARCH

for packager in $PACKAGERS; do
    nfpm package --config packaging/linux/nfpm.yaml --packager "$packager" --target "$DIST_DIR/"
done

echo "Packages written to $DIST_DIR"
