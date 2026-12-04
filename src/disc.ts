import { isCd } from './etaModel'
import type { DiscGeometryPreset, OpticalDriveInfo } from './types'

/** A burn can go ahead: the disc is blank, or rewritable and erased by the burn itself. */
export const canBurn = (d: OpticalDriveInfo | null | undefined) => !d?.probing && (d?.disc === 'blank' || d?.disc === 'erasable')

/** Reported sector count of a usable disc matching `preset`, or undefined when none is loaded. */
export const discSectorsFor = (
  d: OpticalDriveInfo | null | undefined,
  preset: DiscGeometryPreset | null | undefined,
): number | undefined => {
  if (!d || !preset || !canBurn(d) || d.totalSectors <= 0) return undefined
  if (isCd(d) !== (preset.media === 'cd')) return undefined
  return d.totalSectors
}
