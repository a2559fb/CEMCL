# 待办清单（TODO）

记录尚未实现的功能与工程改进项；完成后直接删除对应条目，变更历史归 [CHANGELOG.md](CHANGELOG.md)。

## 实例与资源

- [ ] **整合包自动安装**：解析 Modrinth `.mrpack` 与 CurseForge `.zip`，自动创建独立实例、安装对应加载器、拉取模组并释放 `overrides/`
- [ ] **下载阶段与多源模组前置**：资源页下载模组时自动检查并拉取所需前置，补齐 CurseForge 依赖解析
- [ ] **光影与资源包本地管理**：在实例管理页扩展光影与资源包的列表查看、启用/禁用与删除
- [ ] **实例增强**：支持自定义实例图标、复制实例，以及一键打开游戏目录、`mods/`、`shaderpacks/`、`logs/`、`crash-reports/` 文件夹

## 下载与网络

- [ ] **镜像预设与元数据走镜像**：设置页提供官方源 / BMCLAPI 等预设切换；将版本清单、加载器元数据与 `asset_index_url` 接入镜像配置
- [ ] **下载重试与镜像回退**：在 `crates/downloader/src/task.rs` 中为首次请求超时、连接重置与 `5xx`/`429` 增加退避重试，镜像失败时回退官方源
- [ ] **网络代理**：支持配置 HTTP / SOCKS5 代理并应用到全局 `reqwest::Client`

## Java、账号与启动体验

- [ ] **自动下载兼容 Java**：缺少目标版本所需 Java 时，支持从 Adoptium / Zulu 等源自动下载并解压到启动器管理目录
- [ ] **外置登录（authlib-injector）**：补全 `crates/mc/src/launch.rs` 中预留的 `${authlib_injector_param}`，支持 Yggdrasil 验证服务器
- [ ] **凭据安全加固**：账号编辑页对令牌默认脱敏/隐藏，并评估使用系统钥匙串加密存储正版凭据
- [ ] **实时游戏日志窗口**：提供独立的实时日志输出视图，支持搜索、过滤与导出

## 界面与工程质量

- [ ] **原生文件/目录选择器**：设置页游戏目录与添加 Java 页接入系统原生目录选择对话框
- [ ] **设置联动与输入校验**：修改 `game_path` 后实时重新扫描并刷新版本列表；为 `xms`/`xmx` 增加格式校验与基于系统内存的推荐值
- [ ] **CI 检查与更新提示**：在 `.github/workflows/build.yml` 中增加 `cargo fmt --all -- --check` 与 `cargo test --workspace`；增加启动器新版本检查
