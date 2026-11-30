// The community template library, kept in its own repository: listed and downloaded by the app
// (see `src-tauri/src/community.rs`), submitted through an issue there with a package the app exports.
import { call } from '../api'
import type { Vec3 } from './constants'

export const TEMPLATES_REPOSITORY_URL = 'https://github.com/POPCORNBOOM/Discratcher-templates'

export interface CommunityTemplate {
  id: string
  version: number
  rev: string
  name: string
  description: string
  author: { login: string; id: number; name: string | null }
  lampMm: Vec3
  distanceMm: number
  thumb: string
  size: number
  files: { path: string; size: number; sha256: string }[]
  license: string
  issue: number
}

let listing: { at: number; templates: CommunityTemplate[]; offline: boolean } | null = null
let pulling: Promise<{ templates: CommunityTemplate[]; offline: boolean }> | null = null
/** As the calibration library: answer from memory, ask again once it is stale. */
const TTL_MS = 10 * 60 * 1000

/** `latest` asks past every cache, for the refresh button. */
export function fetchCommunity(latest = false): Promise<{ templates: CommunityTemplate[]; offline: boolean }> {
  if (!latest && listing && !listing.offline && Date.now() - listing.at < TTL_MS) return Promise.resolve(listing)
  pulling ??= call<{ templates: CommunityTemplate[]; offline: boolean }>('community_index', { latest })
    .then((l) => (listing = { at: Date.now(), ...l }))
    .finally(() => (pulling = null))
  return pulling
}

const thumbs = new Map<string, Promise<string>>()
export function communityThumb(path: string): Promise<string> {
  let held = thumbs.get(path)
  if (!held) {
    held = call<string>('community_thumb', { path }).catch((e) => {
      thumbs.delete(path)
      throw e
    })
    thumbs.set(path, held)
  }
  return held
}

export const issueOfTemplate = (t: CommunityTemplate) => `${TEMPLATES_REPOSITORY_URL}/issues/${t.issue}`
export const profileOf = (t: CommunityTemplate) => `https://github.com/${encodeURIComponent(t.author.login)}`

/** The submission form, its words filled in; the package itself the user drops in. */
export function submissionUrl(name: string, description: string) {
  const query = new URLSearchParams({ template: 'template.yml', title: `[模板] ${name}`, name, description })
  return `${TEMPLATES_REPOSITORY_URL}/issues/new?${query}`
}
