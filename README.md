# CE Minecraft Launcher (CEMCL)
a2559fb's Minecraft: Java Edition Launcher

语言：简体中文 | [English](README_EN.md)

## 项目介绍
使用Rust和Slint开发的Minecraft Java版启动器

## 实例和模组

1. 点击「游戏」中的版本卡片，在实例列表中点「添加」即可自动命名并选中新实例。要重命名，选中自定义实例，进入「编辑」修改「实例名称」并保存，模组和存档会随目录一同迁移。实例名称只需在同一版本下唯一。首页显示版本号或“实例名（版本号）”，实例列表中的“默认”不可改名。其他实例未单独设置的选项跟随默认实例，再跟随全局配置。只有默认实例可以关闭版本隔离；关闭期间其他实例暂停使用，重新开启后恢复，不删除数据。
2. 在「资源」页选择目标实例下载模组，或将 `.jar` 放到游戏目录的 `instances/<版本>/<实例名>/mods/` 下。选中实例，在「管理」中刷新列表，启用、禁用或删除文件。旧版非隔离配置仍共用游戏根目录的 `mods/`，操作会影响所有共享该目录的版本。
3. 选中模组后，「安装前置」递归补齐必需依赖，「更新」同时检查所选模组及其必需依赖。两者会向 Modrinth 发送当前实例的模组文件哈希，不上传文件。未被 Modrinth 收录的文件仍可在本地管理。若出现版本冲突或必需前置已禁用，请先按详情处理。
4. 在实例列表上方点「切换加载器」，选择同系列加载器版本。启动器会自动安装，校验成功后整组实例一起切换，版本名和实例目录不变。切换前建议备份存档，并确认模组兼容性。若要同时使用不同加载器版本，可在「游戏 → 添加」中单独安装另一个版本。
5. 自定义实例可在「编辑」中单独删除，默认实例不能单独删除。要删除整个版本，在实例列表上方点「删除版本」，核对版本名后点「删除版本及全部实例」。此操作会删除该版本下所有实例（包括暂停中的实例）的模组和配置，各实例独立的存档会自动移到游戏根目录的 `saves`，重名时自动编号且不覆盖已有存档；共享游戏数据不受影响。请先备份。

## 构建
1. 安装Rust
2. 克隆此仓库
   ```sh
   git clone https://github.com/a2559fb/CEMCL.git
   ```
3. 构建
   ```sh
   # 构建Debug版
   cargo build
   # 构建Release版
   cargo build --release
   ```
4. 生成安装包（可选，产物位于 `dist/`）
   ```sh
   # Linux：deb、rpm 和 Arch 包，需要 nfpm
   sh packaging/linux/package.sh
   # macOS：DMG
   sh packaging/macos/package.sh
   # Windows：安装程序，需要 Inno Setup 6
   pwsh packaging/windows/package.ps1
   ```
   推送 `v*` 标签后，GitHub Actions 会自动构建全部安装包并创建草稿 Release。

## 文档
[文档](https://a2559fb.github.io/CEMCL/docs)

## 翻译
运行`crates/frontend/update_tranlations.sh`以更新po文件。

## 路线图
1. 基础功能开发（0.1.x及0.2.x已基本完成）
2. UI优化、功能完善（0.3.x正在开发）
3. 更多模块

## 鸣谢
1. [BMCLAPI2](https://bmclapidoc.bangbang93.com/)：forge下载
2. [base64](https://crates.io/crates/base64)：皮肤数据解码
3. [clipboard](https://crates.io/crates/clipboard)：剪切板
4. [env_logger](https://crates.io/crates/env_logger)：输出日志
5. [futures](https://crates.io/crates/futures)：异步
6. [log](https://crates.io/crates/log)：输出日志
7. [png](https://crates.io/crates/png)：皮肤贴图解码
8. [reqwest](https://crates.io/crates/reqwest)：下载
9. [serde_json](https://crates.io/crates/serde_json)：JSON解析
10. [sha1](https://crates.io/crates/sha1)：文件哈希校验
11. [slint](https://crates.io/crates/slint)：GUI框架
12. [tokio](https://crates.io/crates/tokio)：异步
13. [uuid](https://crates.io/crates/uuid)：UUID生成
14. [webbrowser](https://crates.io/crates/webbrowser)：打开浏览器
15. [zip](https://crates.io/crates/zip)：解压缩
16. [Modrinth](https://modrinth.com/)：Mod、整合包与光影信息及文件
17. [MCIM](https://www.mcimirror.top/)：Modrinth 与 CurseForge 镜像

## 许可证
Apache License 2.0
