// Templates on this machine: saved here from a design, or downloaded from the library. Both are
// design folders kept together; one downloaded carries the library entry it came from.
import type { CommunityTemplate } from './community'
import type { Vec3 } from './constants'

export interface LocalTemplate {
  /** Its folder's name, which names it unless it came from the library. */
  name: string
  description: string | null
  /** The lamp it was made for, when it says. */
  lampMm: Vec3 | null
  distanceMm: number | null
  /** The library entry it was downloaded from; null for one saved here. */
  source: CommunityTemplate | null
}
