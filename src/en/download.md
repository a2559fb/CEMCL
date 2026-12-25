# Download

## Latest Release

<ReleaseDownloads locale="en" channel="stable" />

<div class="download-notes">
  <p>macOS: macOS 11.0+ (Apple Silicon / Intel). Builds are ad-hoc signed and not notarized; if blocked on first launch, allow it in Privacy &amp; Security or run <code>xattr -cr /Applications/CEMCL.app</code>.</p>
  <p>Linux: Built on Ubuntu 22.04 for broad glibc compatibility.</p>
</div>

## GitHub CI

Development builds from `main`, not thoroughly tested. Previous artifacts are on [GitHub Actions](https://github.com/a2559fb/CEMCL/actions).

<ReleaseDownloads locale="en" channel="prerelease" />

## Build from Source

### 1. Prerequisites
- Stable [Rust](https://www.rust-lang.org/) toolchain
- Linux build dependencies (Debian / Ubuntu example):
  ```sh
  sudo apt-get update
  sudo apt-get install -y pkg-config libfontconfig1-dev libfreetype-dev \
    libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev
  ```

### 2. Compile
```sh
git clone https://github.com/a2559fb/CEMCL.git
cd CEMCL

# Debug
cargo build

# Release
cargo build --release
```

### 3. Packaging (Optional)
Outputs are written to `dist/`:
```sh
# Linux (deb, rpm, Arch; requires nfpm)
sh packaging/linux/package.sh

# macOS (DMG)
sh packaging/macos/package.sh

# Windows (installer; requires Inno Setup 6)
pwsh packaging/windows/package.ps1
```
