# 配置文件说明

启动时 CEMCL 切换至用户主目录下的 `~/.cemcl`，以下启动器配置文件均相对于该目录解析。游戏文件、存档与隔离实例位于 `config.json` 中 `game_path` 指定的目录（默认 `.minecraft`）。

## account.json

账号配置文件。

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

1. `current`：当前账号索引。
2. `account_type`：登录方式（`"Legacy"`、`"msa"` 或 `"Other"`）。
3. `access_token`：正版账号缓存的访问令牌（默认为空）。刷新失败且未过期时回退使用。
4. `expires_at`：`access_token` 过期时间戳（Unix 秒，默认 `0`）。
5. `token`：刷新令牌（refresh token）。
6. `uuid`：用户 UUID。离线账号须符合 UUID 格式，且不应随意更改。
7. `user_name`：用户名。

头像缓存位于 `~/.cemcl/avatar/<uuid>.png`。

## config.json

全局配置文件。字段缺失或无效时记录警告并回退默认值（`concurrency` 最小为 `1`）。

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

1. `close_after_launch`：启动游戏后是否关闭启动器（默认 `false`）。
2. `concurrency`：最大下载并发数（默认 `10`，最小 `1`）。
3. `..._source`：下载源地址（`assets`、`fabric`、`forge`、`neoforge`、`game`、`libraries`）。
4. `game_path`：游戏根目录（默认 `.minecraft`）。
5. `height` / `width`：默认窗口高度与宽度（默认 `600` / `800`）。
6. `progress_mode`：下载进度显示方式：`BySize`、`ByNumber` 或 `Both`（默认 `BySize`）。
7. `wrapper`：默认启动封装器（默认空字符串）。
8. `xms` / `xmx`：JVM 最小与最大内存，如 `1024M`、`2G`（默认 `1G` / `2G`）。

旧版本 `java_path` 已移除，改由 [java.json](#java-json) 管理。

## java.json

Java 安装列表配置文件。

```json
{
    "default": 0,
    "java_list": [
        "/usr/lib/jvm/java-21-openjdk",
        "/usr/lib/jvm/java-17-openjdk"
    ]
}
```

1. `java_list`：Java 安装目录（`java.home`）列表，须含 `bin/java`（Windows 为 `bin/java.exe`），按版本降序排列。
2. `default`：默认 Java 索引；`null` 或缺失表示未选择。
3. 启动时自动探测 `JAVA_HOME`、`PATH` 及常见目录，规范化路径去重并移除失效项；列表变更后按路径自动重映射 `default` 与 `versions.json` 中的 `java_index`。

## versions.json

游戏版本与实例配置文件。启动器同时写入 `launcher_profiles.json`，但仅读取 `versions.json`。

```json
{
    "current": 0,
    "versions": {
        "1.21.1": {
            "version": "1.21.1",
            "loader_profile": "fabric-loader-0.16.10-1.21.1",
            "game_type": "release",
            "description": "默认实例",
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

1. `current`：当前选中项索引（按 `versions` 键排序）。
2. `versions` 键：默认实例为 `<版本>`，自定义实例为 `<版本>/<实例名>`。
3. `version`：所属稳定版本组名（对应 `versions/<version>`）。
4. `instance_id`：自定义实例名；缺失或 `null` 表示默认实例。
5. `loader_profile`：可选，切换加载器后整组绑定的启动 profile ID。仅用于切换的 profile 目录内带 `.cemcl-loader` 标记。
6. `game_type`：`release`、`snapshot`、`old_alpha` 或 `old_beta`；留空时读取版本 JSON 的 `type`。
7. `description`：备注。
8. `game_args` / `jvm_args`：自定义游戏与 JVM 参数列表。
9. `java_index`：`java.json` 索引（`0` 有效）；缺失或 `null` 表示未选择。初始化时沿 `inheritsFrom` 读取最低要求并自动匹配。
10. `separated`：版本隔离。自定义实例始终为 `true`；默认实例为 `false` 时，自定义实例暂停显示但保留数据。
11. `height`、`width`、`wrapper`、`xms`、`xmx`：含义同 `config.json`。

**目录映射规则**

- 未隔离默认实例：`<game_path>`
- 已隔离默认实例：`<game_path>/versions/<version>`
- 自定义实例：`<game_path>/instances/<version>/<instance_id>`

**继承与启动校验**

- 默认实例缺省、`null` 或留空（`0`/空串/空列表）的字段跟随 `config.json`；自定义实例未覆盖字段依次继承默认实例与 `config.json`。保存时省略与上级相同的字段。
- 启动时与 `<game_path>/versions` 核对：删除无效项、收录新发现的物理版本（跳过 `.cemcl-loader` 目录）、迁移旧版扁平 `instances/<实例名>` 目录，并重新锚定 `current`。
