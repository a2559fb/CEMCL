# CE Minecraft Launcher (CEMCL)
a2559fb's Minecraft: Java Edition Launcher

Language: [简体中文](README.md) | English

## Introduction
A Minecraft: Java Edition launcher using Rust and Slint.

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
4. Build installers (optional, output in `dist/`)
   ```sh
   # Linux: deb, rpm and Arch packages, requires nfpm
   sh packaging/linux/package.sh
   # macOS: DMG
   sh packaging/macos/package.sh
   # Windows: installer, requires Inno Setup 6
   pwsh packaging/windows/package.ps1
   ```
   Pushing a `v*` tag makes GitHub Actions build all installers and create a draft release.

## Documents
[Documents](https://a2559fb.github.io/CEMCL/en/docs)

## Translating
Run `crates/frontend/update_translations.sh` to update the .po files.

## Roadmap
1. Basic functions (v0.1.x and v0.2.x) (completed)
2. Better UI and function (v0.3.x) (developing)
3. More modules

## Credits
1. [BMCLAPI2](https://bmclapidoc.bangbang93.com/): Forge downloading
2. [base64](https://crates.io/crates/base64): skin data decoding
3. [clipboard](https://crates.io/crates/clipboard): clipboard
4. [env_logger](https://crates.io/crates/env_logger): logs
5. [futures](https://crates.io/crates/futures): async
6. [log](https://crates.io/crates/log): logs
7. [png](https://crates.io/crates/png): skin texture decoding
8. [reqwest](https://crates.io/crates/reqwest): downloading
9. [serde_json](https://crates.io/crates/serde_json): JSON parsing
10. [sha1](https://crates.io/crates/sha1): file hash verification
11. [slint](https://crates.io/crates/slint): GUI framework
12. [tokio](https://crates.io/crates/tokio): async
13. [uuid](https://crates.io/crates/uuid): UUID generating
14. [webbrowser](https://crates.io/crates/webbrowser): opening web browser
15. [zip](https://crates.io/crates/zip): decompressing
16. [Modrinth](https://modrinth.com/): mod, modpack and shader metadata and files
17. [MCIM](https://www.mcimirror.top/): Modrinth and CurseForge mirror

## License
Apache License 2.0
