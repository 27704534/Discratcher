// Language files of the user's own, or ones they were given: `<name>.json` in the app's
// `locales` folder. A file either is a whole dictionary, like the shipped ones (copy en.json
// and translate it), or says which shipped language it starts from:
//   { "base": "en", "messages": { "burn.start": "Start burning" } }
// with "keys" as a base showing every key's own name, for finding where a string is used.
// Either way a file only rewrites strings the app has: a key it does not know is ignored,
// and what a file leaves out keeps its base's text.
import { ref } from 'vue'
import { call } from './api'
import { builtinDictionary, builtinLocales, missingLocale, setUserDictionaries, t } from './i18n'
import { notifyError, notifyWarning } from './notices'

interface UserLocales {
  dir: string
  files: { name: string; content: string }[]
  problems: string[]
}

/** The folder the files are read from, once it has been asked for. */
export const localeDir = ref('')

const isRecord = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)

/** A file's text as a dictionary over its base, or why it cannot be one. */
export function parseLocale(content: string): Record<string, string> | string {
  let root: unknown
  try {
    root = JSON.parse(content)
  } catch {
    return 'not valid JSON'
  }
  if (!isRecord(root)) return 'the file must hold one JSON object'
  const layered = isRecord(root.messages)
  const baseName = layered ? root.base ?? 'en' : 'en'
  if (typeof baseName !== 'string' || (baseName !== 'keys' && !builtinDictionary(baseName))) {
    return `base must be one of ${[...builtinLocales, 'keys'].join(', ')}`
  }
  const source = builtinDictionary('en') ?? builtinDictionary(builtinLocales[0])
  const base = baseName === 'keys' ? Object.fromEntries(Object.keys(source).map((k) => [k, k])) : builtinDictionary(baseName)
  const messages = (layered ? root.messages : root) as Record<string, unknown>
  const merged: Record<string, string> = { ...base }
  delete merged._name
  for (const [key, value] of Object.entries(messages)) {
    if (typeof value === 'string' && (key in base || key === '_name')) merged[key] = value
  }
  if (layered && typeof root.name === 'string') merged._name = root.name
  return merged
}

let warnedMissing: string | null = null

/** Reads the folder again: a file just put there can be chosen at once, and one taken
 *  away falls back to the system's language with a word about it, once. */
export async function reloadUserLocales() {
  let found: UserLocales
  try {
    found = await call<UserLocales>('user_locales')
  } catch {
    return
  }
  localeDir.value = found.dir
  const dicts: Record<string, Record<string, string>> = {}
  const problems = [...found.problems]
  for (const f of found.files) {
    const parsed = parseLocale(f.content)
    if (typeof parsed === 'string') problems.push(`${f.name}: ${parsed}`)
    else dicts[f.name] = parsed
  }
  setUserDictionaries(dicts)
  if (problems.length) notifyError(t('settings.localeInvalid', { files: problems.join('; ') }))
  const missing = missingLocale.value
  if (missing && missing !== warnedMissing) notifyWarning(t('settings.localeMissing', { file: missing }))
  warnedMissing = missing
}
