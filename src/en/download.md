# Download
**It is strongly recommended to build CEMCL from the latest source code.**

## Release

### v0.4.0

#### ChangeLog
1. Added a resource download page with search, filtering, and downloads for mods, modpacks, and shaders.
2. Added support for Quilt and NeoForge loaders.
3. New animated UI and page routing, with a more prominent primary action.
4. Improved error dialogs, download progress, and performance.
5. Improved Java list and version selection, including per-game Java settings.
6. Fixed duplicate download tasks, file verification, and several UI issues.
7. Upgraded to the Skia renderer and updated dependencies.

**Download Links:** [Linux](https://github.com/a2559fb/CEMCL/releases/download/v0.4.0/cemcl-0.4.0-linux-x86_64) |
[macOS](https://github.com/a2559fb/CEMCL/releases/download/v0.4.0/cemcl-0.4.0-macos-arm64) |
[Windows](https://github.com/a2559fb/CEMCL/releases/download/v0.4.0/cemcl-0.4.0-windows-x86_64.exe)

## GitHub CI
Get it in [GitHub Actions](https://github.com/a2559fb/CEMCL/actions).

## Build
1. Install Rust
2. Clone this repository
   ```sh
   git clone https://github.com/a2559fb/CEMCL.git
   ```
3. Build
   ```sh
   # Build Debug
   cargo build
   # Build Release
   cargo build --release
   ```
