// Light or dark, and the accent colour. The two schemes are written out in `styles/tokens.css`;
// everything that follows from the accent is worked out here, the way OpenCard does it, and set
// on the root element. Drawing code that cannot read CSS asks `themeColor` instead, and redraws
// when `themeTick` moves.
import { getCurrentWindow } from '@tauri-apps/api/window'
import { computed, ref, watch } from 'vue'

export type ThemePreference = 'system' | 'light' | 'dark'
export type Scheme = 'light' | 'dark'

/** The accents offered; the first is the default. Any other colour can be picked as well. */
export const ACCENTS = [
  { id: 'violet', hex: '#9045F9' },
  { id: 'blue', hex: '#3E7BFA' },
  { id: 'cyan', hex: '#14A3C7' },
  { id: 'green', hex: '#1E9E6A' },
  { id: 'amber', hex: '#D08A1C' },
  { id: 'orange', hex: '#F2683C' },
  { id: 'pink', hex: '#DE4285' },
] as const
export const DEFAULT_ACCENT = ACCENTS[0].hex

const PREFERENCE_KEY = 'discratcher.theme'
const ACCENT_KEY = 'discratcher.accent'

function read(key: string) {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}
function write(key: string, value: string) {
  try {
    localStorage.setItem(key, value)
  } catch {
    // Kept for this session only.
  }
}

const storedPreference = read(PREFERENCE_KEY)
export const themePreference = ref<ThemePreference>(storedPreference === 'light' || storedPreference === 'dark' ? storedPreference : 'system')
const storedAccent = read(ACCENT_KEY)
export const accent = ref(storedAccent && /^#[0-9a-f]{6}$/i.test(storedAccent) ? storedAccent.toUpperCase() : DEFAULT_ACCENT)

const media = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: light)') : null
const systemLight = ref(media?.matches ?? false)
media?.addEventListener('change', (e) => (systemLight.value = e.matches))

/** The scheme in force: the one chosen, or the system's. */
export const scheme = computed<Scheme>(() => (themePreference.value === 'system' ? (systemLight.value ? 'light' : 'dark') : themePreference.value))
/** Moves after every change of colours, for drawing code to repaint. */
export const themeTick = ref(0)

// ---- Colour arithmetic, as in OpenCard's theme.ts ----
type Rgb = readonly [number, number, number]
const DARK_TEXT: Rgb = [31, 36, 48]
const LIGHT_TEXT: Rgb = [245, 242, 255]
const BLACK: Rgb = [0, 0, 0]
const WHITE: Rgb = [255, 255, 255]

function parseHex(value: string): Rgb | null {
  if (!/^#[0-9a-f]{6}$/i.test(value)) return null
  return [1, 3, 5].map((i) => Number.parseInt(value.slice(i, i + 2), 16)) as unknown as Rgb
}
const toHex = (c: Rgb) => `#${c.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('')}`.toUpperCase()
const withAlpha = (hex: string, alpha: number) => `${hex.toUpperCase()}${Math.round(alpha * 255).toString(16).padStart(2, '0').toUpperCase()}`
const mix = (a: Rgb, b: Rgb, t: number) => a.map((v, i) => v + (b[i]! - v) * t) as unknown as Rgb
function luminance(c: Rgb) {
  const [r, g, b] = c.map((v) => {
    const x = v / 255
    return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4
  })
  return r! * 0.2126 + g! * 0.7152 + b! * 0.0722
}
function contrast(a: Rgb, b: Rgb) {
  const hi = Math.max(luminance(a), luminance(b))
  const lo = Math.min(luminance(a), luminance(b))
  return (hi + 0.05) / (lo + 0.05)
}
/** White text on a filled accent, as on most systems, unless the colour is so pale that white would
 *  not read (a lemon yellow, a pastel). The same in both schemes. */
const LIGHT_TEXT_MIN_CONTRAST = 2.4
function lightTextOn(c: Rgb) {
  return contrast(LIGHT_TEXT, c) >= LIGHT_TEXT_MIN_CONTRAST
}
/** The accent moved towards the text colour until it reads on `surface`. */
function readableOn(a: Rgb, surface: Rgb): string {
  if (contrast(a, surface) >= 4.5) return toHex(a)
  const target = contrast(DARK_TEXT, surface) >= contrast(LIGHT_TEXT, surface) ? DARK_TEXT : LIGHT_TEXT
  for (let t = 0.1; t <= 1; t += 0.1) {
    const c = mix(a, target, t)
    if (contrast(c, surface) >= 4.5) return toHex(c)
  }
  return toHex(target)
}

/** Every token that follows from the accent, for one scheme. */
export function accentTokens(hex: string, s: Scheme): Record<string, string> {
  const a = parseHex(hex) ?? parseHex(DEFAULT_ACCENT)!
  const value = toHex(a)
  const dark = s === 'dark'
  const surface: Rgb = dark ? [40, 40, 40] : WHITE
  return {
    '--oc-accent': value,
    '--oc-bg-accent': value,
    '--oc-bg-accent-hover': toHex(mix(a, lightTextOn(a) ? BLACK : WHITE, 0.08)),
    '--oc-bg-accent-subtle': withAlpha(value, dark ? 0.12 : 0.1),
    '--oc-bg-active': withAlpha(value, dark ? 0.22 : 0.18),
    '--oc-bg-selected': withAlpha(value, dark ? 0.16 : 0.12),
    '--oc-accent-fg': toHex(lightTextOn(a) ? LIGHT_TEXT : DARK_TEXT),
    '--oc-fg-accent': readableOn(dark ? mix(a, WHITE, 0.25) : a, surface),
    '--oc-focus-ring': `0 0 0 2px ${withAlpha(value, dark ? 0.4 : 0.5)}`,
  }
}

function apply() {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  root.dataset.theme = scheme.value
  root.style.colorScheme = scheme.value
  for (const [k, v] of Object.entries(accentTokens(accent.value, scheme.value))) root.style.setProperty(k, v)
  read_.clear()
  themeTick.value++
  // The window's own frame and the colour shown before the page paints follow too.
  if ('__TAURI_INTERNALS__' in window) {
    const w = getCurrentWindow()
    w.setTheme(themePreference.value === 'system' ? null : scheme.value).catch(() => {})
    w.setBackgroundColor(scheme.value === 'light' ? '#F5F6FB' : '#1E1E1E').catch(() => {})
  }
}

watch(themePreference, (v) => write(PREFERENCE_KEY, v))
watch(accent, (v) => write(ACCENT_KEY, v))
watch([scheme, accent, themePreference], apply)

/** Sets the theme on the page; called once at start, before the first paint. */
export function startTheme() {
  apply()
}

const read_ = new Map<string, number>()
/** A colour token as a number for WebGL, read once per change of theme. */
export function themeColor(token: string): number {
  let n = read_.get(token)
  if (n == null) {
    const v = getComputedStyle(document.documentElement).getPropertyValue(token).trim()
    const hex = /^#([0-9a-f]{6})/i.exec(v)?.[1]
    n = hex ? Number.parseInt(hex, 16) : 0x9045f9
    read_.set(token, n)
  }
  return n
}

// ---- Three.js materials drawn in a token's colour ----
interface Tintable {
  color: { getHex(): number; setHex(hex: number): unknown }
  userData: Record<string, unknown>
}
interface Tree {
  traverse(visit: (o: object) => void): void
}
function eachMaterial(root: Tree, visit: (m: Tintable) => void) {
  root.traverse((o) => {
    const material = (o as { material?: unknown }).material
    for (const m of Array.isArray(material) ? material : [material]) {
      if (m && typeof m === 'object' && 'color' in m && 'userData' in m) visit(m as Tintable)
    }
  })
}
/** `m` in the colour of `token`, kept so by `retint`. */
export function tint<T extends Tintable>(m: T, token: string): T {
  m.userData.themeToken = token
  m.color.setHex(themeColor(token))
  return m
}
/** Ties every material under `root` already drawn in one of `tokens` to that token. */
export function tintByColour(root: Tree, tokens: readonly string[]) {
  const byHex = new Map(tokens.map((t) => [themeColor(t), t]))
  eachMaterial(root, (m) => {
    const t = byHex.get(m.color.getHex())
    if (t) m.userData.themeToken = t
  })
}
/** Every tinted material under `root` in its token's current colour. */
export function retint(root: Tree) {
  eachMaterial(root, (m) => {
    const t = m.userData.themeToken
    if (typeof t === 'string') m.color.setHex(themeColor(t))
  })
}
