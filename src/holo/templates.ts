// What a new design starts from. A built-in template is a design like any other, its lamp
// included, kept as a scene file beside this one; only the blank start has no lamp of its own.
import { mdiCircleOutline, mdiRotateRight, mdiViewGridOutline } from '@mdi/js'
import empty from './templates/empty.json'
import spin from './templates/spin.json'
import twelve from './templates/twelve.json'
import { validateScene, type HoloScene } from './scene'
import { DEFAULT_DISTANCE_MM, type Vec3 } from './constants'
import type { Lamp } from './lampMatch'

export interface DesignTemplate {
  id: string
  /** i18n key. */
  name: string
  icon: string
  /** A fresh copy of the scene, validated like one opened from a folder. */
  make: () => HoloScene
  /** The lamp the design was made for; none for the blank start, which takes the lamp chosen. */
  lamp: Lamp | null
}

const builtIn = (id: string, name: string, icon: string, file: object): DesignTemplate => ({
  id,
  name,
  icon,
  make: () => validateScene(structuredClone(file)),
  lamp: lampOf(file as { lampMm?: unknown; distanceMm?: unknown }),
})

function lampOf(f: { lampMm?: unknown; distanceMm?: unknown }): Lamp | null {
  if (!Array.isArray(f.lampMm) || f.lampMm.length !== 3) return null
  return { lampMm: f.lampMm as Vec3, distanceMm: typeof f.distanceMm === 'number' ? f.distanceMm : DEFAULT_DISTANCE_MM }
}

/** Nothing yet: lit by whichever lamp is chosen. */
export const BLANK_DESIGN = builtIn('empty', 'template.empty', mdiCircleOutline, empty)

export const DESIGN_TEMPLATES: readonly DesignTemplate[] = [
  builtIn('spin', 'template.spin', mdiRotateRight, spin),
  builtIn('twelve', 'template.twelve', mdiViewGridOutline, twelve),
]

/** A template the user saved from a design: its name is its folder's, its description the design's. */
export interface UserTemplate {
  name: string
  description: string | null
  /** The lamp it was made for, when it says. */
  lampMm: Vec3 | null
  distanceMm: number | null
}
