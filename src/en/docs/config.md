# Configuration Files

At startup, CEMCL switches to `~/.cemcl` under the user home directory. The launcher configuration files below are resolved relative to that directory. Game files, saves, and isolated instances reside under `game_path` from `config.json` (default `.minecraft`).

## account.json

Account configuration file.

```json
{
    "accounts": [
        {
            "account_type": "Legacy",
            "access_token": "",
            "expires_at": 0,
            "token": "xxx",
            "uuid": "xxx",
            "user_name": "Steve"
        },
        {
            "account_type": "msa",
            "access_token": "xxx",
            "expires_at": 1766000000,
            "token": "xxx",
            "uuid": "xxx",
            "user_name": "Alex"
        }
    ],
    "current": 0
}
```

1. `current`: Active account index.
2. `account_type`: Login method (`"Legacy"`, `"msa"`, or `"Other"`).
3. `access_token`: Cached Microsoft access token (default empty string). Used as fallback if refresh fails before expiry.
4. `expires_at`: Expiry timestamp for `access_token` in Unix seconds (default `0`).
5. `token`: Refresh token.
6. `uuid`: User UUID. Offline accounts must use a valid UUID format and should not be changed arbitrarily.
7. `user_name`: Username.

Cached avatars reside at `~/.cemcl/avatar/<uuid>.png`.

## config.json

Global configuration file. Missing or invalid fields log a warning and fall back to defaults (`concurrency` minimum `1`).

```json
{
    "assets_source": "https://resources.download.minecraft.net",
    "close_after_launch": false,
    "concurrency": 10,
    "fabric_source": "https://maven.fabricmc.net",
    "forge_source": "https://files.minecraftforge.net",
    "game_path": ".minecraft",
    "game_source": "https://piston-meta.mojang.com",
    "height": 600,
    "libraries_source": "https://libraries.minecraft.net",
    "neoforge_source": "https://maven.neoforged.net/releases",
    "progress_mode": "BySize",
    "width": 800,
    "wrapper": "",
    "xms": "1G",
    "xmx": "2G"
}
```

1. `close_after_launch`: Close the launcher after launching the game (default `false`).
2. `concurrency`: Maximum download concurrency (default `10`, minimum `1`).
3. `..._source`: Download source URLs (`assets`, `fabric`, `forge`, `neoforge`, `game`, `libraries`).
4. `game_path`: Game root directory (default `.minecraft`).
5. `height` / `width`: Default window height and width (default `600` / `800`).
6. `progress_mode`: Progress display mode: `BySize`, `ByNumber`, or `Both` (default `BySize`).
7. `wrapper`: Default launch wrapper (default empty string).
8. `xms` / `xmx`: Minimum and maximum JVM memory, e.g., `1024M` or `2G` (default `1G` / `2G`).

`java_path` from older releases has been removed; see [java.json](#java-json).

## java.json

Java installation list configuration file.

```json
{
    "default": 0,
    "java_list": [
        "/usr/lib/jvm/java-21-openjdk",
        "/usr/lib/jvm/java-17-openjdk"
    ]
}
```

1. `java_list`: Java home directories containing `bin/java` (`bin/java.exe` on Windows), sorted by version descending.
2. `default`: Default Java index; `null` or missing means unset.
3. At startup, CEMCL scans `JAVA_HOME`, `PATH`, and common directories, canonicalizes symlinks to deduplicate, and drops invalid paths; `default` and `java_index` values in `versions.json` are remapped by path when the list changes.

## versions.json

Game versions and instances configuration file. CEMCL also writes `launcher_profiles.json`, but only reads `versions.json`.

```json
{
    "current": 0,
    "versions": {
        "1.21.1": {
            "version": "1.21.1",
            "loader_profile": "fabric-loader-0.16.10-1.21.1",
            "game_type": "release",
            "description": "Default instance",
            "game_args": [],
            "jvm_args": [],
            "java_index": 0,
            "separated": true,
            "height": 720,
            "width": 1280,
            "wrapper": "",
            "xms": "2G",
            "xmx": "4G"
        },
        "1.21.1/FabricModded": {
            "instance_id": "FabricModded",
            "version": "1.21.1",
            "separated": true,
            "xmx": "6G"
        }
    }
}
```

1. `current`: Active entry index (sorted by key).
2. `versions` keys: `<version>` for default instances, `<version>/<instance_id>` for custom instances.
3. `version`: Stable version group name (matching `versions/<version>`).
4. `instance_id`: Custom instance name; missing or `null` indicates a default instance.
5. `loader_profile`: Optional active loader profile ID bound to the version group. Switch-only profile directories contain a `.cemcl-loader` marker.
6. `game_type`: `release`, `snapshot`, `old_alpha`, or `old_beta`; defaults to the version JSON `type` when omitted.
7. `description`: Notes.
8. `game_args` / `jvm_args`: Custom game and JVM launch arguments.
9. `java_index`: Index into `java.json` (`0` is valid); missing or `null` means unset. During initialization, minimum requirements are resolved via `inheritsFrom` and auto-matched.
10. `separated`: Version isolation. Always `true` for custom instances; setting `false` on a default instance hides custom instances without deleting data.
11. `height`, `width`, `wrapper`, `xms`, `xmx`: Same as in `config.json`.

**Directory Mapping**

- Non-isolated default instance: `<game_path>`
- Isolated default instance: `<game_path>/versions/<version>`
- Custom instance: `<game_path>/instances/<version>/<instance_id>`

**Inheritance and Startup Reconciliation**

- Missing, `null`, or empty fields (`0`/empty string/empty list) on a default instance follow `config.json`; unset fields on a custom instance inherit from its default instance, then `config.json`. Fields equal to the parent default are omitted on save.
- At startup, entries are reconciled against `<game_path>/versions`: invalid entries are removed, newly discovered physical versions are added (skipping `.cemcl-loader` directories), legacy flat `instances/<name>` directories are migrated, and `current` is re-anchored.
