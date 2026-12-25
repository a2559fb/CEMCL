import { readFile } from 'node:fs/promises'
import { defineLoader } from 'vitepress'
import {
  FALLBACK_SNAPSHOT,
  GITHUB_RELEASES_API,
  normalizeGitHubReleases,
  type ReleaseSnapshot,
} from './releases.ts'

declare const data: ReleaseSnapshot
export { data }

export default defineLoader({
  async load(): Promise<ReleaseSnapshot> {
    const localFile = process.env.CEMCL_RELEASES_FILE
    if (localFile) {
      const raw = JSON.parse(await readFile(localFile, 'utf-8'))
      const releases = normalizeGitHubReleases(raw)
      if (releases.length > 0) {
        return { releases, fetchedAt: new Date().toISOString(), isFallback: false }
      }
      return FALLBACK_SNAPSHOT
    }

    const headers: Record<string, string> = {
      Accept: 'application/vnd.github+json',
      'X-GitHub-Api-Version': '2022-11-28',
      'User-Agent': 'CEMCL-Docs',
    }
    const token = process.env.GITHUB_TOKEN || process.env.GH_TOKEN
    if (token) {
      headers.Authorization = `Bearer ${token}`
    }

    try {
      const res = await fetch(GITHUB_RELEASES_API, {
        headers,
        signal: AbortSignal.timeout(8000),
      })
      if (!res.ok) {
        throw new Error(`GitHub API responded with ${res.status}`)
      }
      const raw = await res.json()
      const releases = normalizeGitHubReleases(raw)
      if (releases.length === 0) {
        throw new Error('No published GitHub releases found')
      }
      return {
        releases,
        fetchedAt: new Date().toISOString(),
        isFallback: false,
      }
    } catch (err) {
      console.warn('[releases.data] Failed to fetch GitHub releases at build time, using fallback:', err)
      return FALLBACK_SNAPSHOT
    }
  },
})
