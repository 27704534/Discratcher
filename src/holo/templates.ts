// What a new design starts from: a design like any other, kept as a scene file beside this one.
import { mdiCircleOutline, mdiRotateRight, mdiViewGridOutline } from '@mdi/js'
import empty from './templates/empty.json'
import spin from './templates/spin.json'
import twelve from './templates/twelve.json'
import { validateScene, type HoloScene } from './scene'
import type { Vec3 } from './constants'

export interface DesignTemplate {
  id: string
  /** i18n key. */
  name: string
  icon: string
  /** A fresh copy of the scene, validated like one opened from a folder. */
  make: () => HoloScene
}

const builtIn = (id: string, name: string, icon: string, file: unknown): DesignTemplate => ({
  id,
  name,
  icon,
  make: () => validateScene(structuredClone(file)),
})

export const DESIGN_TEMPLATES: readonly DesignTemplate[] = [
  builtIn('empty', 'template.empty', mdiCircleOutline, empty),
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
