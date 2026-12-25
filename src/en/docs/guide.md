# User Guide

## Accounts

- **Microsoft Account**: Sign in via device code; cached sessions allow offline launch while valid.
- **Offline Account**: Custom username and UUID. Changing an existing offline UUID may mismatch saved player data.
- **Avatars**: Online avatars refresh and cache in the background.

## Games & Multi-Instance

### Installation & Loaders
Open **Games → Add**, select a version and loader (Vanilla, Fabric, Quilt, Forge, or NeoForge), and install.

### Multi-Instance Management
- Open a version card to view its instances and add new automatically named ones.
- Rename custom instances under **Edit** (mods and saves move together). The **Default** entry cannot be renamed.
- **Inheritance**: Custom Instance → Default Instance → Global Defaults.
- **Isolation**: Only the default instance can disable isolation; custom instances are hidden without deleting data.

### Switching Loaders
Click **Switch loader** above the instance list to switch the group to another release of the same loader family without renaming directories. Back up saves and check mod compatibility first.

### Deleting Instances & Versions
- Delete custom instances under **Edit**; default instances cannot be deleted individually.
- Remove a version group via **Delete version** after confirming its name; referenced versions are protected.
- Private saves move automatically to the root `saves/` folder with numeric suffixes on clashes.

## Resources & Mods

### Resource Downloads
Search and download **Mods**, **Shaders**, and **Modpacks** from Modrinth, MCIM, or CurseForge (MCIM proxy) into `mods/`, `shaderpacks/`, or `modpacks/`.

::: info Note
Modpacks are currently downloaded as archives only; automatic installation is not yet supported.
:::

### Mod Management
Manage `.jar` and `.jar.disabled` files inside `mods/` under **Manage**:

- Enable, disable, and delete files.
- **Install dependencies**: Install missing required dependencies for the selected mod.
- **Update**: Update the selected mod and its required dependencies.
- Both actions send only file hashes to Modrinth, never the jar files. Resolve conflicts or disabled requirements before retrying.

::: tip Note
Non-isolated default instances share the root `mods/` directory across other non-isolated versions.
:::

## Java Management

CEMCL auto-detects system Java, removes invalid or duplicate entries, and supports manual paths and a default selection. Compatible Java runtimes are matched automatically per game version and can be overridden per instance.

## Downloads & Launch

- Pause, resume, or cancel downloads; display progress by size, count, or both.
- Configure concurrency and download sources, with integrity verification after download and before launch.
- Supports wrappers, JVM memory limits, custom launch arguments, and crash log dialogs on abnormal exit.
