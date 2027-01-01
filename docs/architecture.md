# 业务与数据约定

本文记录 CEMCL 的工作目录、持久化、配置、版本与多实例、Java、安装与模组、下载校验及账号头像细则。
模块边界与硬红线见 [AGENTS.md](../AGENTS.md)，错误建模与敏感信息要求见 [errors.md](errors.md)。

## 1. 工作目录与持久化

启动时程序尝试切换到用户主目录下的 `.cemcl`（[main.rs](../crates/app/src/main.rs)）。
`config.json`、`versions.json`、`java.json`、`account.json`、`instance_icons/`、`runtimes/`、`credentials.dpapi.json`（Windows 回退）与 `avatar/<uuid>.png` 相对该目录解析。
游戏目录取自配置，实例目录另受隔离设置影响，`launcher_profiles.json` 位于游戏目录。
测试不得读写真实用户数据。

## 2. 配置、版本与多实例

- [ConfigManager](../crates/app/src/config.rs) 负责 `config.json` 的加载、应用与保存（含全局 `proxy` 代理配置与官方源 / BMCLAPI 等镜像预设）。
  缺项或非法字段回退默认值；编辑中途非法 `xms`/`xmx` 保留上一合法值。修改 `game_path` 后通过 `VersionManager::reload_path` 与 `GameManager::reload_for_config` 实时重新扫描并刷新版本列表，不提前写回删除项。
  新增字段须同步检查默认值、读写往返、`From` 双向转换、运行时应用和设置页绑定。
  游戏默认值还涉及 `version.rs` 中的 `ConfigMC`，镜像和并发设置还涉及 `downloader::Config`。
- [memory.rs](../crates/app/src/memory.rs) 校验 `xms`/`xmx` 格式与大小关系，并按系统内存计算推荐值；[updater.rs](../crates/app/src/updater.rs) 通过 GitHub Releases API 检查启动器更新；[dialogs.rs](../crates/app/src/dialogs.rs) 异步封装原生文件/目录选择对话框（`rfd`）。
- [VersionManager](../crates/app/src/version.rs) 管理 `versions.json` 和游戏目录的 `launcher_profiles.json`：
  - `MCInstallation::id()` / `key()` 为列表、命令和配置键，按 ID 排序并恢复当前项，不从显示文本反推标识。
  - `version` 为稳定版本组名，缺少 `instance_id` 的项为不可改名的默认实例；子实例字段优先继承默认实例，再继承全局配置。
  - 关闭默认实例隔离时保留所有配置，仅向界面、资源页和启动入口提供活动实例；注意界面索引与持久化索引不同。
  - `game_dir` 统一计算工作目录；自定义实例隔离在 `instances/<版本>/<实例名>`，每个版本独立编号和去重。
  - 支持自定义实例图标（校验 png/jpg/jpeg/webp/svg 与体积上限后复制至 `instance_icons/`，删除实例/版本或替换图标时清理孤儿文件；子实例显式清空图标时以空串覆盖以保留状态）。
  - 支持复制实例（`duplicate_instance`）：默认实例须已开启隔离，复制时跳过版本本体 jar/json、`.cemcl-loader`、`natives-*`、`.cemcl-*` 与软链接，并独立克隆图标文件。
  - `resolve_instance_folder` / `open_instance_folder` 拒绝软链接并调用系统文件管理器打开游戏目录、`mods/`、`shaderpacks/`、`resourcepacks/`、`logs/`、`crash-reports/`。
  - 首页显示版本号或“实例名（版本号）”，实例列表用“默认”或实例名。
  - 自定义实例在编辑页改名，按原复合键定位，同步迁移目录、更新配置键并按新键恢复选择；默认实例不能单独删除。
  - 整组删除须在实例列表按版本名二次确认（包含暂停实例），保留共享根目录、其他版本及被引用的物理版本和父版本。
  - 删除实例或整组版本前把各实例独立 `saves` 移到游戏根目录 `saves`，重名自动编号且不覆盖；未隔离默认实例的共享存档不搬动。
  - 目录暂存和存档搬移在配置保存失败时一起回滚。
  - `profile()` 为实际启动版本；切换加载器按同一 MC 版本和加载器系列自动安装并验证，成功才更新整组绑定。
  - 仅用于切换的 profile 带 `.cemcl-loader` 标志，扫描时不重复生成卡片。
  - 可继承的字符串、列表、数值按字段处理缺省、`null` 和空值，保存时省略与默认值相同的覆盖项。
  - **Java 索引 `0` 有效**：未选择在 Rust 中为 `None`，传给对应的 Slint 选择器时为 `-1`。

## 3. Java 探测、匹配与下载

[JavaManager](../crates/app/src/java.rs) 管理 `java.json`、默认项和自动检测：

- `PATH` 探测与主窗口初始化并行。优先从首个 Java 可执行文件的真实路径定位含 `release` 的安装目录；
  非标准布局才运行子进程查询 `java.home`，超时或退出时取消探测。
- 将已保存路径、`JAVA_HOME`、`PATH` 探测结果与系统、用户、官启安装目录中的候选项合并，先按真实路径去重，再校验并按版本降序排列。
  目录扫描支持 macOS `Contents/Home` 与官启 `runtime` 嵌套目录。
- 清理、合并、排序或增删后，按安装路径建立新旧索引映射并更新游戏引用；初始化时先重映射，再为未选择的版本匹配兼容 Java。
- 匹配策略：优先选目标主版本的最新补丁；要求 Java 8 及以下但缺失对应主版本时返回 `None`，不盲目回退到 Java 17/21；
  要求 Java 9+ 且无精确主版本时选满足要求的最低兼容主版本（同主版本内取最新补丁）。
- 加载器版本沿 `inheritsFrom` 查父版本要求（保留递归深度限制）；profile 尚未写入时按版本号规则（支持 Fabric、Quilt、Forge、NeoForge）回退推断。
- [java_download.rs](../crates/app/src/java_download.rs) 支持在缺失兼容 Java 时从 Adoptium / Zulu（JRE 优先、回退 JDK）下载安装包，校验 SHA-256 并安全解压（拒绝路径穿越与软链接）到 `runtimes/` 目录后自动登记。

## 4. 安装、资源、整合包、模组与启动

- [GameManager](../crates/app/src/game.rs) 管理版本列表及原版、Fabric、Quilt、Forge、NeoForge 安装；
  元数据解析放在 [manifest.rs](../crates/mc/src/download/manifest.rs)，版本清单、加载器元数据与 `asset_index_url` 均接入镜像配置并支持镜像失败回退官方源。修改安装器流程时区分任务完成、失败、取消和隐藏对话框，避免下载结束就提前认定安装成功。
- [ResourceManager](../crates/app/src/resources.rs) 处理 Modrinth 和 CurseForge 资源：
  区分搜索筛选条件与下载目标实例；按来源、类别、项目查缓存再匹配文件版本；
  下载模组时自动递归补齐缺失的必需前置依赖（按项目/版本去重、防止循环并限制数量上限），随主文件一并加入任务集；
  用 `instance_info` 计算目录，只取远端文件名末段分别放入 `mods`、`shaderpacks`、`modpacks`。
  整合包可在无已有实例时直接下载至 `<game_path>/modpacks/`；下载完成或本地导入后进入 [modpack.rs](../crates/app/src/modpack.rs) 自动安装。
- [modpack.rs](../crates/app/src/modpack.rs) 解析 Modrinth `.mrpack`（跳过 `env.client == "unsupported"`）与 CurseForge `.zip`（`manifest.json` 批量经 MCIM 解析文件地址并保留 CDN 回退），校验路径防 Zip-Slip 与软链接，按 `overrides/`、`client-overrides/` 顺序释放覆盖文件，自动创建隔离实例、安装加载器（Forge/NeoForge 复用安装器任务与弹窗）并下发文件下载任务集。
- [mods.rs](../crates/app/src/mods.rs) 统一管理实例目录下的模组（`.jar`/`.jar.disabled`）、光影包与资源包（`.zip`/`.zip.disabled` 及非软链接文件夹），拒绝软链接、`.cemcl-*` 与覆盖重命名。
  [mod_updates.rs](../crates/app/src/mod_updates.rs) 优先通过 SHA-512 向 Modrinth 识别文件并递归解析必需前置、固定版本与冲突；若 Modrinth 未识别且允许回退，则计算 CurseForge MurmurHash2 指纹经 MCIM 识别并解析必需依赖（验证 SHA-1 与文件大小），暂存校验后再原子提交。通过 `AppRuntime::check_idle`（[runtime.rs](../crates/app/src/runtime.rs)）阻止运行游戏、同目录（`mods`、`shaderpacks`、`resourcepacks`）下载或更新期间的并发修改。
- [LaunchManager](../crates/app/src/launch.rs) 编排启动前账号刷新、准备、非阻塞下载与进程启动：
  启动前下载不阻塞 `AppRuntime::run`，监控子进程运行状态并支持手动停止，按批次将游戏 stdout/stderr 实时推送至前端日志缓冲区（`ClearGameLog`/`AppendGameLog`），并在异常退出时展示崩溃日志弹窗诊断。
  Minecraft 参数与资源清单由 `mc` 构建；更改加载器时同时核对安装产物、父版本继承与实际启动参数。

## 5. 下载、代理与校验

- 全局 HTTP / SOCKS5 代理通过 `utils::set_http_proxy` 配置并同步更新到 `DownloadManager`；本地回环测试请求禁用代理。
- [TaskManager](../crates/app/src/tasks.rs) 负责暂停、恢复、取消和广播到 UI 的转换。
  `DownloadManager::add_taskset` 对文件 URL 和 `sha1_url` 同步替换镜像占位符，同一 `TaskSet` 内按 `save_path` 去重以防并发写同一文件。
- [任务下载](../crates/downloader/src/task.rs) 为超时、连接重置及 `5xx`/`429` 提供指数退避重试，镜像失败时自动切换 `fallback_url`（官方源或 CDN）。
- 清单大小传到 `expected_size`，未开始任务也计入总量；未知大小暂按每文件 1 MiB 估算，完成后按实际字节修正。
  启动下载阶段的大小进度保持单调且不超过 1，总量为零时避免除零。
- 启动准备时检查本地客户端、索引、资源和库等可校验文件：缺失则下载，哈希不符先移除坏文件，避免断点续传追加到错误内容。
  改动时同步检查 [mc 下载复用](../crates/mc/src/download/mod.rs)、[任务下载](../crates/downloader/src/task.rs)
  与 [单文件下载](../crates/utils/src/lib.rs)。
- 任务校验优先使用清单 `sha1`；只有 `sha1_url` 时读取 Maven 格式摘要并缓存至 `<save_path>.sha1` 供离线校验。
  兼容未提供摘要的镜像，取不到远端摘要时记录警告并跳过校验；已知摘要不匹配时必须判失败并清理坏文件。文件大小只用于进度，不能代替摘要。

## 6. 账号、凭据与头像

- [AccountManager](../crates/app/src/account.rs) 维护 `account.json`、当前账号、微软 OAuth 设备码登录
  （界面内展示设备码与验证链接、后台自动轮询、支持取消）、外置登录（[yggdrasil.rs](../crates/mc/src/account/yggdrasil.rs)，支持 `authlib-injector` 与多角色选择，启动时自动注入 `-javaagent` 与预取元数据）和启动前令牌刷新（复用未过期令牌，网络异常且存在缓存令牌时允许离线回退）。
- [credentials.rs](../crates/app/src/credentials.rs) 抽象 `SecretBackend`：优先通过系统钥匙串（Linux `secret-tool`、macOS `security`、Windows DPAPI）存取正版与外置账号令牌；系统钥匙串不可用时回退受限权限文件（Unix `0o600`）。向界面模型下发账号信息时对正版与外置令牌脱敏。
- [AvatarManager](../crates/app/src/avatar.rs) 先读 `avatar/<uuid>.png` 或默认头像，再后台刷新正版或外置服务器头像并按 UUID 就地回传。
  网络失败保留已有头像，删除账号时清理缓存。
- [skin.rs](../crates/mc/src/account/skin.rs) 按 UUID 选择默认皮肤；保留 64×32 旧版透明处理和 64×64 皮肤支持，
  内层头部不透明，按 alpha 合成帽子层，输出 8×8 RGBA 正面头像。显示尺寸由 `AccountIconSpec.size` 定义经窗口属性传给 Rust，
  按窗口缩放因子换算设备像素，在 [account.rs](../crates/frontend/src/account.rs) 中最近邻放大后交给 Slint。
