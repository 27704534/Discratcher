// Lamps the user saved by name, offered beside the built-in ones. Kept in this app's storage.
import { ref, watch } from 'vue'
import type { Vec3 } from './constants'

export interface UserLamp {
  /** `user:` and a random id, so it can never be taken for a built-in preset. */
  id: string
  name: string
  lampMm: Vec3
  distanceMm: number
}

const KEY = 'discratcher.holo.lamps'

function load(): UserLamp[] {
  try {
    const list = JSON.parse(localStorage.getItem(KEY) ?? '[]') as unknown
    if (!Array.isArray(list)) return []
    return list.filter(
      (l): l is UserLamp =>
        !!l && typeof l.id === 'string' && l.id.startsWith('user:') && typeof l.name === 'string' &&
        Array.isArray(l.lampMm) && l.lampMm.length === 3 && l.lampMm.every((v: unknown) => typeof v === 'number' && Number.isFinite(v)) &&
        typeof l.distanceMm === 'number' && Number.isFinite(l.distanceMm),
    )
  } catch {
    return []
  }
}

export const userLamps = ref<UserLamp[]>(load())

watch(userLamps, (v) => {
  try {
    localStorage.setItem(KEY, JSON.stringify(v))
  } catch {
    // Storage unavailable; the lamps still hold for this session.
  }
}, { deep: true })

/** Saves the lamp at `lampMm` with the eye at `distanceMm` as `name`, over one of the same name. */
export function saveUserLamp(name: string, lampMm: Vec3, distanceMm: number): UserLamp {
  const same = userLamps.value.find((l) => l.name === name)
  const lamp: UserLamp = { id: same?.id ?? `user:${crypto.randomUUID()}`, name, lampMm: [...lampMm], distanceMm }
  userLamps.value = same ? userLamps.value.map((l) => (l.id === same.id ? lamp : l)) : [...userLamps.value, lamp]
  return lamp
}

export function deleteUserLamp(id: string) {
  userLamps.value = userLamps.value.filter((l) => l.id !== id)
}
