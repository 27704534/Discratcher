// A picture bent into a ring round its own centre, as `artwork::ring_uv` does it: its width runs
// clockwise round the circle whose length it is, from the bottom back to the bottom, and its
// height spans the band across that circle, top outwards. It is placed, sized and turned as any
// picture is. Positions are shares of the diameter, y down.
import type { Layer } from './types'

/** `artwork::ring_uv` in GLSL: `ringUv(local, wh)` is where a point from the centre, unturned, falls on the picture. */
export const RING_GLSL = `
vec2 ringUv(vec2 local, vec2 wh) {
  float middle = wh.x / 6.283185307;
  return vec2(atan(local.x, -local.y) / 6.283185307 + 0.5, (middle + 0.5 * wh.y - length(local)) / wh.y);
}
`

/** Half of how far across a ring of a `w` by `h` picture reaches (`artwork::ring_reach`). */
export const ringReach = (w: number, h: number) => w / (2 * Math.PI) + h / 2

/** The size at which `l`, bent into a ring, reaches the rim. */
export function ringCoverSize(l: Pick<Layer, 'width' | 'height' | 'stretchX' | 'stretchY'>): number {
  const long = Math.max(l.width, l.height, 1)
  const s = (v: number) => (Number.isFinite(v) && v > 0 ? v : 1)
  return 0.5 / ringReach((s(l.stretchX) * l.width) / long, (s(l.stretchY) * l.height) / long)
}
