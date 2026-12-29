# 错误处理规范

本文定义 CEMCL 各 crate 的错误建模、传播、日志与界面展示约定。新增或修改错误时同时遵循
[AGENTS.md](../AGENTS.md) 的模块边界、测试和翻译规则。

## 1. 分层与职责

- `utils`、`java`、`mc`、`downloader`、`frontend` 分别定义与自身业务相关的错误类型。
  底层库不得依赖 `LauncherError` 或 Slint，也不得把上层配置、账号或窗口概念带入错误定义。
- `app::LauncherError` 是业务编排边界的统一错误。通过 `From` 明确转换底层错误；确实需要改变
  用户可见类别时，在 `app` 的转换中完成，不让底层库猜测 UI 分类。
- 异常路径使用 `Result<T, E>`，沿用 `?` 传播。不得用 `panic!`、`unwrap` 或 `expect` 处理用户输入、
  文件、网络和外部进程等可恢复失败；内部不变量破坏、编译期资源损坏等不可恢复问题例外。
- 暂停、继续等待等正常状态不使用错误表达。认证中的 `AuthorizationPending` 和 `SlowDown` 是
  协议状态，由轮询逻辑消费；取消按现有任务状态机处理，只有调用方需要报告中断时才转换为
  `LauncherError::Interrupted`。

## 2. 定义错误类型

错误类型统一派生 `Debug` 和 `thiserror::Error`。`thiserror` 由工作区统一提供，crate 使用
`thiserror = { workspace = true }`，不重复指定版本。

```rust
#[derive(Debug, thiserror::Error)]
pub enum ResourceError {
    #[error("Resource response is missing `{0}`")]
    MissingField(&'static str),

    #[error("Failed to read resource file: {0}")]
    Io(#[from] std::io::Error),
}
```

- 变体按业务原因命名，名称本身不重复 `Error`。多个远端接口缺少同类字段时，优先使用一个
  `MissingField(&'static str)` 并保留稳定字段名，不为每个字段建立变体。
- 只有调用方需要区分处理的错误才建立独立变体。新变体应有实际构造点，不保留没有使用场景的
  兼容占位；仓库内变更应同步删除无效转换和 UI 分支。
- 使用命名字段保存路径、状态、预期值和实际值等上下文；不把结构相同但语义不同的失败全部塞入
  `Failed(String)`。数值、状态码和路径保留原类型，不提前格式化。
- `Display` 是英文技术诊断，供日志和调试使用，不作为本地化用户提示。一个变体只描述本层操作，
  不重复拼接整条错误链；`std::error::Error::source()` 用于保留下层原因。
- 原始下层错误用 `#[from]` 或 `#[source]` 保存。`#[from]` 同时生成 `From`，因此同一来源类型
  只能有一个自动转换变体；需要按 `ErrorKind` 等业务条件分类时，手写 `From`，并用
  `#[source]` 保留兜底分支。
- 确实只需转发内部错误时可用 `#[error(transparent)]`。透明包装的 `source()` 委托给内部错误；
  内部错误没有来源时，外层同样没有来源，这是正常行为。

当前主要类型及边界：

| crate | 类型 | 说明 |
| --- | --- | --- |
| `utils` | `DLError` | 单文件下载的 I/O 与 HTTP 失败 |
| `java` | `JavaInstallationError` | 路径、可执行文件、release 文件及版本输出 |
| `mc` | `AuthError`、`SkinError`、`DownloadError`、`LaunchError` | 认证、皮肤、元数据下载和启动准备 |
| `downloader` | `DownloadTaskError`、`DownloadManagerError` | 单任务失败与任务集管理；后者透明包装前者 |
| `frontend` | `AppWindowError` | 窗口平台和组件生命周期 |
| `app` | `LauncherError` | 业务错误、I/O 分类和 UI 映射 |

## 3. 传播与上下文

- 在能直接保留错误类型时不要调用 `.to_string()` 后再包装，否则会丢失 `source()` 和结构化数据。
- 在文件、网络、外部进程或用户输入的边界增加路径、资源 ID、操作阶段等安全上下文。底层只掌握
  局部信息时，上层可以在转换中补充用户可理解的类别，但不能伪造底层原因。
- 不把 `serde_json::Error` 先转换成 `std::io::Error`。JSON 错误直接保留，由 `app` 按使用场景映射：
  启动器配置及当前认证/游戏 JSON 解析详情对应 `MsgID::LauncherConfig`，协议缺字段则按登录错误
  处理。不要为了复用一个转换而混淆不同业务场景；需要独立认证解析提示时，应新增明确的 UI 类别。
- `std::io::Error` 在 `app` 按 `ErrorKind` 映射已有用户类别；未分类错误使用 `LauncherError::Io`
  保留原错误，不得无条件变成无详情的 `Unknown`。
- 动态外部错误只有在确实没有稳定业务类型时才压成安全字符串，例如第三方客户端边界。不要把
  `Box<dyn Error>` 或 `anyhow` 作为整个项目的通用返回类型；异步任务中的错误必须满足 `Send` 约束。
- `JoinError`、锁中毒和通道关闭是不同失败。不得统一描述成普通下载失败；已经结束的 UI 弱引用、
  正常取消等情况按生命周期规则忽略或处理，不制造误导性错误弹窗。

## 4. 用户界面映射

所有经 `AppRuntime` 报告的 `LauncherError` 通过 `LauncherError::ui_msg()` 转为
`(frontend::MsgID, String)`：

1. `MsgID` 选择稳定的本地化类别，正文在 Slint 中用 `@tr` 定义。
2. `detail` 只包含可选的技术明细；类别本身已表达的信息不重复传递。
3. 新增或改变错误类别时，同步检查 Rust `MsgID`、Slint `MsgID`、`msg_box.rs` 的映射以及
   `dialogs/msg-box-dialog.slint` 的状态与译文，并更新翻译文件。
4. 不在 Rust 中硬编码面向用户的完整句子，不通过解析 `Display` 或 `detail` 字符串驱动业务逻辑。
5. 用户可恢复的问题给出明确下一步；内部通道、同步和状态不一致提示重试或重启。错误日志保留
   技术上下文，消息窗口复用，避免连续错误叠加窗口。
6. `Unknown` 只用于真正无法归类的内部状态。若已有明确原因，应新增结构化变体或安全详情，不能
   用 `Unknown` 隐藏底层错误。

## 5. 敏感信息与日志

- 错误文本、日志和 UI 明细不得包含 access token、refresh token、设备码、账号或外置登录密码、代理凭据、签名 URL 或查询参数。进入 `LauncherError` 和 `DownloadTaskError` 的 `reqwest::Error` 必须先调用 `without_url()`；结构化 HTTP 状态错误不保存 URL。
- 代理格式错误、外置验证服务器地址错误、认证凭据无效、无角色与服务器拒绝分别映射至 `MsgID::InvalidProxy`、`MsgID::InvalidAuthServer`、`MsgID::AuthInvalidCredentials`、`MsgID::AuthNoProfile` 与 `MsgID::AuthServerRejected`。
- 远端响应正文不是默认可信的错误详情，可能回显请求参数、令牌或大段 HTML。资源接口只保留 HTTP
  状态；其他接口若确需正文，先限制长度并清理敏感字段。
- 文件路径、实例 ID、协议字段名和 SHA-1 预期/实际值可作为诊断信息。不得把远端项目内容当作可
  安全展示的文本而不加审查。
- 可预期的离线、校验失败或任务取消按现有业务策略处理：允许离线回退时记录警告并继续，不把
  已恢复的问题作为致命错误重复上报；已知摘要不匹配仍必须失败并清理坏文件。

## 6. 测试与检查清单

错误测试放在对应 crate 的 `tests/`，不依赖外网或真实用户数据。至少覆盖本次改变的行为，而非
只检查能否编译：

- `From` 转换选择正确变体，`Error::source()` 在应保留来源时可用，领域错误不伪造来源。
- 错误详情不含 URL、令牌或响应正文；路径和字段名等预期上下文仍存在。
- 新错误类别的 `ui_msg()` 映射和详情正确，Slint 文案与翻译同步。
- 下载重试、取消、HTTP 状态和 SHA-1 不匹配保持原有状态机行为，失败文件按约定清理。
- 外部输出无法解析时返回错误而不是 panic。

从仓库根目录执行：

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo test --workspace
git diff --check
```

只修改局部 crate 时可先运行对应测试，但跨 crate 错误转换最终必须运行工作区检查。交付时注明
实际完成的命令及未验证的平台或界面交互。
