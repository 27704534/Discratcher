// A lamp is its values: where it stands and how far the eye is. Names, built-in or the user's,
// are read off those values, and so is whether a template suits a lamp: one comparison for both,
// only the tolerance differs.
import { DEFAULT_DISTANCE_MM, LAMP_PRESETS, lampMmToCylindrical, type LampPresetId, type Vec3 } from './constants'
import { userLamps } from './userLamps'

export interface Lamp {
  lampMm: Vec3
  distanceMm: number
}

interface Tolerance {
  azimuthDeg: number
  radiusMm: number
  upMm: number
  distanceMm: number
}

/** Close enough to carry the same name. */
export const SAME_LAMP: Tolerance = { azimuthDeg: 0.5, radiusMm: 0.5, upMm: 0.5, distanceMm: 0.5 }
/** Close enough that a design made under one looks right under the other. A starting guess. */
export const SUITS_LAMP: Tolerance = { azimuthDeg: 15, radiusMm: 30, upMm: 50, distanceMm: 50 }

export function lampsNear(a: Lamp, b: Lamp, tol: Tolerance): boolean {
  const p = lampMmToCylindrical(a.lampMm)
  const q = lampMmToCylindrical(b.lampMm)
  const turn = Math.abs(((p.azimuthDeg - q.azimuthDeg + 540) % 360) - 180)
  // Straight overhead, the lamp has no direction to compare.
  const overhead = Math.max(p.radiusMm, q.radiusMm) < tol.radiusMm
  return (
    (overhead || turn <= tol.azimuthDeg) &&
    Math.abs(p.radiusMm - q.radiusMm) <= tol.radiusMm &&
    Math.abs(p.upMm - q.upMm) <= tol.upMm &&
    Math.abs(a.distanceMm - b.distanceMm) <= tol.distanceMm
  )
}

export const BUILTIN_LAMP_NAMES: Record<LampPresetId, string> = { far: 'holo.lampFar', held: 'holo.lampHeld', farRight: 'holo.lampFarRight' }

/** Every lamp offered by name, built-in first: `name` is an i18n key for those, the user's own words otherwise. */
export function namedLamps(): (Lamp & { id: string; name: string; builtIn: boolean })[] {
  return [
    ...(Object.keys(BUILTIN_LAMP_NAMES) as LampPresetId[]).map((id) => ({ id, name: BUILTIN_LAMP_NAMES[id], builtIn: true, lampMm: LAMP_PRESETS[id], distanceMm: DEFAULT_DISTANCE_MM })),
    ...userLamps.value.map((l) => ({ ...l, builtIn: false })),
  ]
}

/** The name `lamp` goes by: a built-in preset, a lamp the user saved, or 'custom'. */
export function lampPresetOf(lamp: Lamp): string {
  return namedLamps().find((l) => lampsNear(l, lamp, SAME_LAMP))?.id ?? 'custom'
}
