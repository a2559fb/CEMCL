# CEMCL 开发指南

本文件适用于整个 CEMCL 启动器仓库，是项目架构、开发和界面设计规范的统一入口。
[OMP 规则入口](.omp/rules/project.md) 仅引用本文件。修改行为时同步更新受影响的约定，依赖版本查
[工作区清单](Cargo.toml)，任务进度查源码与议题，不在这里维护版本号、文件计数或 TODO 行号。

- 接手任务先看 [模块分工](#模块分工) 和 [开发与测试](#开发与测试)，确认改动归属和验证范围。
- 改业务逻辑看 [运行时与消息](#运行时与消息)、[数据与业务约定](#数据与业务约定) 和
  [错误处理规范](docs/errors.md)。
- 改前端同时看 [界面设计](#界面设计) 和 [文案与翻译](#文案与翻译)。
- 提交前按 [验证清单](#验证清单) 检查实际差异。保留工作区已有改动，避免顺手重排无关代码。

## 模块分工

CEMCL 是 Rust 2024 + Tokio + Slint 的 Minecraft 启动器。工作区内 `app` 直接依赖其余五个 crate，
`mc` 另依赖 `utils`。保持这个依赖方向，跨层转换放在边界。

| 模块 | 负责 | 修改入口 |
| --- | --- | --- |
| [app](crates/app/src/) | `cemcl` 入口、运行时、业务编排和持久化 | `main.rs` 启动，`lib.rs` 暴露模块，`runtime.rs` 分发命令 |
| [frontend](crates/frontend/src/) | Slint 窗口、界面消息、展示模型和回调 | `app_window.rs` 与 [app-window.slint](crates/frontend/res/ui/app-window.slint) |
| [mc](crates/mc/src/) | 认证、皮肤、版本与加载器元数据、下载清单、启动参数 | `account/`、`download/`、`version.rs`、`launch.rs` |
| [downloader](crates/downloader/src/) | 下载执行、并发控制、校验、任务状态与广播 | `task.rs`、`taskset.rs`、`manager.rs` |
| [java](crates/java/src/) | Java 安装信息与版本解析 | `java.rs`、`java_version.rs` |
| [utils](crates/utils/src/lib.rs) | 文件、规则检查、哈希和单文件下载等共享操作 | `lib.rs` |

`mc::download::TaskInfo` 与 `downloader::task::TaskInfo` 各有职责，由 `app` 适配。
同理，前端使用自己的 `JavaInfo` 和配置模型。避免让核心库依赖 Slint，或为复用同名类型耦合两个库。

## 运行时与消息

1. [main.rs](crates/app/src/main.rs) 创建窗口，将读配置、探测 Java 等初始化放入
   `spawn_blocking`。Slint 事件循环保持响应，后台任务不直接操作控件。
2. Slint 回调经 `AppWindow` 发送 `UICommand`。两个方向各用一条 Tokio 无界 MPSC 通道。
   [AppRuntime::run](crates/app/src/runtime.rs) 用 `tokio::select!` 接收命令、头像更新和任务广播。
   `handle` 协调各 manager，具体逻辑放进对应模块。
3. manager 经 [UiSender](crates/app/src/ui.rs) 发出 `UIUpdate`。
   [AppWindow::handle](crates/frontend/src/app_window.rs) 用 `upgrade_in_event_loop` 回到 UI 线程。
   允许异步结果到达前窗口已关闭、选择已改变，更新前检查弱引用和请求对应的选择。
4. 命令处理失败时，按 [LauncherError::ui_msg](crates/app/src/errors.rs) 映射到
   `UIUpdate::ShowMsgBox(msgid, detail)`。新增错误类型同步 Rust [MsgID](crates/frontend/src/msg_box.rs)、
   [Slint 状态与文案](crates/frontend/res/ui/dialogs/msg-box-dialog.slint) 和两者的映射。
   连续错误复用消息窗口，技术详情与用户提示分开，避免暴露令牌或账号凭据。
   错误定义、来源保留、转换和安全详情的统一要求见 [错误处理规范](docs/errors.md)。

新增交互时，沿“页面回调 → 窗口绑定 → 命令 → manager → 更新 → 展示模型”逐项检查。
局部悬停、展开等纯展示状态留在 Slint。耗时 I/O、哈希和进程操作不要阻塞 UI 线程。

## 数据与业务约定

启动时程序尝试切换到用户主目录下的 `.cemcl`。下列启动器文件相对此工作目录解析。
游戏目录取自配置，实例目录还受隔离设置影响。测试不得读写真实用户数据。

### 配置、版本与 Java

- [ConfigManager](crates/app/src/config.rs) 负责 `config.json` 的加载、应用与保存。
  新增字段检查旧配置缺项时的默认值、读写往返、`From` 双向转换、运行时应用和设置页绑定。
  游戏默认值还涉及 `version.rs` 中的 `ConfigMC`，镜像和并发设置还涉及 `downloader::Config`。
- [VersionManager](crates/app/src/version.rs) 管理 `versions.json` 和游戏目录的
  `launcher_profiles.json`。`MCInstallation::id()` 为列表、命令和配置键，按 ID 排序并恢复当前项。
  `version` 为稳定版本组名，缺少 `instance_id` 的项为不可改名的默认实例。子实例字段优先继承默认实例，再继承全局配置。
  关闭默认实例隔离时保留所有配置，仅向界面、资源页和启动入口提供活动实例；注意界面索引与持久化索引不同。
  `game_dir` 统一计算工作目录；自定义实例隔离在 `instances/<版本>/<实例名>`，每个版本独立编号和去重。
  命令与持久化用 `key()`，不从显示文本反推标识；首页显示版本号或“实例名（版本号）”，实例列表用“默认”或实例名。
  自定义实例在编辑页改名，按原复合键定位，同步迁移目录、更新配置键并按新键恢复选择。默认实例不能单独删除。
  整组删除须在实例列表按版本名二次确认，包含暂停实例；保留共享根目录、其他版本及被引用的物理版本和父版本。
  删除实例或整组版本前把各实例独立 `saves` 移到游戏根目录 `saves`，重名自动编号且不覆盖；未隔离默认实例的共享存档不搬动。
  目录暂存和存档搬移在配置保存失败时一起回滚。
  `profile()` 为实际启动版本，切换加载器时按同一 MC 版本和加载器系列自动安装并验证，成功才更新整组绑定。
  仅用于切换的 profile 带 `.cemcl-loader` 标志，扫描时不重复生成卡片。
  可继承的字符串、列表、数值按字段处理缺省、`null` 和空值，保存时省略与默认值相同的覆盖项。
  **Java 索引 0 有效**，未选择在 Rust 中为 `None`，传给对应的 Slint 选择器时为 `-1`。
- [JavaManager](crates/app/src/java.rs) 管理 `java.json`、默认项和自动检测。自动检测只取
  `JAVA_HOME` 和 `PATH` 上的 `java` 报告的 `java.home`。清理、合并、排序或增删后，
  按安装路径建立新旧索引映射并更新游戏引用。初始化时先重映射，再为未选择的版本匹配兼容 Java。
  加载器版本要沿 `inheritsFrom` 查父版本要求，保留递归深度限制。

### 安装、资源与启动

- [GameManager](crates/app/src/game.rs) 管理版本列表、原版及 Fabric、Quilt、Forge、NeoForge 安装。
  元数据解析放在 [manifest.rs](crates/mc/src/download/manifest.rs)。修改安装器流程同时检查任务完成、
  失败、取消和隐藏对话框的区别，避免下载结束就提前认定安装成功。
- [ResourceManager](crates/app/src/resources.rs) 处理 Modrinth 和 CurseForge 资源。
  区分搜索筛选条件与下载目标实例。按来源、类别、项目查缓存，再匹配文件版本。
  用 `instance_info` 计算目录，只取远端文件名的末段，分别放入 `mods`、`shaderpacks`、`modpacks`。
  整合包下载不等于完成安装。携带可用的 SHA-1 和大小，交给现有任务系统。
- [mods.rs](crates/app/src/mods.rs) 以实例目录的 `.jar` 与 `.jar.disabled` 为准，不跨实例共享副本。
  [mod_updates.rs](crates/app/src/mod_updates.rs) 通过 SHA-512 向 Modrinth 识别文件，递归解析必需前置，
  检查固定版本与冲突，暂存校验后再提交。运行游戏、下载到该目录或更新期间避免并发修改。
- [LaunchManager](crates/app/src/launch.rs) 编排启动前账号刷新、准备、下载进度和进程启动。
  Minecraft 参数与资源清单由 `mc` 构建。更改加载器时同时核对安装产物、父版本继承与实际启动参数。

### 下载与校验

- [TaskManager](crates/app/src/tasks.rs) 负责暂停、恢复、取消和广播到 UI 的转换。
  `DownloadManager::add_taskset` 对文件 URL 和 `sha1_url` 同步替换镜像占位符。
  同一 `TaskSet` 内按 `save_path` 去重，防止并发写同一文件。
- 清单大小传到 `expected_size`，未开始的任务也计入总量。未知大小暂按每文件 1 MiB 估算，
  完成后按实际字节修正。启动下载阶段的大小进度保持单调且不超过 1。总量为零时避免除零。
- 启动准备时检查本地客户端、索引、资源和库等可校验文件。缺失则下载，哈希不符先移除坏文件，
  避免断点续传追加到错误内容。同步检查 [mc 的复用判断](crates/mc/src/download/mod.rs)、
  [任务下载](crates/downloader/src/task.rs) 和 [单文件下载](crates/utils/src/lib.rs) 中涉及的路径。
- 任务校验优先使用清单 `sha1`。只有 `sha1_url` 时读取 Maven 格式摘要，缓存至
  `<save_path>.sha1` 供离线校验。兼容未提供摘要的镜像，取不到远端摘要时记录警告并跳过校验。
  已知摘要不匹配时必须判失败并清理坏文件。文件大小只用于进度，不能代替摘要。

### 账号与头像

- [AccountManager](crates/app/src/account.rs) 维护 `account.json`、当前账号和登录刷新。
  [AvatarManager](crates/app/src/avatar.rs) 先读 `avatar/<uuid>.png` 或使用默认头像，
  再后台刷新正版账号，按 UUID 回传。网络失败保留已有头像，删除账号时清理缓存。
- [skin.rs](crates/mc/src/account/skin.rs) 按 UUID 选择默认皮肤。保留 64×32 旧版透明处理和
  64×64 皮肤支持，内层头部不透明，按 alpha 合成帽子层，输出 8×8 RGBA 正面头像。
  显示尺寸由 `AccountIconSpec.size` 统一定义，经窗口属性传给 Rust，按窗口缩放因子换算设备像素，
  在 [account.rs](crates/frontend/src/account.rs) 中最近邻放大后交给 Slint。

## 界面设计

[build.rs](crates/frontend/build.rs) 从 `res/ui/app-window.slint` 编译 Fluent 风格界面并打包翻译。
以下 Slint 路径相对 [crates/frontend/res/ui/](crates/frontend/res/ui/)。

### 页面与组件

- 新增公共组件、页面、对话框分别通过 `components/components.slint`、`pages/pages.slint`、
  `dialogs/dialogs.slint` 导出。跨目录从对应入口导入。Rust 需要的类型从主窗口入口重新导出。
- 主窗口左侧为 `SideBar`，右侧为 `TitleBar` 和页面容器。页面用
  `if (side-bar.current-index == N)` 切换。同步调整侧栏模型、`page-titles`、页面分支和
  `index-changed(from, to)`，标题只在标题栏显示。当前顺序为账号、首页、游戏、下载、资源、Java、设置。
  首页默认索引 1，进入资源页 4 时按需首次搜索，离开设置页 6 时保存配置。
- 页面属性按需用 `<=>` 双向绑定，回调转发给根窗口。需要跨页面保留的状态放在窗口模型中。
  二级页用 `AnimatedPage` 切换，复用 `PageHeader` 返回，确保退出的详情层不拦截列表操作。
  仅消息、确认和安装进度保留独立窗口。
- 添加账号、添加 Java、添加与编辑游戏通过 [forms.rs](crates/frontend/src/forms.rs) 收发带请求编号的
  `UICommand::Form` 和 `UIUpdate::Form`。返回或切换选项后丢弃过期响应，成功才退出表单。
  添加游戏先选版本和加载器，再与编辑页共用配置表单。编辑和确认删除时按实例键定位。游戏先按版本卡片分组，再按实例展示；实例页直接创建实例和切换整组加载器，管理页仅处理模组。
- 颜色用 `Palette`，常规间距用 `StyleMetrics.layout-spacing`，外边距用 `StyleMetrics.layout-padding`。
  卡片用 `RoundedBackground` 或 `Palette.control-background` 配 8px 圆角。
  复用 `Title`、`SubTitle`、`SectionTitle` 区分层级，避免复制字号、字重和主题色。
- 表单用 `SettingsGroup`、`Row`、`MyText`，整行控件跨两列。按钮行用 `HorizontalSpacing` 或
  `alignment: end` 右对齐。表格用 `StandardTableView`，自定义行用 `ListView`。
  Rust 在 `ui_*` 中构造模型，Fluent 的 `ComboBox` 使用字符串列表，Java 选择复用 `JavaVersionSelector`。
- 用 `states` 表达状态文案和悬停、按下、选中反馈，用 `enabled` 约束操作。互斥内容用条件实例化。
  加载列表时保留表格占位并覆盖加载提示。切换上游选项时清空依赖列表和旧选中行，
  丢弃与当前选择不符的返回值。加载中或选择不完整时禁止确认。
- 首页、下载页、设置页共享 `progress-mode`，0 按大小、1 按数量、2 同时显示。改动时同步检查配置转换。

### 窗口与对话框

1. 主窗口和对话框统一使用 `no-frame: true`、`resize-border-width: 5px`。
   `WindowFrame` 铺满窗口，最后绘制 1px 的 `Palette.border` 描边。外层布局去掉多余内边距，
   让标题栏贴边，内容区单独留白。
2. 复用 40px 高的 `TitleBar` 和 46×40px 窗口按钮。根窗口处理最小化、最大化、还原和关闭。
   关闭按钮保留红底白图标的悬停反馈。自绘按钮提供 `accessible-role` 和随状态变化的本地化标签。
3. 拖动区与按钮并列，保留指针坐标边界判断。每个窗口都要绑定 `on_drag_window` 到
   [ui::drag_window](crates/frontend/src/ui.rs)。winit 拖动成功后保留窗口外的 `PointerReleased`，
   否则窗口管理器接管指针后，后续点击可能继续触发拖动。
4. `Dialog` 设置 `padding: 0px`，唯一主子元素为 `WindowFrame`，内层纵向放置标题栏和内容。
   标题栏只保留关闭按钮，标题与窗口 `title` 共用译文。底部按钮放入内容区自己的右对齐布局，
   显式声明 Rust 要绑定的回调，嵌套按钮不用 `dialog-button-role`。
5. Rust 在 UI 线程创建对话框、设置属性、绑定回调后再 `show()`。需要后台更新时沿用弱引用，
   避免回调强引用窗口自身。关闭后再收到更新不能重新打开已关闭的对话框。

## 文案与翻译

所有新增或修改的用户可见文案，包括占位符、错误提示、无障碍标签和动态后缀，都在 Slint 中用
`@tr("...")` 定义。用带参数的完整消息表达语序，原始技术明细可保留原文。
Rust 需要译文时用 `out property <string> xxx-text: @tr("...");` 暴露，
在 UI 线程读取 getter，参考 [Java 列表](crates/frontend/src/java.rs)。

在装有 `slint-tr-extractor` 和 GNU gettext 的环境中，从仓库根目录执行下列命令。
[更新脚本](crates/frontend/update_translations.sh) 依赖当前目录和 GNU find 的默认搜索路径行为。

```sh
(cd crates/frontend && sh update_translations.sh)
msgfmt --check -o /dev/null crates/frontend/res/translation/zh_CN/LC_MESSAGES/frontend.po
```

先运行脚本，人工补全中文、核对上下文及占位符，确认译文后移除对应的 `#, fuzzy`，再运行第二条检查。
同时提交 `frontend.pot` 和 `zh_CN/LC_MESSAGES/frontend.po` 的相关变化。以上示例使用 POSIX shell。

## 开发与测试

- Rust 用 `cargo fmt`，按模块现有方式组织导入。私有辅助函数沿用所在模块的 `i_*` 习惯，
  app 到展示类型用 `frontend_*`，前端构造 Slint 模型用 `ui_*`。注释解释兼容条件和设计原因。
- 按 [错误处理规范](docs/errors.md) 定义错误，用 `thiserror`、`From` 和 `?` 保留来源并传播。
  在能处理或报告错误的边界记录安全上下文；文件、网络、外部进程和用户输入失败应有明确处理路径。
- 用配置、参数、环境变量和标准库获取路径，用 `Path`、`PathBuf` 拼接。
  禁止硬编码开发机、发行版安装目录或用户绝对路径。平台差异优先用标准库抽象，必要时以 `#[cfg(...)]` 隔离。
- **测试只放在对应 crate 的 `tests/` 下**，不在 `src/` 写内联测试或 `#[cfg(test)] mod tests`。
  通过库入口、窄接口或依赖注入验证行为，参考 [Java 探测注入](crates/app/tests/java_manager.rs)。
- 每个测试自行创建唯一临时目录和假数据，结束时清理。不要依赖初始工作目录、执行顺序、
  已安装 Java、浏览器、真实用户配置或外网。子进程和系统服务用替身，HTTP 可用绑定回环地址
  和动态端口的本地模拟服务，参考 [下载校验测试](crates/downloader/tests/sha1.rs)。
- 优先传入路径和环境值。必须改变进程工作目录或环境时，隔离到独立测试进程，或在同一测试二进制中
  串行保护所有相关访问并保证失败时也恢复。不要假定 shell、路径分隔符、权限或软链接可用。

## 打包与发布

安装包配置与脚本放在 [packaging/](packaging/)，产物输出到被忽略的 `dist/`。脚本从仓库根
`Cargo.toml` 读取工作区版本，可用 `VERSION` 覆盖，`SKIP_BUILD=1` 复用已有 release 二进制。

| 平台 | 入口 | 产物 |
| --- | --- | --- |
| Linux | [package.sh](packaging/linux/package.sh) 调用 nFPM 读取 [nfpm.yaml](packaging/linux/nfpm.yaml) | deb、rpm、Arch `.pkg.tar.zst` |
| macOS | [package.sh](packaging/macos/package.sh)，模板 [Info.plist](packaging/macos/Info.plist) | 通用二进制 `CEMCL.app` 与 DMG |
| Windows | [package.ps1](packaging/windows/package.ps1) 调用 Inno Setup 编译 [cemcl.iss](packaging/windows/cemcl.iss) | `setup.exe` |

- [发布流程](.github/workflows/release.yml) 在推送 `v*` 标签时通过 [package-all.yml](.github/workflows/package-all.yml) 构建三平台安装包与独立 release 二进制，核对标签与工作区版本一致，
  附 `SHA256SUMS.txt` 创建草稿 Release。手动触发只上传构建产物。
- 新增运行时动态库时同步 `nfpm.yaml` 中三种格式的依赖名。Linux 在 Ubuntu 22.04 构建以兼容较旧的 glibc。
- 更换图标时同步重新生成 `packaging/windows/cemcl.ico`，它同时用作安装程序图标，并由
  [app 构建脚本](crates/app/build.rs) 经 `winresource` 嵌入 `cemcl.exe`（含版本信息）。macOS 图标在打包时由 `icon.png` 生成。
  Windows 安装包的 `AppId` 用于识别升级与卸载，不要修改。macOS 包仅临时签名、未公证。

## 验证清单

从仓库根目录按改动选择检查。修复缺陷时先补可复现的回归用例，跨 crate 变更再跑工作区测试。

| 改动 | 建议检查 |
| --- | --- |
| 文档 | `git diff --check`，检查新增文件、相对链接、命令路径和文档中的行为描述 |
| Rust 通用 | `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace` |
| 版本与 Java | `cargo test -p app --test version --test java_manager --test java_remap --test version_java` |
| 实例与模组 | `cargo test -p app --test instances --test mods --test mod_updates` |
| 资源与加载器 | `cargo test -p app --test resources`、`cargo test -p mc --test manifest_loaders --test loader_launch` |
| 下载与校验 | `cargo test -p downloader -p utils`、`cargo test -p mc --test download` |
| 账号皮肤 | `cargo test -p mc --test skin`，检查缓存命中、离线回退和高缩放显示 |
| Slint 与翻译 | `cargo check -p frontend`，涉及消息或类型时再运行 `cargo check -p app`，二级页交互用 `cargo test -p frontend --test forms`，文案按上节检查 |
| 打包 | `sh -n` 检查脚本，Linux 上 `SKIP_BUILD=1 sh packaging/linux/package.sh` 并查看包内文件与依赖，其余平台在对应系统或手动触发发布流程验证 |

界面改动用隔离的测试用户环境运行 `cargo run -p app --bin cemcl`，避免影响真实配置。
按涉及的功能检查中英文、窄窗口和高缩放、空列表与加载失败、快速切换、弹窗关闭后返回结果、
标题栏拖动后的点击、四角描边和边缘缩放。

[CI](.github/workflows/build.yml) 在 PR 时于 Windows、macOS 和 Ubuntu 构建 debug 与 release；推送至 main（或手动触发）时复用 [package-all.yml](.github/workflows/package-all.yml) 构建三平台安装包与独立 release 二进制并发布至 nightly 预发布，均未执行测试。
[发布流程](.github/workflows/release.yml) 只打包，同样不执行测试。
交付时说明实际运行的检查、结果及未验证的平台或交互，不把编译通过当作手动验收。
