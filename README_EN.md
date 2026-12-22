# CE Minecraft Launcher (CEMCL)
a2559fb's Minecraft: Java Edition Launcher

Language: [简体中文](README.md) | English

## Introduction
A Minecraft: Java Edition launcher using Rust and Slint.

## Instances and mods

1. Open a version card in **Games** and click **Add** to create and select an automatically named instance. To rename a custom instance, open **Edit**, change **Instance name**, and save. Mods and saves move with its directory. Names only need to be unique within a version. Home shows the version alone for the default instance and “Name (Version)” for others. The **Default** entry cannot be renamed. Unmodified settings follow that instance, then the global defaults. Only the default instance can turn isolation off. This temporarily hides the other instances without deleting their data.
2. Choose the target instance in **Resources** or put jars in `instances/<version>/<name>/mods/` under the game directory. Select the instance and refresh the list under **Manage** to enable, disable or delete files. Legacy non-isolated profiles still share the root `mods/` directory.
3. Select a jar and use **Install dependencies** to install missing required dependencies recursively, or **Update** to also update the selected mod and its requirements. Both send mod hashes from this instance to Modrinth, not the files. Unrecognized jars can still be managed locally. Resolve conflicts and disabled requirements before retrying.
4. Click **Switch loader** above the instance list and select another release of the same loader. CEMCL automatically installs it and switches the entire group after verification. Names and instance directories stay unchanged. Back up saves and check mod compatibility first. To run different loader versions side by side, install a separate version via **Games → Add**.
5. Only custom instances can be deleted individually under **Edit**. To remove a version, click **Delete version** above its instance list, check the version name, then click **Delete version and all instances**. This removes mods and settings for all its instances, including paused ones. Private saves are moved to the global `saves` folder, with number suffixes instead of overwriting name clashes. Shared game data is kept. Back up your files first.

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
Run `crates/frontend/update_tranlations.sh` to update the .po files.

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
