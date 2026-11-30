import { computed, ref, shallowRef, watchEffect } from 'vue'

// The languages that ship: one JSON file per language in ./locales, found by itself. "_name"
// is how the language names itself. Language files of the user's own, or ones they were
// given, are added at run time (see userLocales.ts) and named by their file name.
const files = import.meta.glob<Record<string, string>>('./locales/*.json', { eager: true, import: 'default' })

const builtins: Record<string, Record<string, string>> = {}
for (const [path, strings] of Object.entries(files)) {
  const code = path.match(/\/([^/]+)\.json$/)?.[1]
  if (code) builtins[code] = strings
}

/** Strings missing from a translation fall back to this one, so a partial file still works. */
const SOURCE = 'zh-CN'
const STORAGE_KEY = 'discratcher.locale'
/** The choice that follows the system's language: the default. */
export const SYSTEM = 'system'

/** Language files from the user's folder, by file name, already merged onto their base. */
const userDictionaries = shallowRef<Record<string, Record<string, string>>>({})

export function setUserDictionaries(dicts: Record<string, Record<string, string>>) {
  userDictionaries.value = dicts
}

export const isBuiltinLocale = (code: string) => code in builtins
export const builtinDictionary = (code: string) => builtins[code]
export const builtinLocales = Object.keys(builtins)

function stored() {
  try {
    return localStorage.getItem(STORAGE_KEY)
  } catch {
    return null
  }
}

/** The shipped language the system asks for, or English. */
function systemLocale() {
  for (const wanted of navigator.languages ?? [navigator.language]) {
    const exact = builtinLocales.find((c) => c.toLowerCase() === wanted.toLowerCase())
    const base = builtinLocales.find((c) => c.split('-')[0].toLowerCase() === wanted.split('-')[0].toLowerCase())
    if (exact ?? base) return (exact ?? base)!
  }
  return builtins.en ? 'en' : SOURCE
}

/** What the user chose: `system`, a shipped language, or a language file's name. Kept as
 *  chosen even while its file is missing, so putting the file back brings it back. */
export const preference = ref(stored() ?? SYSTEM)

/** The language in use: the choice, or the system's when the choice cannot be had. */
export const locale = computed(() => {
  const p = preference.value
  if (p in builtins || p in userDictionaries.value) return p
  return systemLocale()
})

/** The chosen language file is not in the folder (any more). */
export const missingLocale = computed(() => (preference.value !== SYSTEM && locale.value !== preference.value ? preference.value : null))

watchEffect(() => {
  document.documentElement.lang = locale.value.replace(/\.json$/, '')
})

export function setLocale(code: string) {
  preference.value = code
  try {
    localStorage.setItem(STORAGE_KEY, code)
  } catch {
    // The choice just won't survive a restart.
  }
}

/** Every language that can be chosen, `system` aside: shipped ones first, then the files. */
export const locales = computed(() => [
  ...builtinLocales
    .map((code) => ({ code, name: builtins[code]._name ?? code }))
    .sort((a, b) => (a.code === SOURCE ? -1 : b.code === SOURCE ? 1 : a.code.localeCompare(b.code))),
  ...Object.entries(userDictionaries.value).map(([code, d]) => ({ code, name: d._name ?? code.replace(/\.json$/, '') })),
])

/** Looks a string up by key; `{name}` in the text is filled from `params`. */
export function t(key: string, params?: Record<string, string | number>): string {
  const code = locale.value
  const text = (builtins[code] ?? userDictionaries.value[code])?.[key] ?? builtins[SOURCE]?.[key] ?? key
  return params ? text.replace(/\{(\w+)\}/g, (whole, name) => (name in params ? String(params[name]) : whole)) : text
}

/** Text a page shows later than it is made: a function is asked again each time it is
 *  shown, so a change of language reaches it. A plain string stays as it is: a file name,
 *  or a tool's own words. */
export type Text = string | (() => string)
export const say = (text: Text) => (typeof text === 'function' ? text() : text)
