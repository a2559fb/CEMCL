# CEMCL 待实现功能清单（TODO）

以下整理自项目工具化审阅中尚未实现的 P1 / P2 改进项（P0 全部与 P1-8 的 Java 检测/匹配/Loader 识别已完成修复）。

## P1：核心功能闭环

### 1. Mod 与整合包生态闭环
- [ ] **整合包自动解析与安装**：支持解析 Modrinth `.mrpack` 与 CurseForge 整合包 `.zip`，自动创建独立实例、安装对应 Mod Loader、批量拉取清单中的 Mod 文件并释放 `overrides/`。
- [ ] **Mod 前置依赖自动拉取**：解析 Modrinth / CurseForge 版本接口中的 `dependencies`，下载 Mod 时提示或一键自动下载所需的前置库（如 Fabric API、Architectury、Cloth Config 等）。
- [ ] **本地资源管理**：在实例详情页展示已安装的 Mod、光影和资源包列表，支持一键启用/禁用（`.jar` / `.jar.disabled`）、删除与版本更新检查。
- [ ] **快捷目录入口**：在游戏/实例页面提供一键打开游戏目录、`mods/`、`shaderpacks/`、`logs/` 和 `crash-reports/` 文件夹的按钮。

### 2. 多实例模型与版本隔离体验
- [ ] **多实例支持**：解除实例与 `versions/<id>` 目录名的一对一绑定，允许基于同一 Minecraft + Loader 版本创建多个独立实例，支持自定义实例名、图标与复制实例。
- [ ] **默认开启版本隔离**：新建实例默认启用 `separated: true`（或提供全局默认隔离选项），避免不同版本 Mod 互相污染。

### 3. 网络、镜像与下载健壮性
- [ ] **内置镜像预设一键切换**：在设置页提供预设下拉框（如官方源 / BMCLAPI），替代要求用户手动填写 6 个底层 URL。
- [ ] **元数据与资源索引走镜像**：让 `list_game`（`version_manifest_v2.json`）、`list_fabric`、`list_quilt`、`list_neoforge` 以及启动时的 `asset_index_url` 也遵循用户配置的镜像源，而非硬编码官方地址。
- [ ] **首次请求自动重试与镜像回退**：在 `crates/downloader/src/task.rs` 中为首次 HTTP 请求超时、连接重置及 5xx/429 增加退避重试；镜像源下载失败时自动回退到官方源。
- [ ] **网络代理支持**：在设置页增加 HTTP / SOCKS5 代理配置并应用到全局 `reqwest::Client`。

### 4. 内置 Java 自动下载（P1-8 延伸）
- [ ] **一键下载兼容 Java**：当本机缺少目标 Minecraft 版本所需的 Java（如 Java 8 / 17 / 21）时，支持从 Adoptium / Zulu 等镜像源自动下载并解压到启动器管理的运行目录。

---

## P2：体验打磨、安全与工程发布

- [ ] **原生文件/目录选择器**：在设置页 `.minecraft` 路径和 Java 添加页接入系统原生目录选择对话框（如 `rfd`），替代纯手打路径。
- [ ] **凭据安全加固**：
  - [ ] 账号编辑页对 `refresh_token` 默认隐藏或脱敏显示，防止截图/录屏泄露。
  - [ ] 评估接入系统钥匙串（Keyring / Credential Manager）加密存储正版账号凭据。
- [ ] **外置登录（authlib-injector）支持**：补全 `crates/mc/src/launch.rs` 中预留的 `${authlib_injector_param}`，支持 Yggdrasil 外置验证服务器（如 LittleSkin 等）。
- [ ] **设置联动与输入校验**：
  - [ ] 修改 `game_path` 后实时重新扫描并刷新新目录下的版本列表，无需重启启动器。
  - [ ] 为 `xms`/`xmx` 增加格式校验和基于系统总内存的滑块/推荐值。
- [ ] **实时游戏日志查看器**：在已有崩溃弹窗与末尾日志捕获的基础上，提供独立的实时日志输出窗口（支持搜索、过滤与导出日志文件）。
- [ ] **工程质量与发布体验**：
  - [ ] 在 `.github/workflows/build.yml` 中增加 `cargo fmt --check` 与 `cargo test --workspace`。
  - [ ] 配置多平台 Release 自动打包上传与启动器版本更新检查。
