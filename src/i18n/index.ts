import { ref } from 'vue'

// One JSON file per language in ./locales. Adding a language is adding a file: it shows up
// in Settings by itself. "_name" is how the language names itself.
const files = import.meta.glob<Record<string, string>>('./locales/*.json', { eager: true, import: 'default' })

const dictionaries: Record<string, Record<string, string>> = {}
for (const [path, strings] of Object.entries(files)) {
  const code = path.match(/\/([^/]+)\.json$/)?.[1]
  if (code) dictionaries[code] = strings
}

/** Strings missing from a translation fall back to this one, so a partial file still works. */
const SOURCE = 'zh-CN'
const STORAGE_KEY = 'discratcher.locale'

export const locales = Object.entries(dictionaries)
  .map(([code, strings]) => ({ code, name: strings._name ?? code }))
  .sort((a, b) => (a.code === SOURCE ? -1 : b.code === SOURCE ? 1 : a.code.localeCompare(b.code)))

function stored() {
  try {
    return localStorage.getItem(STORAGE_KEY)
  } catch {
    return null
  }
}

function initial() {
  const saved = stored()
  if (saved && dictionaries[saved]) return saved
  for (const wanted of navigator.languages ?? [navigator.language]) {
    const exact = Object.keys(dictionaries).find((c) => c.toLowerCase() === wanted.toLowerCase())
    const base = Object.keys(dictionaries).find((c) => c.split('-')[0].toLowerCase() === wanted.split('-')[0].toLowerCase())
    if (exact ?? base) return (exact ?? base)!
  }
  return dictionaries.en ? 'en' : SOURCE
}

export const locale = ref(initial())
document.documentElement.lang = locale.value

export function setLocale(code: string) {
  if (!dictionaries[code]) return
  locale.value = code
  document.documentElement.lang = code
  try {
    localStorage.setItem(STORAGE_KEY, code)
  } catch {
    // The choice just won't survive a restart.
  }
}

/** Looks a string up by key; `{name}` in the text is filled from `params`. */
export function t(key: string, params?: Record<string, string | number>): string {
  const text = dictionaries[locale.value]?.[key] ?? dictionaries[SOURCE]?.[key] ?? key
  return params ? text.replace(/\{(\w+)\}/g, (whole, name) => (name in params ? String(params[name]) : whole)) : text
}

/** Text a page shows later than it is made: a function is asked again each time it is
 *  shown, so a change of language reaches it. A plain string stays as it is: a file name,
 *  or a tool's own words. */
export type Text = string | (() => string)
export const say = (text: Text) => (typeof text === 'function' ? text() : text)
