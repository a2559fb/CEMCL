<script setup lang="ts">
import { computed } from 'vue'
import {
  GITHUB_ACTIONS_URL,
  GITHUB_RELEASES_URL,
  classifyAsset,
  extractLocalizedReleaseNotes,
  formatDate,
  formatFileSize,
  renderReleaseMarkdown,
  type ClassifiedAsset,
  type ReleaseInfo,
} from '../../data/releases'
import { useReleases } from '../../data/useReleases'

const props = withDefaults(
  defineProps<{
    locale?: 'zh' | 'en'
    channel?: 'stable' | 'prerelease'
  }>(),
  {
    locale: 'zh',
    channel: 'stable',
  },
)

const isZh = computed(() => props.locale !== 'en')
const { snapshot, detectedOs, refreshing, refreshError, refreshReleases } = useReleases()

const t = computed(() =>
  isZh.value
    ? {
        latest: '最新',
        prerelease: '预发布',
        recommended: '推荐',
        refresh: '刷新',
        refreshing: '刷新中',
        refreshFailed: '刷新失败，当前保留已有数据。',
        fallbackNotice: '当前显示离线缓存数据，可刷新或前往',
        checksums: '校验文件',
        otherAssets: '其他文件',
        noAssets: '当前版本未附带可下载文件，请前往 GitHub Release 查看。',
        noPrerelease: '当前暂无预发布版本，可通过 GitHub Actions 获取构建产物。',
        noNotes: '暂无更新说明。',
        openRelease: 'GitHub Release ↗',
        windows: 'Windows',
        macos: 'macOS',
        linux: 'Linux',
      }
    : {
        latest: 'Latest',
        prerelease: 'Pre-release',
        recommended: 'Recommended',
        refresh: 'Refresh',
        refreshing: 'Refreshing',
        refreshFailed: 'Refresh failed. Showing existing data.',
        fallbackNotice: 'Showing cached build data. Refresh or visit',
        checksums: 'Checksums',
        otherAssets: 'Other',
        noAssets: 'No downloadable assets are attached to this release.',
        noPrerelease: 'No pre-release is currently published. Artifacts are available on GitHub Actions.',
        noNotes: 'No release notes provided.',
        openRelease: 'GitHub Release ↗',
        windows: 'Windows',
        macos: 'macOS',
        linux: 'Linux',
      },
)

const release = computed<ReleaseInfo | null>(() => {
  const list = snapshot.value.releases
  if (list.length === 0) return null
  if (props.channel === 'prerelease') {
    return list.find((r) => r.prerelease) ?? null
  }
  return list.find((r) => !r.prerelease) ?? list[0]
})

const localizedNotesHtml = computed(() => {
  if (!release.value) return ''
  const extracted = extractLocalizedReleaseNotes(release.value.body, props.locale)
  return renderReleaseMarkdown(extracted)
})

const groupedAssets = computed(() => {
  const groups: Record<'windows' | 'macos' | 'linux' | 'checksum' | 'other', ClassifiedAsset[]> = {
    windows: [],
    macos: [],
    linux: [],
    checksum: [],
    other: [],
  }
  if (!release.value) return groups

  for (const asset of release.value.assets) {
    const classified = classifyAsset(asset)
    groups[classified.platform].push(classified)
  }
  for (const key of Object.keys(groups) as Array<keyof typeof groups>) {
    groups[key].sort((a, b) => a.priority - b.priority || a.name.localeCompare(b.name))
  }
  return groups
})

const platformCards = computed(() => {
  const cards: Array<{ id: 'windows' | 'macos' | 'linux'; title: string; assets: ClassifiedAsset[] }> = [
    { id: 'windows', title: t.value.windows, assets: groupedAssets.value.windows },
    { id: 'macos', title: t.value.macos, assets: groupedAssets.value.macos },
    { id: 'linux', title: t.value.linux, assets: groupedAssets.value.linux },
  ]
  return cards.filter((card) => card.assets.length > 0)
})

const hasAnyAssets = computed(() => (release.value?.assets.length ?? 0) > 0)

function assetLabel(asset: ClassifiedAsset): string {
  return isZh.value ? asset.labelZh : asset.labelEn
}
</script>

<template>
  <div class="release-downloads">
    <template v-if="release">
      <div class="release-panel">
        <div class="release-head">
          <div class="release-meta">
            <span class="release-tag">{{ release.tagName }}</span>
            <span class="status-badge" :class="{ prerelease: release.prerelease }">
              {{ release.prerelease ? t.prerelease : t.latest }}
            </span>
            <span v-if="release.publishedAt" class="release-date">
              {{ formatDate(release.publishedAt, props.locale) }}
            </span>
          </div>
          <div class="release-actions">
            <a
              class="action-btn"
              :href="release.htmlUrl"
              target="_blank"
              rel="noopener noreferrer"
            >
              GitHub ↗
            </a>
            <button
              type="button"
              class="action-btn"
              :disabled="refreshing"
              @click="refreshReleases(true)"
            >
              {{ refreshing ? t.refreshing : t.refresh }}
            </button>
          </div>
        </div>

        <div class="release-body">
          <div v-if="localizedNotesHtml" class="release-notes" v-html="localizedNotesHtml" />
          <p v-else class="notes-empty">{{ t.noNotes }}</p>
        </div>
      </div>

      <p v-if="props.channel === 'stable' && snapshot.isFallback" class="status-note">
        {{ t.fallbackNotice }}
        <a :href="GITHUB_RELEASES_URL" target="_blank" rel="noopener noreferrer">GitHub Releases</a>.
      </p>
      <p v-if="props.channel === 'stable' && refreshError" class="status-note is-error">
        {{ t.refreshFailed }}
      </p>

      <div v-if="platformCards.length > 0" class="platform-grid">
        <section
          v-for="card in platformCards"
          :key="card.id"
          class="platform-card"
          :class="{ recommended: detectedOs === card.id }"
        >
          <div class="platform-head">
            <span class="platform-title">{{ card.title }}</span>
            <span v-if="detectedOs === card.id" class="rec-badge">
              {{ t.recommended }}
            </span>
          </div>
          <div class="asset-list">
            <a
              v-for="asset in card.assets"
              :key="asset.downloadUrl"
              class="asset-link"
              :href="asset.downloadUrl"
              :title="asset.name"
              rel="noopener noreferrer"
            >
              <span class="asset-label">{{ assetLabel(asset) }}</span>
              <span class="asset-right">
                <span class="asset-badge">{{ asset.badge }}</span>
                <span v-if="formatFileSize(asset.size)" class="asset-size">
                  {{ formatFileSize(asset.size) }}
                </span>
              </span>
            </a>
          </div>
        </section>
      </div>

      <div v-else-if="!hasAnyAssets" class="empty-box">
        <span>{{ t.noAssets }}</span>
        <a :href="release.htmlUrl" target="_blank" rel="noopener noreferrer">{{ t.openRelease }}</a>
      </div>

      <div v-if="groupedAssets.checksum.length > 0 || groupedAssets.other.length > 0" class="extra-row">
        <template v-if="groupedAssets.checksum.length > 0">
          <span class="extra-label">{{ t.checksums }}:</span>
          <a
            v-for="asset in groupedAssets.checksum"
            :key="asset.downloadUrl"
            class="extra-link"
            :href="asset.downloadUrl"
            rel="noopener noreferrer"
          >
            {{ asset.name }}<span v-if="formatFileSize(asset.size)" class="extra-size"> ({{ formatFileSize(asset.size) }})</span>
          </a>
        </template>
        <template v-if="groupedAssets.other.length > 0">
          <span class="extra-label">{{ t.otherAssets }}:</span>
          <a
            v-for="asset in groupedAssets.other"
            :key="asset.downloadUrl"
            class="extra-link"
            :href="asset.downloadUrl"
            rel="noopener noreferrer"
          >
            {{ asset.name }}<span v-if="formatFileSize(asset.size)" class="extra-size"> ({{ formatFileSize(asset.size) }})</span>
          </a>
        </template>
      </div>
    </template>

    <div v-else-if="props.channel === 'prerelease'" class="empty-box">
      <span>{{ t.noPrerelease }}</span>
      <a :href="GITHUB_ACTIONS_URL" target="_blank" rel="noopener noreferrer">GitHub Actions ↗</a>
    </div>
  </div>
</template>

<style scoped>
.release-downloads {
  margin: 0.75rem 0 1rem;
  display: flex;
  flex-direction: column;
  gap: 0.65rem;
}

.release-panel {
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
  overflow: hidden;
}

.release-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 0.5rem;
  padding: 0.65rem 0.9rem;
  border-bottom: 1px solid var(--vp-c-divider);
}

.release-meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.5rem;
}

.release-tag {
  font-size: 1.05rem;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.status-badge {
  display: inline-flex;
  align-items: center;
  padding: 0.1rem 0.45rem;
  border-radius: 999px;
  font-size: 0.72rem;
  font-weight: 600;
  color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-soft);
}

.status-badge.prerelease {
  color: var(--vp-c-warning-1);
  background: var(--vp-c-warning-soft);
}

.release-date {
  font-size: 0.82rem;
  color: var(--vp-c-text-2);
}

.release-actions {
  display: flex;
  align-items: center;
  gap: 0.4rem;
}

.action-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 0.24rem 0.6rem;
  border-radius: 6px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg);
  color: var(--vp-c-text-1);
  font-size: 0.78rem;
  font-weight: 500;
  text-decoration: none;
  cursor: pointer;
  transition: border-color 0.2s, color 0.2s;
}

.action-btn:hover:not(:disabled) {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-brand-1);
}

.action-btn:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

.release-body {
  padding: 0.7rem 0.9rem;
}

.notes-empty {
  margin: 0;
  font-size: 0.88rem;
  color: var(--vp-c-text-2);
}

.release-notes :deep(h4),
.release-notes :deep(h5) {
  margin: 0.55rem 0 0.25rem;
  font-size: 0.88rem;
  font-weight: 600;
  color: var(--vp-c-text-1);
}

.release-notes :deep(h4:first-child),
.release-notes :deep(h5:first-child) {
  margin-top: 0;
}

.release-notes :deep(p),
.release-notes :deep(ul),
.release-notes :deep(ol),
.release-notes :deep(blockquote) {
  margin: 0.25rem 0;
  font-size: 0.88rem;
  line-height: 1.55;
  color: var(--vp-c-text-1);
}

.release-notes :deep(ul),
.release-notes :deep(ol) {
  padding-left: 1.25rem;
}

.release-notes :deep(li) {
  margin: 0.1rem 0;
}

.release-notes :deep(code) {
  padding: 0.08rem 0.3rem;
  border-radius: 4px;
  background: var(--vp-c-bg-alt);
  font-family: var(--vp-font-family-mono);
  font-size: 0.84em;
}

.release-notes :deep(a) {
  color: var(--vp-c-brand-1);
  text-decoration: underline;
}

.release-notes :deep(blockquote) {
  padding-left: 0.7rem;
  border-left: 2px solid var(--vp-c-divider);
  color: var(--vp-c-text-2);
}

.status-note {
  margin: 0;
  font-size: 0.8rem;
  color: var(--vp-c-text-2);
}

.status-note.is-error {
  color: var(--vp-c-danger-1);
}

.status-note a {
  color: var(--vp-c-brand-1);
}

.platform-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(195px, 1fr));
  gap: 0.6rem;
}

.platform-card {
  display: flex;
  flex-direction: column;
  gap: 0.45rem;
  padding: 0.65rem 0.75rem;
  border: 1px solid var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
}

.platform-card.recommended {
  border-color: var(--vp-c-brand-1);
}

.platform-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 0.4rem;
}

.platform-title {
  font-size: 0.88rem;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.rec-badge {
  font-size: 0.68rem;
  font-weight: 600;
  padding: 0.06rem 0.4rem;
  border-radius: 999px;
  color: #fff;
  background: var(--vp-c-brand-1);
}

.asset-list {
  display: flex;
  flex-direction: column;
  gap: 0.35rem;
}

.asset-link {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 0.4rem;
  padding: 0.4rem 0.55rem;
  border-radius: 6px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg);
  color: var(--vp-c-text-1);
  text-decoration: none;
  font-size: 0.82rem;
  transition: border-color 0.2s, background-color 0.2s;
}

.asset-link:hover {
  border-color: var(--vp-c-brand-1);
  background: var(--vp-c-bg-alt);
}

.asset-label {
  min-width: 0;
  font-weight: 500;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.asset-right {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
}

.asset-badge {
  padding: 0.05rem 0.32rem;
  border-radius: 4px;
  font-size: 0.68rem;
  font-weight: 600;
  font-family: var(--vp-font-family-mono);
  color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-soft);
}

.asset-size {
  font-size: 0.72rem;
  color: var(--vp-c-text-2);
}

.extra-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.4rem 0.75rem;
  font-size: 0.78rem;
  color: var(--vp-c-text-2);
}

.extra-label {
  font-weight: 600;
}

.extra-link {
  font-family: var(--vp-font-family-mono);
  color: var(--vp-c-text-2);
  text-decoration: none;
}

.extra-link:hover {
  color: var(--vp-c-brand-1);
  text-decoration: underline;
}

.extra-size {
  opacity: 0.85;
}

.empty-box {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 0.5rem;
  padding: 0.65rem 0.85rem;
  border: 1px dashed var(--vp-c-divider);
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
  font-size: 0.84rem;
  color: var(--vp-c-text-2);
}

.empty-box a {
  color: var(--vp-c-brand-1);
  font-weight: 500;
  text-decoration: none;
}

.empty-box a:hover {
  text-decoration: underline;
}
</style>
