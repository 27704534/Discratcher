// Dev builds only: live tuning of where the decorative disc sits on the current page.
// The disc applies these on top of its own pose for the page; nothing is saved.
import { reactive } from 'vue'

export interface PoseTune {
  /** Across, as a share of the window's aspect, so it reads like the `aspect * n` poses. */
  xShare: number
  y: number
  scale: number
  tiltX: number
  tiltY: number
  dim: number
  lean: number
}

export const poseTuner = reactive({
  open: false,
  /** The page's own pose when tuning began; the sliders start from it. */
  base: null as PoseTune | null,
  tune: null as PoseTune | null,
})

/** The values as they would be written into DiscStage's poseFor. */
export function poseSource(p: PoseTune) {
  const n = (v: number) => Number(v.toFixed(3))
  return `{ x: aspect * ${n(p.xShare)}, y: ${n(p.y)}, scale: ${n(p.scale)}, tiltX: ${n(p.tiltX)}, tiltY: ${n(p.tiltY)}, dim: ${n(p.dim)}, lean: ${n(p.lean)} }`
}
