# CEMCL 在线文档规范

本文件适用于 CEMCL `docs` 分支（面向终端用户的 VitePress / GitHub Pages 在线文档站点），与 `main` 分支面向开发维护的开发文档（`docs/`）职责隔离、互不混写。依赖版本查 [package.json](package.json)，不在本文中维护版本号、文件计数或历史变更记录。

## 1. 目录结构与工程约束

| 路径 | 职责 |
| --- | --- |
| [src/](src/) | 简体中文站点根目录页面与文档（默认语言） |
| [src/en/](src/en/) | 与中文页面一一对应的英文站点 |
| [src/.vitepress/config.mts](src/.vitepress/config.mts) | 站点配置（导航、侧边栏、本地搜索、语言、图标） |
| [src/.vitepress/data/](src/.vitepress/data/) | GitHub Releases 构建期加载器、解析/分类/渲染函数与共享客户端状态 |
| [src/.vitepress/theme/](src/.vitepress/theme/) | 主题扩展、品牌样式与 `ReleaseDownloads` 组件 |
| [src/public/](src/public/) | 静态资源（含 [icon.svg](src/public/icon.svg)） |
| [.github/workflows/jekyll-gh-pages.yml](.github/workflows/jekyll-gh-pages.yml) | GitHub Pages 构建与部署工作流 |

- VitePress 仅构建 `src/`，仓库根目录文件（包括本 `AGENTS.md`）不会被发布到站点。
- VitePress、Vue 与 Node 内置能力已满足需求时，不新增 npm 依赖。
- [package.json](package.json) 须保持 `"type": "module"`；构建期数据加载器中的相对 ESM 导入须带显式文件扩展名（如 `./releases.ts`），避免 Vite 原生配置加载器产生警告。
- `package-lock.json`、`cache/`、`dist/` 与 `node_modules/` 均被忽略，不提交至仓库。

## 2. 写作风格与内容规范

- **简洁、正式、中性**：避免对话式问候、营销修饰词与过度解释；直接陈述功能与规则。
- **描述功能而非实现**：面向用户的页面（主页、下载、文档概览、使用指南、关于）描述功能本身与用户可见行为，不堆砌源码符号、内部哈希算法、像素尺寸、JSON 继承细节等实现说明；技术参考细节仅写入专职文档（如 `config.md`）。
- **克制、避免过度追求完整**：概述性页面（主页卡片、文档概览、关于）须简短凝练，不把边缘行为或次要细节塞进单句，不在多页间重复罗列完整功能清单。必要的用户提示仅保留在对应指南章节（如离线 UUID 不可随意变更、整合包仅下载压缩包、未隔离默认实例共用根目录 `mods/`）。
- **以 `main` 实现为准**：仅记录已实现能力，不得将 `TODO` 中的未实现项表述为现有功能。
- **双语同步与格式**：任何内容、路由、导航与侧边栏变动须在 `src/` 与 `src/en/` 间同步；拼写准确（如 `cross-platform`）；代码块标注语言；路径、命令与标识符使用反引号；内部引用使用有效相对路径链接。
- **规范表述原则**：撰写或修订本规范时采用客观陈述，不以被规定页面的自身现状作为规范依据。

## 3. 页面与主题规范

### 主题与品牌

- [src/.vitepress/theme/index.ts](src/.vitepress/theme/index.ts) 扩展 `vitepress/theme-without-fonts`，加载 [font.css](src/.vitepress/theme/font.css) 与 [custom.css](src/.vitepress/theme/custom.css)，并全局注册 `ReleaseDownloads`。
- 导航栏 Logo、主页 Hero 图标与 favicon 统一复用 `src/public/icon.svg`（`head` 中的 favicon 链接须显式包含 `base` 前缀 `/CEMCL/icon.svg`）。
- 浅色与深色模式下的品牌主色须与图标色系一致。

### 主页

适用页面：[src/index.md](src/index.md)、[src/en/index.md](src/en/index.md)。

- Hero 仅配置 `name`、合并后的单一 `tagline`、`image` 与主操作按钮（下载、使用文档）；不单独设置黑色大号 `hero.text`，不添加与右上角社交图标重复的 `GitHub` 按钮。
- 每张 `features` 卡片仅用一句简短描述概括核心能力，省略次要细节（如删除时保留存档、异常退出日志提示）。

### 下载页

适用页面：[src/download.md](src/download.md)、[src/en/download.md](src/en/download.md)。

- 页面顺序固定为：最新版本（`<ReleaseDownloads channel="stable" />`）→ 小字平台注释（`.download-notes`）→ `GitHub CI`（`<ReleaseDownloads channel="prerelease" />`）→ 从源码构建与打包。
- 不展示历史版本折叠列表。
- 不设“安装说明”章节，不指导用户如何安装软件或执行校验命令；仅在最新版本下载卡片下方以 `.download-notes` 小字列出特殊平台注意事项（如 macOS 最低版本与临时签名未公证提示、Linux 构建 glibc 基线）。
- `GitHub CI` 说明保持简短中性，不列举近期具体新增功能。

### 文档区

适用目录：[src/docs/](src/docs/)、[src/en/docs/](src/en/docs/)。

- 文档概览（`index.md`）保持精简，仅保留一句话简介、快速开始步骤、目录链接与数据位置说明，不重复主页或指南的功能清单。
- 页面大纲层级固定为 `outline.level: [2, 3]`，须避免次级说明挂到错误标题下：
  - `config.md` 仅将各配置文件名（`account.json`、`config.json`、`java.json`、`versions.json`）设为 `##`；文件内部的补充说明（目录映射、继承与启动校验）使用加粗段落文本而非 `###`。
  - `changelog.md` 按时间倒序用 `##` 列出各版本；版本内的分组标签使用普通文本行而非 `###` 子标题。

### 关于页

适用页面：[src/about.md](src/about.md)、[src/en/about.md](src/en/about.md)。

- 第一节仅保留简洁的项目简介与许可证说明，不重复放置导航栏已有的下载页与 GitHub 链接。
- 技术栈仅列核心选型（语言/运行时、GUI 框架、文档框架），不列辅助依赖（如 `thiserror`）或底层格式与哈希库。
- 鸣谢按类别合并归组（如框架与工具、数据与镜像服务、Rust 生态），不逐条单列依赖。

## 4. GitHub Releases 自动化与组件约束

### 数据加载器边界

VitePress 的 `staticDataPlugin` 在运行与构建期会将 `*.data.ts` 替换为 `export const data = JSON.parse(...)` 并剥离其他导出。因此：

- 共享类型、规范化函数、产物分类、Markdown 渲染、双语提取与离线回退数据须统一置于 [releases.ts](src/.vitepress/data/releases.ts)。
- [releases.data.ts](src/.vitepress/data/releases.data.ts) 仅从 `./releases.ts` 导入并导出 `data` 与 `defineLoader(...)`。

### 构建期抓取、回退与客户端同步

- `releases.data.ts` 支持读取 `GITHUB_TOKEN` / `GH_TOKEN` 提升 API 配额，支持通过 `CEMCL_RELEASES_FILE` 注入本地 JSON 进行确定性测试；网络不可用或响应异常时自动回退至双语 `FALLBACK_SNAPSHOT`，确保离线构建不失败。
- [useReleases.ts](src/.vitepress/data/useReleases.ts) 在同页多个 `ReleaseDownloads` 实例间共享单一响应式快照，通过 `sessionStorage` 短时缓存合并并发请求。
- 客户端系统识别与浏览器请求仅在 `onMounted` 中执行，SSR 阶段不得访问 `navigator` 或修改共享状态，避免水合不一致。
- 静默后台刷新失败时不显示错误提示，保留构建期数据；仅在用户主动点击刷新失败时提示错误。

### 双语日志解析与安全渲染

- 过滤 `draft === true` 的草稿 Release 与所有非 `http://` / `https://` 协议的 URL。
- `extractLocalizedReleaseNotes` 须兼容带 `更新日志` / `Change Log` / `ChangeLog` 等标题的双语 Release 正文，按当前站点语言抽取对应段落并剥离顶层语言标题与首尾分隔线。
- `renderReleaseMarkdown` 在行内格式化前移除原文中的 `\u0000` 并转义 HTML，仅允许 `http://` 与 `https://` 链接，并循环展开暂存占位符以正确渲染嵌套行内语法（如链接内的行内代码 `` [`sha`](url) ``）。

### 卡片布局与产物分类

- [ReleaseDownloads.vue](src/.vitepress/theme/components/ReleaseDownloads.vue) 将版本号、状态标签、日期、操作按钮与本地化更新日志合并为同一面板，不再额外渲染“更新日志 / Release Notes”子标题；紧凑的平台下载卡片置于更新日志下方，单行按钮通过 `title` 属性呈现完整文件名。
- `classifyAsset` 须同时兼容安装包（Windows `setup.exe` / `.msi`、macOS 通用或分架构 `.dmg`、Linux `.deb` / `.rpm` / Arch `.pkg.tar.zst`）、独立 release 二进制（Windows `.exe`、macOS `universal` / `arm64` / `x64`、Linux）以及校验文件（`SHA256SUMS.txt`）。

## 5. 部署与验证清单

### 部署工作流

- 保持 [.github/workflows/jekyll-gh-pages.yml](.github/workflows/jekyll-gh-pages.yml) 文件名不变，以兼容 `main` 分支 `docs-release-sync.yml` 通过 `workflow_dispatch` 跨分支触发。
- 触发器保留 `push`（`docs` 分支）与 `workflow_dispatch`；向 `npm run build` 传入 `GITHUB_TOKEN`；直接上传 `./src/.vitepress/dist` 部署至 GitHub Pages，不使用 Jekyll 构建步骤，也不在 `package-lock.json` 被忽略的情况下启用 `cache: 'npm'`。

### 改动检查清单

1. **工具函数回归**（`node --experimental-strip-types` 运行隔离测试脚本）：覆盖双语日志提取、嵌套行内代码链接（不含 `\u0000` 与残留编号）、XSS 转义与非法协议拦截、草稿过滤以及全平台安装包与独立二进制分类。
2. **离线构建**：执行 `npm run build`，确认退出码为 `0`、无死链、无 Vite `configLoader` 警告，且 `src/.vitepress/dist/` 不包含根目录 `AGENTS.md`。
3. **模拟数据构建**：通过 `CEMCL_RELEASES_FILE=<mock.json> npm run build` 验证 `download.html` 与 `en/download.html` 均只显示对应语言日志、正确渲染正式版与预发布版全部产物、无历史版本与安装说明章节、HTML 特殊字符已转义；验证后重新执行普通 `npm run build` 恢复干净产物。
4. **结构与格式检查**：确认 `docs/config.html` 与 `docs/changelog.html`（中英文）不含多余 `<h3>` 标题，主页 Hero 不存在独立的 `.text` 块，相对链接有效，并执行 `git diff --check`。
