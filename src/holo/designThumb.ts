// A design's picture for lists of designs and the template library: the disc as designed and the
// same disc as solved and seen, overlapping on nothing, the seen one in front.

/** Each disc's side, as a share of the picture's. */
export const THUMB_DISC = 0.74

/** `design` behind at the top left and `simulated` in front at the bottom right, `px` square, as a PNG data URL; without `simulated`, `design` alone in the middle. */
export function composeThumb(design: HTMLCanvasElement, simulated: HTMLCanvasElement | null, px: number): string {
  const out = document.createElement('canvas')
  out.width = out.height = px
  const g = out.getContext('2d')!
  g.imageSmoothingQuality = 'high'
  if (!simulated) {
    const d = px * THUMB_DISC
    g.drawImage(design, (px - d) / 2, (px - d) / 2, d, d)
    return out.toDataURL('image/png')
  }
  const d = px * THUMB_DISC
  g.drawImage(design, 0, 0, d, d)
  // A soft shadow under the front disc keeps the two apart where they overlap.
  g.shadowColor = 'rgba(0, 0, 0, 0.35)'
  g.shadowBlur = px * 0.04
  g.shadowOffsetY = px * 0.012
  g.drawImage(simulated, px - d, px - d, d, d)
  return out.toDataURL('image/png')
}
