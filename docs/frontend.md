# 界面与翻译规范

本文定义 CEMCL 前端的页面结构、组件、窗口对话框与文案翻译细则。
模块边界与运行时硬约束见 [AGENTS.md](../AGENTS.md)。以下 Slint 路径均相对 [crates/frontend/res/ui/](../crates/frontend/res/ui/)。

## 1. 入口与页面导航

- [build.rs](../crates/frontend/build.rs) 从 `res/ui/app-window.slint` 编译 Fluent 风格界面并打包翻译。
- 新增公共组件、页面、对话框分别通过 `components/components.slint`、`pages/pages.slint`、`dialogs/dialogs.slint` 导出；
  跨目录从对应入口导入，Rust 需要的类型从 [app-window.slint](../crates/frontend/res/ui/app-window.slint) 重新导出。
- 主窗口左侧为 `SideBar`，右侧为 `TitleBar` 和页面容器，页面用 `if (side-bar.current-index == N)` 切换。
  改动页面时同步调整侧栏模型、`page-titles`、页面分支和 `index-changed(from, to)`，标题只在标题栏显示。
- 当前页面顺序：账号（0）、首页（1，默认）、游戏（2）、下载（3）、资源（4，进入时按需首次搜索）、Java（5）、设置（6，离开时保存配置）。
- 首页、下载页、设置页共享 `progress-mode`（`0` 按大小、`1` 按数量、`2` 同时显示），改动时同步检查配置转换。

## 2. 二级页、表单与异步状态

- 页面属性按需用 `<=>` 双向绑定，回调转发给根窗口；需要跨页面保留的状态放在窗口模型中。
- 二级页用 `AnimatedPage` 切换，复用 `PageHeader` 返回，确保退出的详情层不拦截列表操作。仅消息、确认（含 `AskID::DownloadJavaConfirm`）、安装进度与实时游戏日志（`GameLogDialog`，缓冲区由 [game_log.rs](../crates/frontend/src/game_log.rs) 维护，从设置页常规设置的「打开日志」入口打开，空状态区分暂无输出与筛选无匹配）保留独立窗口。
- 添加账号（分段切换离线、微软 OAuth、`authlib-injector` 外置登录及多角色选择）、添加 Java、下载 Java、添加/编辑/复制游戏通过 [forms.rs](../crates/frontend/src/forms.rs) 收发带请求编号的 `UICommand::Form` 和 `UIUpdate::Form`；返回或切换选项后丢弃过期响应，成功才退出表单。
- 添加游戏先选版本和加载器，再与编辑页共用配置表单；编辑和确认删除按实例键定位。
  游戏先按版本卡片分组（支持导入整合包）再按实例展示；实例页保留创建等明确按钮，删除版本、切换整组加载器放在标题栏同一行，实例行以「管理」为主操作，旁边带悬停提示的居中下拉箭头与整行右键菜单提供编辑、复制和打开目录。管理页按分类切换模组、光影包与资源包，「刷新」与「打开目录」下拉按钮放在工具栏，文件启用的状态胶囊可直接切换启用/禁用，旁边箭头与右键菜单提供更新、安装前置和删除（仅模组包含更新与安装前置）。
- 账号编辑页对微软与外置账号令牌默认脱敏且只读；`Other` 类型默认掩码并提供显示/隐藏切换。
- 资源页选择整合包时允许在无已有实例情况下直接下载并触发自动安装。
- 游戏目录、Java 目录、自定义实例图标、整合包导入和日志导出经 `BrowseTarget` 调用系统原生对话框。
- 设置页使用分节卡片（`FormSection`）组织：镜像预设默认收起自定义源地址（选择「自定义」或配置非预设源时展开）；全局代理支持回车或「应用」提交；内存分配提供 `xms`/`xmx` 校验与紧凑的系统内存推荐栏；「关于」页支持滚动，合并应用标识与更新操作卡片。
- 加载列表时保留表格占位并覆盖加载提示；切换上游选项时清空依赖列表和旧选中行，丢弃与当前选择不符的返回值；加载中、内存校验不通过或选择不完整时禁止确认。

## 3. 视觉与布局控件

- 颜色用 `Palette`，常规间距用 `StyleMetrics.layout-spacing`，外边距用 `StyleMetrics.layout-padding`。
- 卡片用 `RoundedBackground`（`Palette.control-background`、`8px` 圆角、`1phx` 浅描边 `Palette.foreground.with-alpha(0.07)`），卡片内部区块以 `CardDivider`（`1phx`、`Palette.foreground.with-alpha(0.06)`）分隔而不再嵌套异色子卡片；复用 `Title`、`SubTitle`、`SectionTitle` 区分层级，避免复制字号、字重和主题色。
- 分节设置与配置表单优先用 `FormSection` 卡片内嵌 `GridLayout` 与 `MyText`（`SettingsGroup` 用于紧凑嵌套表单如账号编辑），`ScrollView` 内容右侧留出滚动条间距，全宽提示、校验错误与内嵌操作栏置于 `GridLayout` 之外；按钮行用 `HorizontalSpacing` 或 `alignment: end` 右对齐。
- 表格用 `StandardTableView`，自定义行用 `ListView`；Rust 在 `ui_*` 中构造模型，Fluent `ComboBox` 使用字符串列表，Java 选择复用 `JavaVersionSelector`。
- 用 `states` 表达状态文案及悬停、按下、选中反馈，用 `enabled` 约束操作，互斥内容用条件实例化。
- 次要操作复用 `MenuPopup` / `MenuDropdown` / `MenuButton`（[action-menu.slint](../crates/frontend/res/ui/components/action-menu.slint)），以 `MenuAction` 数据驱动紧凑弹出菜单，行尾箭头与整行右键菜单共用同一动作列表；触发器使用带目标名称的可访问标签与悬停提示，箭头使用居中绘制的图标，工具按钮保留明确文案，避免叠加通用「⋯」按钮，删除确认与主提交保留明确按钮。

## 4. 无边框窗口与对话框

Linux 默认优先使用 Skia OpenGL，初始化失败时由 Slint 回退。关闭主窗口或收到 `UIUpdate::Quit` 时退出事件循环，不等待独立对话框关闭；单独关闭对话框不影响主窗口。

1. 主窗口和对话框统一使用 `no-frame: true`、`resize-border-width: 5px`。`WindowFrame` 铺满窗口并最后绘制 `1phx` 的浅色描边（`Palette.foreground.with-alpha(0.11)`）；外层布局去掉多余内边距，让标题栏贴边，内容区单独留白。
2. 复用 `40px` 高的 `TitleBar` 和 `46×40px` 窗口按钮；根窗口处理最小化、最大化、还原和关闭，关闭按钮保留红底白图标悬停反馈；自绘按钮提供 `accessible-role` 和随状态变化的本地化标签。
3. 拖动区与按钮并列，保留指针坐标边界判断。每个窗口都要绑定 `on_drag_window` 到 [ui::drag_window](../crates/frontend/src/ui.rs)；winit 拖动成功后保留窗口外的 `PointerReleased`，避免窗口管理器接管指针后后续点击继续触发拖动。
4. `Dialog` 设置 `padding: 0px`，唯一主子元素为 `WindowFrame`，内层纵向放置标题栏和内容；标题栏只保留关闭按钮，标题与窗口 `title` 共用译文；底部按钮放入内容区自己的右对齐布局，显式声明 Rust 要绑定的回调，嵌套按钮不用 `dialog-button-role`。
5. Rust 在 UI 线程创建对话框、设置属性、绑定回调后再 `show()`。后台更新沿用弱引用，避免回调强引用窗口自身；关闭后再收到更新不得重新打开已关闭的对话框。

## 5. 文案与翻译

- 所有新增或修改的用户可见文案（含占位符、错误提示、无障碍标签和动态后缀）都在 Slint 中用 `@tr("...")` 定义；用带参数的完整消息表达语序，原始技术明细可保留原文。
- Rust 需要译文时用 `out property <string> xxx-text: @tr("...");` 暴露，在 UI 线程读取 getter（参考 [java.rs](../crates/frontend/src/java.rs)）。
- 在装有 `slint-tr-extractor` 和 GNU gettext 的环境中，从仓库根目录执行（[update_translations.sh](../crates/frontend/update_translations.sh) 依赖当前目录和 GNU `find` 默认搜索路径行为，以下为 POSIX shell）：

  ```sh
  (cd crates/frontend && sh update_translations.sh)
  msgfmt --check -o /dev/null crates/frontend/res/translation/zh_CN/LC_MESSAGES/frontend.po
  ```

- 先运行脚本，人工补全中文、核对上下文及占位符，确认译文后移除对应的 `#, fuzzy`，再运行检查命令。同时提交 `frontend.pot` 与 `zh_CN/LC_MESSAGES/frontend.po` 的相关变化。
