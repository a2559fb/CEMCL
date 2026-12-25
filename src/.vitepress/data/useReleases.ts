import { onMounted, ref } from 'vue'
import { data as initialSnapshot } from './releases.data'
import {
  GITHUB_RELEASES_API,
  normalizeGitHubReleases,
  type ReleaseInfo,
  type ReleaseSnapshot,
} from './releases'

const CACHE_KEY = 'cemcl-gh-releases-v2'
const CACHE_TTL_MS = 5 * 60 * 1000

const snapshot = ref<ReleaseSnapshot>(initialSnapshot)
const detectedOs = ref<'windows' | 'macos' | 'linux' | null>(null)
const refreshing = ref(false)
const refreshError = ref(false)

let initialized = false
let inflight: Promise<void> | null = null

function readCachedReleases(): ReleaseSnapshot | null {
  try {
    const raw = sessionStorage.getItem(CACHE_KEY)
    if (!raw) return null
    const parsed = JSON.parse(raw) as { savedAt?: number; releases?: ReleaseInfo[] }
    if (!parsed || typeof parsed.savedAt !== 'number' || !Array.isArray(parsed.releases)) {
      return null
    }
    if (Date.now() - parsed.savedAt > CACHE_TTL_MS || parsed.releases.length === 0) {
      return null
    }
    return {
      releases: parsed.releases,
      fetchedAt: new Date(parsed.savedAt).toISOString(),
      isFallback: false,
    }
  } catch {
    return null
  }
}

function writeCachedReleases(releases: ReleaseInfo[]) {
  try {
    sessionStorage.setItem(CACHE_KEY, JSON.stringify({ savedAt: Date.now(), releases }))
  } catch {
    // Ignore storage quota or privacy-mode errors.
  }
}

function detectClientOs() {
  const nav = navigator as Navigator & { userAgentData?: { platform?: string } }
  const rawPlatform = `${nav.userAgentData?.platform ?? ''} ${navigator.userAgent ?? ''}`.toLowerCase()
  if (rawPlatform.includes('win')) {
    detectedOs.value = 'windows'
  } else if (rawPlatform.includes('mac')) {
    detectedOs.value = 'macos'
  } else if (rawPlatform.includes('linux')) {
    detectedOs.value = 'linux'
  }
}

export async function refreshReleases(force = false): Promise<void> {
  if (typeof window === 'undefined') return
  if (inflight) return inflight

  if (!force) {
    const cached = readCachedReleases()
    if (cached) {
      snapshot.value = cached
      return
    }
  }

  refreshing.value = true
  refreshError.value = false

  inflight = (async () => {
    try {
      const res = await fetch(GITHUB_RELEASES_API, {
        headers: {
          Accept: 'application/vnd.github+json',
        },
        signal: AbortSignal.timeout(8000),
      })
      if (!res.ok) {
        throw new Error(`HTTP ${res.status}`)
      }
      const raw = await res.json()
      const releases = normalizeGitHubReleases(raw)
      if (releases.length === 0) {
        throw new Error('Empty release list')
      }
      snapshot.value = {
        releases,
        fetchedAt: new Date().toISOString(),
        isFallback: false,
      }
      writeCachedReleases(releases)
    } catch {
      if (force) {
        refreshError.value = true
      }
    } finally {
      refreshing.value = false
      inflight = null
    }
  })()

  return inflight
}

export function useReleases() {
  onMounted(() => {
    if (typeof window === 'undefined') return
    if (!initialized) {
      initialized = true
      detectClientOs()
      void refreshReleases(false)
    }
  })

  return {
    snapshot,
    detectedOs,
    refreshing,
    refreshError,
    refreshReleases,
  }
}
