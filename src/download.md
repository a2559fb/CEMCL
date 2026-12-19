# 下载
**强烈建议从最新源代码构建。**

## Release

### v0.4.0

#### 更新日志
1. 新增资源下载页，支持搜索、筛选并下载 Mod、整合包和光影。
2. 支持 Quilt 与 NeoForge 加载器。
3. 全新动画界面与页面路由，主按钮更醒目。
4. 优化错误提示、下载进度与性能。
5. 改进 Java 列表与版本选择，支持为单个游戏设置 Java。
6. 修复下载任务重复、文件校验和部分界面问题。
7. 升级 Skia 渲染器与依赖。

**下载链接：**
[Linux](https://github.com/a2559fb/CEMCL/releases/download/v0.4.0/cemcl-0.4.0-linux-x86_64) |
[macOS](https://github.com/a2559fb/CEMCL/releases/download/v0.4.0/cemcl-0.4.0-macos-arm64) |
[Windows](https://github.com/a2559fb/CEMCL/releases/download/v0.4.0/cemcl-0.4.0-windows-x86_64.exe)

## GitHub CI
请前往[GitHub Actions](https://github.com/a2559fb/CEMCL/actions)获取。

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
