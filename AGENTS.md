# CEMCL 开发指南

本文件适用于 CEMCL 主仓库（`main` 分支），是项目架构、开发、界面与文档规范的统一入口。
依赖版本查[工作区清单](Cargo.toml)，待办事项见[待办清单](TODO.md)，不在本文和 `docs/` 中维护版本号、文件计数或 TODO 行号。
保留工作区已有改动，避免顺手重排无关代码。

### 开发文档与待办索引

主仓库 `docs/` 存放面向开发与维护的**开发文档**，[TODO.md](TODO.md) 记录尚未实现的功能与改进项；两者均与 `docs` 分支面向终端用户的**在线文档站点**（规范见 `docs` 分支 `AGENTS.md`）相互区分。

| 文档 | 内容 |
| --- | --- |
| [architecture.md](docs/architecture.md) | 工作目录、配置、版本与多实例、Java、资源/模组/启动、下载校验、账号头像 |
| [frontend.md](docs/frontend.md) | Slint 页面路由、二级页与表单、视觉控件、无边框窗口与对话框、文案与翻译 |
| [errors.md](docs/errors.md) | 错误建模、传播、日志、UI 映射与敏感信息约束 |
| [documentation.md](docs/documentation.md) | 主仓库文档分类、README/CHANGELOG/TODO/开发文档边界与写作维护规范 |
| [TODO.md](TODO.md) | 尚未实现的功能与工程改进清单 |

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
2. Slint 回调经 `AppWindow` 发送 `UICommand`，两个方向各用一条 Tokio 无界 MPSC 通道。
   [AppRuntime::run](crates/app/src/runtime.rs) 用 `tokio::select!` 监听命令、头像更新、
   登录轮询结果、模组异步任务、游戏退出事件与任务广播。`handle` 协调各 manager，具体逻辑放进对应模块。
3. manager 经 [UiSender](crates/app/src/ui.rs) 发出 `UIUpdate`。
   [AppWindow::handle](crates/frontend/src/app_window.rs) 用 `upgrade_in_event_loop` 回到 UI 线程。
   异步结果到达前窗口可能已关闭、选择可能已改变，更新前检查弱引用与请求对应的选择。
4. 命令处理失败时，按 [LauncherError::ui_msg](crates/app/src/errors.rs) 映射到
   `UIUpdate::ShowMsgBox(msgid, detail)`。新增错误类型须同步 Rust [MsgID](crates/frontend/src/msg_box.rs)、
   [Slint 状态与文案](crates/frontend/res/ui/dialogs/msg-box-dialog.slint) 及两者映射。
   连续错误复用消息窗口，技术详情与用户提示分开，避免暴露令牌或账号凭据；细则见 [错误处理规范](docs/errors.md)。

新增交互时，沿“页面回调 → 窗口绑定 → 命令 → manager → 更新 → 展示模型”逐项检查。
局部悬停、展开等纯展示状态留在 Slint。耗时 I/O、哈希和进程操作不要阻塞 UI 线程。

## 数据与业务硬规范

启动时程序尝试切换到用户主目录下的 `.cemcl`，配置与缓存文件相对该目录解析；游戏目录取自配置，测试不得读写真实用户数据。
各模块归属：`ConfigManager`（`config.json`）、`VersionManager`（`versions.json` / `launcher_profiles.json`）、
`JavaManager`（`java.json`）、`java_download.rs`、`GameManager`、`ResourceManager`、`modpack.rs`、
`mods.rs` / `mod_updates.rs`、`memory.rs`、`updater.rs`、`dialogs.rs`、`credentials.rs`、
`LaunchManager`、`TaskManager`、`AccountManager`、`AvatarManager`。完整细则见 [业务与数据约定](docs/architecture.md)。

- `VersionManager` 一律用 `MCInstallation::key()` / `id()` 标识实例，不从显示文本反推；默认实例不可单独删除；
  删除实例或整组版本前将各实例独立 `saves` 移到游戏根目录且不覆盖，配置保存失败时连同目录暂存一起回滚。
- **Java 索引 `0` 有效**，未选择在 Rust 中为 `None`、在 Slint 中为 `-1`；列表变更须按安装路径重映射引用；
  要求 Java 8 及以下时缺失对应主版本不得盲目回退到高版本 Java。
- 模组、光影包与资源包修改须避开运行中游戏、同目录下载和并发更新；整合包下载或本地导入后经 `modpack.rs` 自动创建隔离实例、安装加载器、安全释放覆盖文件并拉取文件，下载完成不等于安装完成。
- 已知 SHA-1 不匹配必须判失败并清理坏文件（不得断点续传追加，文件大小不能代替摘要）；进度保持单调且避免除零。
- 错误文本、日志和 UI 明细严禁包含令牌、设备码、凭据、签名 URL 或查询参数。

## 界面与翻译硬规范

完整控件、窗口与翻译细则见 [界面与翻译规范](docs/frontend.md)。

- 新增公共组件、页面、对话框分别从 `components/`、`pages/`、`dialogs/` 入口导出，Rust 需要的类型从
  [app-window.slint](crates/frontend/res/ui/app-window.slint) 重新导出。
- 同步维护 `SideBar`、`page-titles`、页面分支和 `index-changed(from, to)`。
  当前顺序为账号（0）、首页（1，默认）、游戏（2）、下载（3）、资源（4）、Java（5）、设置（6）。
- 二级页用 `AnimatedPage` 与 `PageHeader`；添加/编辑表单通过 [forms.rs](crates/frontend/src/forms.rs)
  带请求编号收发并丢弃过期响应，成功才退出。
- 复用 `Palette`、`StyleMetrics` 与层级文本组件；无边框窗口与 `Dialog` 统一复用 `WindowFrame` / `TitleBar`，
  绑定 `on_drag_window` 到 [ui::drag_window](crates/frontend/src/ui.rs) 并保留窗口外 `PointerReleased`；
  对话框后台更新使用弱引用，关闭后不得重开。
- 所有用户可见文案（含占位符、错误提示、无障碍标签、动态后缀）在 Slint 中用 `@tr("...")` 定义；
  Rust 需译文时经 `out property` 暴露并在 UI 线程读取。修改文案后在装有 `slint-tr-extractor` 和 GNU gettext
  的环境中运行并提交 `frontend.pot` 与 `zh_CN/LC_MESSAGES/frontend.po`（POSIX shell）：

  ```sh
  (cd crates/frontend && sh update_translations.sh)
  msgfmt --check -o /dev/null crates/frontend/res/translation/zh_CN/LC_MESSAGES/frontend.po
  ```

## 开发与测试

- Rust 用 `cargo fmt`，按模块现有方式组织导入。私有辅助函数沿用 `i_*` 习惯，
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

- [发布流程](.github/workflows/release.yml) 在推送 `v*` 标签时通过 [package-all.yml](.github/workflows/package-all.yml) 构建三平台安装包与独立 release 二进制，核对标签与工作区版本一致，附 `SHA256SUMS.txt` 创建草稿 Release；手动触发只上传构建产物。
- [docs-release-sync.yml](.github/workflows/docs-release-sync.yml) 在正式/预发布状态变化时触发 `docs` 分支构建在线文档（仅重新拉取元数据，不代替文档内容维护）。
- 每次发布新 Release（推送 `v*` 标签或公开正式 Release）前，开发者或 Agent **必须**检查并更新 `docs` 分支。
- 新增运行时动态库时同步 `nfpm.yaml` 中三种格式的依赖名。Linux 在 Ubuntu 22.04 构建以兼容较旧的 glibc。
- 更换图标时同步重新生成 `packaging/windows/cemcl.ico`（安装程序图标及 [app 构建脚本](crates/app/build.rs) 嵌入 `cemcl.exe`）；macOS 图标在打包时由 `icon.png` 生成。
- Windows 安装包的 `AppId` 用于识别升级与卸载，不要修改。macOS 包仅临时签名、未公证。

## 文档规范

完整写作与检查细则见 [文档规范](docs/documentation.md)。

- **区分 `docs/` 与 `docs` 分支**：主仓库 `main` 分支 `docs/` 是开发文档；`docs` 分支是用户在线文档站点（规范见 `docs` 分支 `AGENTS.md`），两类文档职责隔离、不混写。
- **`docs` 分支同步义务**：建议每次修改主仓库涉及用户可见功能、配置格式、构建打包、品牌资源或发布产物命名时同步更新 `docs` 分支；每次发布新 Release 前**必须**检查并更新 `docs` 分支，确保内容、产物分类与回退数据一致。
- **README 保持最小**：[README.md](README.md) 与 [README_EN.md](README_EN.md) 双语同步，仅保留简介、构建打包、在线文档入口、翻译脚本、简短路线图、鸣谢与许可证，正文控制在 70 行左右以内（不超过 80 行），不写入功能教程与开发细节。
- **CHANGELOG 记录未发布变动**：[CHANGELOG.md](CHANGELOG.md) 与 [CHANGELOG_EN.md](CHANGELOG_EN.md) 双语同步，按时间倒序以二级标题列出各版本，存在未发布变动时在顶部维护 `## 未发布` / `## Unreleased`，各版本下使用扁平无序列表且不使用 `###` 及更深层级子标题。
- **TODO 反映未实现项**：[TODO.md](TODO.md) 按功能域使用无序任务列表记录尚未实现的功能与改进项，以源码实现为准；完成后直接删除对应条目，不保留已勾选历史项或评审编号。
- **开发文档分层与客观表述**：`AGENTS.md` 保留基础描述与硬规范，展开细节分类写入 `docs/`；开发文档须简洁凝练、只记与代码一致的有效信息，不维护版本号、文件计数、TODO 行号或历史变更过程，行为变更时同步更新或删除过时内容；规范表述采用客观陈述，不以被规定文档的自身现状作为规范依据。

## 验证清单

从仓库根目录按改动选择检查。修复缺陷时先补可复现的回归用例，跨 crate 变更再跑工作区测试。

| 改动 | 建议检查 |
| --- | --- |
| 文档 | `git diff --check`，校验相对链接与路径有效性、README 最小章节与 80 行上限及双语同步、CHANGELOG 格式与 `未发布`/`Unreleased` 双语同步且无 `###` 子标题、TODO.md 与代码实现一致且无已完成残留项、规范表述无自引用；涉及用户侧变更时评估 `docs` 分支同步，发版前确认已完成 `docs` 分支检查与更新 |
| Rust 通用 | `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace` |
| 配置与错误 | `cargo test -p app --test config --test errors --test credentials --test memory --test updater`、`cargo test -p downloader --test errors`、`cargo test -p mc --test account --test yggdrasil` |
| 版本与 Java | `cargo test -p app --test version --test java_manager --test java_remap --test version_java --test java_download` |
| 实例与模组 | `cargo test -p app --test instances --test instance_extras --test mods --test mod_updates --test modpack` |
| 资源与加载器 | `cargo test -p app --test resources --test resource_deps`、`cargo test -p mc --test manifest_loaders --test loader_launch --test mirrors` |
| 下载与校验 | `cargo test -p downloader -p utils`（含 `retry_fallback`、`proxy`）、`cargo test -p mc --test download` |
| 账号皮肤 | `cargo test -p mc --test skin`，检查缓存命中、离线回退和高缩放显示 |
| Slint 与翻译 | `cargo check -p frontend`，涉及消息或类型时再运行 `cargo check -p app`，二级页与日志交互用 `cargo test -p frontend --test forms --test game_log`，文案按上节检查 |
| 打包 | `sh -n` 检查脚本，Linux 上 `SKIP_BUILD=1 sh packaging/linux/package.sh` 并查看包内文件与依赖，其余平台在对应系统或手动触发发布流程验证 |

界面改动用隔离的测试用户环境运行 `cargo run -p app --bin cemcl`，避免影响真实配置。
按涉及的功能检查中英文、窄窗口和高缩放、空列表与加载失败、快速切换、弹窗关闭后返回结果、
标题栏拖动后的点击、四角描边和边缘缩放。

[CI](.github/workflows/build.yml) 的 `check` 任务执行 `cargo fmt --all -- --check` 与 `cargo test --workspace`；PR 时于 Windows、macOS 和 Ubuntu 构建 debug 与 release，推送至 main（或手动触发）时在 `check` 通过后复用 [package-all.yml](.github/workflows/package-all.yml) 构建三平台安装包与独立 release 二进制并发布至 nightly 预发布。
[发布流程](.github/workflows/release.yml) 只打包，不执行测试。
交付时说明实际运行的检查、结果及未验证的平台或交互，不把编译通过当作手动验收。
