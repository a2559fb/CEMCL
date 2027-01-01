# Changelog

Language: [简体中文](CHANGELOG.md) | English

## Unreleased

- Refined Settings, instance settings, Add Account, Java, and Game Logs UI: grouped forms with aligned section cards, disclosed custom mirror URLs only when Custom is active, added an Apply button for proxy, paired memory and window-size fields with a compact RAM recommendation bar, made About scrollable with a unified update card, switched Add Account to a segmented control, carded Java add/download subpages with pinned action bars, and added empty/disabled states to the log window
- Sped up Java detection at startup and window display on Linux. Closing the main window no longer waits for the PATH probe or open dialogs

- Refined instance and content management UI: keep direct buttons for adding, deleting versions, switching loaders, and refreshing, with Delete version aligned to the version title; instance and file rows use centered tooltipped dropdown chevrons and whole-row right-click menus, add card spacing, and open compact-width menus; the file enabled-state pill toggles directly while opening its menu; moved the game logs entry from Home to Settings > General
- Added multi-instance and content management: group multiple isolated instances by version with create, duplicate, rename, delete, custom icons, quick folder opening, and same-family loader switching; preserve private saves on deletion; enable, disable, and remove mods, shaderpacks, and resourcepacks (`.zip` files and folders) per instance
- Added automatic modpack installation and multi-source dependency resolution: import local or downloaded Modrinth `.mrpack` and CurseForge `.zip` modpacks to create isolated instances, install loaders, extract overrides, and fetch mods automatically; resolve required mod dependencies during resource downloads and fall back to CurseForge fingerprint matching when a mod is unknown on Modrinth
- Improved downloading and networking: added Official / BMCLAPI mirror presets and mirrored version manifests, loader metadata, and `asset_index_url`; added exponential backoff retries for timeouts, connection resets, and `5xx`/`429` responses with automatic fallback to official sources; added global HTTP / SOCKS5 proxy support
- Added external login and credential hardening: added `authlib-injector` (Yggdrasil) authentication with multi-profile selection; masked/hid tokens by default in the account editor and stored Microsoft/external tokens via OS keychains (Linux Secret Service / macOS Keychain / Windows DPAPI) with restricted-permission file fallback
- Added automatic compatible Java downloads from Adoptium / Zulu with checksum verification and safe extraction into the launcher-managed runtimes directory
- Added a live game log window and native file/folder dialogs: stream logs into a separate window with search, level filtering, clear, and export; wired native OS pickers for game directory, Java path, custom icons, modpack archives, and log exports
- Improved settings linkage, validation, update checks, and CI: reload the version list immediately when `game_path` changes; validate `xms`/`xmx` with system-RAM recommendations; added GitHub Releases update checking in Settings; added `cargo fmt --all -- --check` and `cargo test --workspace` to CI
- Improved game launching and process monitoring: made pre-launch downloads non-blocking, added running state and stop controls, and showed crash logs on abnormal exit
- Improved Microsoft login and startup resilience: display OAuth device code and URL in-app with background polling and cancel support, cache access tokens with offline fallback, and fall back to defaults with an error dialog on invalid config or initialization failures
- Improved Java detection and version matching: expanded cross-platform directory and official launcher runtime scanning, preferred exact major version matching while protecting legacy Java 8 versions, and inferred requirements along loader inheritance chains
- Replaced the application icon with a new vector design
- Added cross-platform installer packaging and release workflows (Linux deb/rpm/Arch, macOS DMG, Windows installer) plus automated Nightly pre-releases from `main`
- Standardized error handling across crates and fixed several bugs

## [v0.4.0](https://github.com/a2559fb/CEMCL/releases/tag/v0.4.0) - 2026-12-19

- Added a resource download page with search, filtering, and downloads for mods, modpacks, and shaders
- Added support for Quilt and NeoForge loaders
- Introduced a new animated UI and page routing, with improved error dialogs, download progress, and performance
- Improved the Java list and version selection, including per-game Java settings
- Fixed duplicate download tasks, file verification, and several UI issues
- Upgraded to the Skia renderer and updated dependencies

## [v0.3.1](https://github.com/a2559fb/CEMCL/releases/tag/v0.3.1) - 2026-10-09

- Added a Java Manager to manage installed Java runtimes, auto-detect system Java on first launch, and check compatibility per Minecraft version
- Improved the Download Manager with separate unfinished and finished queues, configurable progress display (by size, count, or both), and a Forge download progress dialog
- Improved the Account Manager to generate, cache, and display skin-head avatars, and default offline usernames to default skin names
- Replaced the system window frame with a custom-drawn title bar
- Fixed redundant extraction of native libraries
- Added SHA-1 hash verification after downloads and before launch
- Improved version configuration management
- Fixed minor bugs

## [v0.3.0](https://github.com/a2559fb/CEMCL/releases/tag/v0.3.0) - 2026-08-08

> This is an alpha release and has not been thoroughly tested.

- **Breaking Change**: Redesigned configuration file formats and moved per-version configs under `.cemcl`
- Built a new paged UI, including a redesigned Accounts page
- Added launch wrapper support
- Remembered the last selected account and game version
- Fixed minor bugs

## [v0.2.3](https://github.com/a2559fb/CEMCL/releases/tag/v0.2.3) - 2025-05-03

> This is an alpha release and has not been thoroughly tested.

- Added support for installing Forge
- Added partial support for Fabric
- Fixed multiple issues when launching Forge versions
- Improved the UI
- Fixed minor bugs

## [v0.2.2](https://github.com/a2559fb/CEMCL/releases/tag/v0.2.2) - 2025-02-23

> This is an alpha release and has not been thoroughly tested.

- Added a launch progress bar to replace the previous popup window
- Introduced a new downloader to replace the legacy download implementation (work in progress; GUI not yet functional)
- Added multi-language support on Windows and bundled locale files for all builds
- Restored support for custom launch arguments
- Added partial support for downloading Forge
- Hid the console window on Windows
- Switched the UI style to Fluent

## [v0.2.1](https://github.com/a2559fb/CEMCL/releases/tag/v0.2.1) - 2024-11-06

> Warning: This is an alpha release and has not been thoroughly tested.

Added

- Added online account login support
- Added partial multi-language support
- Added configurable download concurrency limits
- Added a warning dialog when initialization fails
- Added support for loading the Forge version list (downloading not yet supported)

Fixed

- Fixed an incorrect index when deleting a game
- Fixed index-out-of-bounds errors

Other

- Bundled required DLLs for Windows releases
- Improved logging

## [v0.2.0](https://github.com/a2559fb/CEMCL/releases/tag/v0.2.0) - 2024-09-28

> Warning: This is an alpha release and has not been thoroughly tested. Qt5 is required as the UI backend.

- Added vanilla Minecraft downloading with mirror support
- Added a popup window when launching Minecraft
- Added an application icon
- Enforced Qt as the UI backend
- Fixed failures when `.minecraft` does not exist
- Fixed native library extraction issues for certain versions
- Fixed `-cp` classpath argument formatting on Windows
- Fixed custom game configurations not being saved
- Fixed asset arguments for older Minecraft versions
- Improved the UI
- Removed built-in OptiFine download support

## [v0.1.1](https://github.com/a2559fb/CEMCL/releases/tag/v0.1.1) - 2024-08-28

> Warning: This is an alpha release with offline features only and has not been thoroughly tested.
>
> This is the final 0.1.x release. Upcoming work focuses on download features and may introduce breaking changes (such as `config.json` schema updates); no further 0.1.x bug-fix releases are planned. v0.1.x is not intended for production use.

- Fixed incomplete default configuration loading when `config.json` does not exist
- Fixed changes to `config.json` not being saved
- Fixed out-of-bounds index validation logic
- Fixed the game list not reloading after changing settings

## [v0.1.0](https://github.com/a2559fb/CEMCL/releases/tag/v0.1.0) - 2024-08-23

> Warning: This is an alpha release with offline features only and has not been thoroughly tested. Prebuilt artifacts from GitHub Actions may have UI rendering issues; building from source is recommended if possible.

- Launch Minecraft (including Forge and other modded installations) from `.minecraft` (automatic dependency downloading is not yet supported)
- Add and edit accounts (online accounts require manually entering the token and UUID)
- Edit game configurations (Java path, window size, JVM memory, and custom launch arguments) with version isolation support
