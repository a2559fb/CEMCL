export const GITHUB_OWNER = 'a2559fb'
export const GITHUB_REPO = 'CEMCL'
export const GITHUB_RELEASES_API = `https://api.github.com/repos/${GITHUB_OWNER}/${GITHUB_REPO}/releases?per_page=20`
export const GITHUB_RELEASES_URL = `https://github.com/${GITHUB_OWNER}/${GITHUB_REPO}/releases`
export const GITHUB_ACTIONS_URL = `https://github.com/${GITHUB_OWNER}/${GITHUB_REPO}/actions`

export type AssetPlatform = 'windows' | 'macos' | 'linux' | 'checksum' | 'other'

export interface ReleaseAsset {
  name: string
  size: number
  downloadUrl: string
  downloadCount: number
}

export interface ReleaseInfo {
  tagName: string
  name: string
  htmlUrl: string
  publishedAt: string
  prerelease: boolean
  body: string
  assets: ReleaseAsset[]
}

export interface ReleaseSnapshot {
  releases: ReleaseInfo[]
  fetchedAt: string
  isFallback: boolean
}

export interface ClassifiedAsset extends ReleaseAsset {
  platform: AssetPlatform
  labelZh: string
  labelEn: string
  badge: string
  priority: number
}

interface RawGitHubAsset {
  name?: unknown
  size?: unknown
  browser_download_url?: unknown
  download_count?: unknown
}

interface RawGitHubRelease {
  draft?: unknown
  tag_name?: unknown
  name?: unknown
  html_url?: unknown
  published_at?: unknown
  created_at?: unknown
  prerelease?: unknown
  body?: unknown
  assets?: unknown
}

export function normalizeGitHubReleases(raw: unknown): ReleaseInfo[] {
  if (!Array.isArray(raw)) return []

  const results: ReleaseInfo[] = []
  for (const entry of raw as RawGitHubRelease[]) {
    if (!entry || typeof entry !== 'object') continue
    if (entry.draft === true) continue
    if (typeof entry.tag_name !== 'string' || !entry.tag_name.trim()) continue

    const tagName = entry.tag_name.trim()
    const name = typeof entry.name === 'string' && entry.name.trim() ? entry.name.trim() : tagName
    const htmlUrl =
      typeof entry.html_url === 'string' && isSafeHttpUrl(entry.html_url)
        ? entry.html_url
        : `${GITHUB_RELEASES_URL}/tag/${encodeURIComponent(tagName)}`
    const publishedAt =
      typeof entry.published_at === 'string' && entry.published_at
        ? entry.published_at
        : typeof entry.created_at === 'string'
          ? entry.created_at
          : ''
    const prerelease = Boolean(entry.prerelease)
    const body = typeof entry.body === 'string' ? entry.body : ''

    const assets: ReleaseAsset[] = []
    if (Array.isArray(entry.assets)) {
      for (const rawAsset of entry.assets as RawGitHubAsset[]) {
        if (!rawAsset || typeof rawAsset !== 'object') continue
        if (typeof rawAsset.name !== 'string' || !rawAsset.name.trim()) continue
        if (
          typeof rawAsset.browser_download_url !== 'string' ||
          !isSafeHttpUrl(rawAsset.browser_download_url)
        ) {
          continue
        }
        assets.push({
          name: rawAsset.name.trim(),
          size: typeof rawAsset.size === 'number' && Number.isFinite(rawAsset.size) ? rawAsset.size : 0,
          downloadUrl: rawAsset.browser_download_url,
          downloadCount:
            typeof rawAsset.download_count === 'number' && Number.isFinite(rawAsset.download_count)
              ? rawAsset.download_count
              : 0,
        })
      }
    }

    results.push({
      tagName,
      name,
      htmlUrl,
      publishedAt,
      prerelease,
      body,
      assets,
    })
  }

  return results
}

export function classifyAsset(asset: ReleaseAsset): ClassifiedAsset {
  const n = asset.name.toLowerCase()

  if (
    n.includes('sha256') ||
    n.includes('sha512') ||
    n.includes('checksums') ||
    n.endsWith('.sha256') ||
    n.endsWith('.sig') ||
    n.endsWith('.asc')
  ) {
    return {
      ...asset,
      platform: 'checksum',
      labelZh: 'SHA-256 校验',
      labelEn: 'SHA-256',
      badge: 'SHA256',
      priority: 10,
    }
  }

  // Windows
  if (n.endsWith('setup.exe') || n.endsWith('installer.exe')) {
    return {
      ...asset,
      platform: 'windows',
      labelZh: '安装程序 (x64)',
      labelEn: 'Installer (x64)',
      badge: 'Setup',
      priority: 1,
    }
  }
  if (n.endsWith('.msi')) {
    return {
      ...asset,
      platform: 'windows',
      labelZh: 'MSI 安装包',
      labelEn: 'MSI Installer',
      badge: '.msi',
      priority: 2,
    }
  }
  if (n.endsWith('.exe')) {
    return {
      ...asset,
      platform: 'windows',
      labelZh: '可执行文件 (x64)',
      labelEn: 'Executable (x64)',
      badge: '.exe',
      priority: 3,
    }
  }
  if ((n.includes('windows') || n.includes('win')) && n.endsWith('.zip')) {
    return {
      ...asset,
      platform: 'windows',
      labelZh: '便携包',
      labelEn: 'Portable',
      badge: '.zip',
      priority: 4,
    }
  }

  // macOS
  if (n.endsWith('.dmg')) {
    if (n.includes('universal')) {
      return {
        ...asset,
        platform: 'macos',
        labelZh: '通用安装包',
        labelEn: 'Universal',
        badge: '.dmg',
        priority: 1,
      }
    }
    if (n.includes('arm64') || n.includes('aarch64')) {
      return {
        ...asset,
        platform: 'macos',
        labelZh: 'Apple Silicon',
        labelEn: 'Apple Silicon',
        badge: '.dmg',
        priority: 2,
      }
    }
    if (n.includes('x64') || n.includes('x86_64')) {
      return {
        ...asset,
        platform: 'macos',
        labelZh: 'Intel (x64)',
        labelEn: 'Intel (x64)',
        badge: '.dmg',
        priority: 3,
      }
    }
    return {
      ...asset,
      platform: 'macos',
      labelZh: '磁盘镜像',
      labelEn: 'Disk Image',
      badge: '.dmg',
      priority: 4,
    }
  }
  if (n.includes('macos') || n.includes('darwin')) {
    if (n.includes('universal')) {
      return {
        ...asset,
        platform: 'macos',
        labelZh: '通用二进制',
        labelEn: 'Universal Binary',
        badge: 'Universal',
        priority: 5,
      }
    }
    if (n.includes('arm64') || n.includes('aarch64')) {
      return {
        ...asset,
        platform: 'macos',
        labelZh: 'Apple Silicon',
        labelEn: 'Apple Silicon',
        badge: 'arm64',
        priority: 6,
      }
    }
    if (n.includes('x64') || n.includes('x86_64')) {
      return {
        ...asset,
        platform: 'macos',
        labelZh: 'Intel (x64)',
        labelEn: 'Intel (x64)',
        badge: 'x64',
        priority: 7,
      }
    }
    return {
      ...asset,
      platform: 'macos',
      labelZh: '可执行文件',
      labelEn: 'Binary',
      badge: 'macOS',
      priority: 8,
    }
  }

  // Linux
  if (n.endsWith('.deb')) {
    return {
      ...asset,
      platform: 'linux',
      labelZh: 'Debian / Ubuntu',
      labelEn: 'Debian / Ubuntu',
      badge: '.deb',
      priority: 1,
    }
  }
  if (n.endsWith('.rpm')) {
    return {
      ...asset,
      platform: 'linux',
      labelZh: 'Fedora / RHEL',
      labelEn: 'Fedora / RHEL',
      badge: '.rpm',
      priority: 2,
    }
  }
  if (n.endsWith('.pkg.tar.zst') || n.endsWith('.pkg.tar.xz')) {
    return {
      ...asset,
      platform: 'linux',
      labelZh: 'Arch Linux',
      labelEn: 'Arch Linux',
      badge: 'Arch',
      priority: 3,
    }
  }
  if (n.endsWith('.appimage')) {
    return {
      ...asset,
      platform: 'linux',
      labelZh: 'AppImage',
      labelEn: 'AppImage',
      badge: 'AppImage',
      priority: 4,
    }
  }
  if (n.includes('linux')) {
    return {
      ...asset,
      platform: 'linux',
      labelZh: '可执行文件 (x86_64)',
      labelEn: 'Binary (x86_64)',
      badge: 'Linux',
      priority: 5,
    }
  }

  const dotIdx = asset.name.lastIndexOf('.')
  const ext = dotIdx > 0 && dotIdx < asset.name.length - 1 ? asset.name.slice(dotIdx + 1).toUpperCase() : 'FILE'
  return {
    ...asset,
    platform: 'other',
    labelZh: asset.name,
    labelEn: asset.name,
    badge: ext.length <= 8 ? ext : 'FILE',
    priority: 99,
  }
}

export function formatFileSize(bytes: number): string {
  if (!bytes || !Number.isFinite(bytes) || bytes <= 0) return ''
  const units = ['B', 'KB', 'MB', 'GB']
  let value = bytes
  let unitIndex = 0
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024
    unitIndex++
  }
  if (unitIndex >= 2) {
    return `${value.toFixed(1)} ${units[unitIndex]}`
  }
  return `${Math.round(value)} ${units[unitIndex]}`
}

export function formatDate(iso: string, _locale: 'zh' | 'en' = 'zh'): string {
  if (!iso) return ''
  const match = /^(\d{4}-\d{2}-\d{2})/.exec(iso)
  return match ? match[1] : iso
}

function detectLanguageHeading(rawLine: string): { lang: 'zh' | 'en'; level: number } | null {
  const trimmed = rawLine.trim()
  let level = 0
  let label = trimmed

  const mdHeading = /^(#{1,6})\s+(.+?)\s*$/.exec(trimmed)
  if (mdHeading) {
    level = mdHeading[1].length
    label = mdHeading[2].trim()
  } else {
    const boldLabel = /^\*\*([^*]+)\*\*:?\s*$/.exec(trimmed)
    if (boldLabel) {
      level = 7
      label = boldLabel[1].trim()
    } else if (/^[\u4e00-\u9fa5A-Za-z\s'()（）:：]+$/.test(trimmed)) {
      level = 7
      label = trimmed
    } else {
      return null
    }
  }

  // Strip trailing colons and optional parenthetical notes such as "(简体中文)" or "(English)".
  const cleaned = label
    .replace(/\s*[（(][^）)]*[）)]\s*$/, '')
    .replace(/[:：]\s*$/, '')
    .trim()
    .toLowerCase()

  if (['更新日志', '更新内容', '变更日志', '更新说明', '中文'].includes(cleaned)) {
    return { lang: 'zh', level }
  }
  if (['change log', 'changelog', 'change logs', 'release notes', "what's changed", 'english'].includes(cleaned)) {
    return { lang: 'en', level }
  }
  return null
}

function trimEdgeDividers(lines: string[]): string {
  let start = 0
  let end = lines.length
  const isIgnorable = (line: string) => {
    const t = line.trim()
    return !t || /^([-*])(?:\s*\1){2,}$/.test(t)
  }
  while (start < end && isIgnorable(lines[start])) start++
  while (end > start && isIgnorable(lines[end - 1])) end--
  return lines.slice(start, end).join('\n')
}

export function extractLocalizedReleaseNotes(body: string, locale: 'zh' | 'en'): string {
  if (!body || !body.trim()) return ''

  const lines = body.replace(/\r\n?/g, '\n').split('\n')
  const markers: Array<{ index: number; lang: 'zh' | 'en'; level: number }> = []

  for (let i = 0; i < lines.length; i++) {
    const detected = detectLanguageHeading(lines[i])
    if (detected) {
      markers.push({ index: i, ...detected })
    }
  }

  if (markers.length === 0) {
    return trimEdgeDividers(lines)
  }

  const hasZh = markers.some((m) => m.lang === 'zh')
  const hasEn = markers.some((m) => m.lang === 'en')

  if (hasZh && hasEn) {
    const sections: Array<{ lang: 'zh' | 'en'; content: string }> = []
    for (let i = 0; i < markers.length; i++) {
      const current = markers[i]
      // End at the next language heading of the same or higher priority.
      let end = lines.length
      for (let j = i + 1; j < markers.length; j++) {
        if (markers[j].lang !== current.lang || markers[j].level <= current.level) {
          end = markers[j].index
          break
        }
      }
      sections.push({
        lang: current.lang,
        content: trimEdgeDividers(lines.slice(current.index + 1, end)),
      })
    }

    const matched = sections.find((s) => s.lang === locale && s.content)
    if (matched) return matched.content
    const fallback = sections.find((s) => s.content)
    if (fallback) return fallback.content
  }

  // Single-language heading: strip only the redundant top heading line.
  const first = markers[0]
  const withoutHeading = [...lines.slice(0, first.index), ...lines.slice(first.index + 1)]
  return trimEdgeDividers(withoutHeading)
}

function isSafeHttpUrl(url: string): boolean {
  return url.startsWith('https://') || url.startsWith('http://')
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

function unescapeHrefEntities(escapedUrl: string): string {
  return escapedUrl.replace(/&amp;/g, '&')
}

function formatInline(raw: string): string {
  const escaped = escapeHtml(raw.replace(/\u0000/g, ''))
  const placeholders: string[] = []
  const stash = (html: string): string => {
    const index = placeholders.length
    placeholders.push(html)
    return `\u0000${index}\u0000`
  }

  // 1. Protect inline code spans first so markers/URLs inside code are untouched.
  let out = escaped.replace(/`([^`]+)`/g, (_match, code: string) => {
    return stash(`<code>${code}</code>`)
  })

  // 2. Render Markdown links [label](url), allowing only http(s) URLs.
  out = out.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (match, label: string, url: string) => {
    const plainUrl = unescapeHrefEntities(url)
    if (!isSafeHttpUrl(plainUrl)) {
      return match
    }
    const safeLabel = formatEmphasis(label)
    return stash(`<a href="${url}" target="_blank" rel="noopener noreferrer">${safeLabel}</a>`)
  })

  // 3. Auto-link bare http(s) URLs, trimming trailing punctuation.
  out = out.replace(/https?:\/\/[^\s<]+/g, (url) => {
    let cleanUrl = url
    let trailing = ''
    while (cleanUrl.length > 0 && /[.,;:!?)]$/.test(cleanUrl)) {
      trailing = cleanUrl[cleanUrl.length - 1] + trailing
      cleanUrl = cleanUrl.slice(0, -1)
    }
    if (!isSafeHttpUrl(unescapeHrefEntities(cleanUrl))) {
      return url
    }
    return stash(`<a href="${cleanUrl}" target="_blank" rel="noopener noreferrer">${cleanUrl}</a>`) + trailing
  })

  // 4. Bold and italic emphasis.
  out = formatEmphasis(out)

  // 5. Restore protected placeholders iteratively so nested tokens (e.g. code inside links) expand.
  for (let pass = 0; pass < 4 && /\u0000\d+\u0000/.test(out); pass++) {
    out = out.replace(/\u0000(\d+)\u0000/g, (_match, index: string) => placeholders[Number(index)] ?? '')
  }
  return out
}

function formatEmphasis(text: string): string {
  let out = text.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
  out = out.replace(/__([^_]+)__/g, '<strong>$1</strong>')
  out = out.replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<em>$2</em>')
  return out
}

export function renderReleaseMarkdown(md: string): string {
  if (!md || !md.trim()) return ''

  const lines = md.replace(/\r\n?/g, '\n').split('\n')
  const blocks: string[] = []
  let listType: 'ul' | 'ol' | null = null
  let listItems: string[] = []
  let quoteLines: string[] = []
  let paragraphLines: string[] = []

  const flushParagraph = () => {
    if (paragraphLines.length === 0) return
    blocks.push(`<p>${paragraphLines.map(formatInline).join('<br>')}</p>`)
    paragraphLines = []
  }

  const flushList = () => {
    if (!listType || listItems.length === 0) {
      listType = null
      listItems = []
      return
    }
    blocks.push(`<${listType}>${listItems.map((item) => `<li>${formatInline(item)}</li>`).join('')}</${listType}>`)
    listType = null
    listItems = []
  }

  const flushQuote = () => {
    if (quoteLines.length === 0) return
    blocks.push(`<blockquote><p>${quoteLines.map(formatInline).join('<br>')}</p></blockquote>`)
    quoteLines = []
  }

  const flushAll = () => {
    flushParagraph()
    flushList()
    flushQuote()
  }

  for (const rawLine of lines) {
    const line = rawLine.trimEnd()
    const trimmed = line.trim()

    if (!trimmed) {
      flushAll()
      continue
    }

    if (/^([-*])(?:\s*\1){2,}$/.test(trimmed)) {
      flushAll()
      blocks.push('<hr>')
      continue
    }

    const headingMatch = /^(#{1,6})\s+(.*)$/.exec(trimmed)
    if (headingMatch) {
      flushAll()
      const tag = headingMatch[1].length <= 3 ? 'h4' : 'h5'
      blocks.push(`<${tag}>${formatInline(headingMatch[2].trim())}</${tag}>`)
      continue
    }

    const quoteMatch = /^>\s?(.*)$/.exec(trimmed)
    if (quoteMatch) {
      flushParagraph()
      flushList()
      quoteLines.push(quoteMatch[1])
      continue
    }

    const ulMatch = /^[-*+]\s+(.*)$/.exec(trimmed)
    if (ulMatch) {
      flushParagraph()
      flushQuote()
      if (listType !== 'ul') {
        flushList()
        listType = 'ul'
      }
      listItems.push(ulMatch[1])
      continue
    }

    const olMatch = /^\d+\.\s+(.*)$/.exec(trimmed)
    if (olMatch) {
      flushParagraph()
      flushQuote()
      if (listType !== 'ol') {
        flushList()
        listType = 'ol'
      }
      listItems.push(olMatch[1])
      continue
    }

    flushList()
    flushQuote()
    paragraphLines.push(trimmed)
  }

  flushAll()
  return blocks.join('\n')
}

export const FALLBACK_SNAPSHOT: ReleaseSnapshot = {
  releases: [
    {
      tagName: 'v0.4.0',
      name: 'v0.4.0',
      htmlUrl: `${GITHUB_RELEASES_URL}/tag/v0.4.0`,
      publishedAt: '2026-12-19T00:00:00Z',
      prerelease: false,
      body: [
        '## 更新日志',
        '1. 新增资源下载页，支持搜索、筛选并下载 Mod、整合包和光影。',
        '2. 支持 Quilt 与 NeoForge 加载器。',
        '3. 全新动画界面与页面路由，优化错误提示、下载进度与性能。',
        '4. 改进 Java 列表与版本选择，支持为单个游戏设置 Java。',
        '5. 修复下载任务重复、文件校验和部分界面问题。',
        '6. 升级 Skia 渲染器与依赖。',
        '',
        '## Change Log',
        '1. Added a resource download page with search, filtering, and downloads for mods, modpacks, and shaders.',
        '2. Added support for Quilt and NeoForge loaders.',
        '3. Introduced a new animated UI and page routing, with improved error dialogs, download progress, and performance.',
        '4. Improved the Java list and version selection, including per-game Java settings.',
        '5. Fixed duplicate download tasks, file verification, and several UI issues.',
        '6. Upgraded to the Skia renderer and updated dependencies.',
      ].join('\n'),
      assets: [
        {
          name: 'cemcl-0.4.0-linux-x86_64',
          size: 0,
          downloadUrl: `${GITHUB_RELEASES_URL}/download/v0.4.0/cemcl-0.4.0-linux-x86_64`,
          downloadCount: 0,
        },
        {
          name: 'cemcl-0.4.0-macos-arm64',
          size: 0,
          downloadUrl: `${GITHUB_RELEASES_URL}/download/v0.4.0/cemcl-0.4.0-macos-arm64`,
          downloadCount: 0,
        },
        {
          name: 'cemcl-0.4.0-windows-x86_64.exe',
          size: 0,
          downloadUrl: `${GITHUB_RELEASES_URL}/download/v0.4.0/cemcl-0.4.0-windows-x86_64.exe`,
          downloadCount: 0,
        },
      ],
    },
  ],
  fetchedAt: '2026-12-19T00:00:00Z',
  isFallback: true,
}
