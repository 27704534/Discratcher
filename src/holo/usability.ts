import { Color, DoubleSide, LinearSRGBColorSpace, ShaderMaterial, Vector2, Vector3, type Texture } from 'three'
import { themeColor } from '../theme'
import { DEFAULT_DISTANCE_MM, DEFAULT_HEAD_SPAN_MM, LAMP_HELD_MM, type Vec3 } from './constants'

/** What the zones show: depth for models, colour for colour pictures, none for dead-only, crop for rim/sector only. */
export type ZoneKind = 'depth' | 'colour' | 'none' | 'crop'

export const ZONE_KIND_VALUE: Record<ZoneKind, number> = { depth: 0, colour: 1, none: 2, crop: 3 }

/**
 * Where a spinning position is looked at, degrees clockwise from 12 o'clock: a quarter turn on from
 * the lamp, where turning changes the light along the track least, so colour stays right over the
 * widest turn; 3 o'clock under a lamp straight above. `turntable::spin_look`.
 */
export function spinLookDeg(lamp: Vec3): number {
  const azimuth = Math.hypot(lamp[0], lamp[1]) < 1e-6 ? 0 : (Math.atan2(lamp[0], lamp[1]) * 180) / Math.PI
  return (((azimuth + 90) % 360) + 360) % 360
}

/**
 * Colours the disc by how well each place suits what is selected, more violet the better; where the
 * light cannot work it is hatched. When nothing is selected (`none`), only the lamp's glare band is
 * hatched: where some eye in the head span sees the track part of the light flip sign or come within
 * 0.05 of it, the rainbow streak of the grooves covers everything. Depth and colour both read 0
 * there, so the hatching only grows when something is selected. A spinning position (`spin`) is
 * judged as each place passes `lookRad` (`spinLookDeg`), clockwise from 12 o'clock, so its zones are rings. When a
 * grey carved picture is selected (`crop`), only the crop border is shown. The current position's
 * crop (`cropMap`, in its frame turned by `phi`) is marked by a violet outline while the optical
 * zones remain visible across the whole ring. `g_t` and `g_r` are the parts of light and view
 * direction along the track and radius, as in `holo::scene::g_at`.
 */
export function zonesMaterial(initialCropMap: Texture | null = null): ShaderMaterial {
  return new ShaderMaterial({
    transparent: true,
    depthWrite: false,
    side: DoubleSide,
    uniforms: {
      lamp: { value: new Vector3(...LAMP_HELD_MM) },
      distance: { value: DEFAULT_DISTANCE_MM },
      span: { value: DEFAULT_HEAD_SPAN_MM },
      phi: { value: 0 },
      cropMap: { value: initialCropMap },
      hasCrop: { value: 0 },
      kind: { value: ZONE_KIND_VALUE.none },
      // With depth or colour shown, how far it has gone over to colour: eased between the two.
      colourMix: { value: 0 },
      inner: { value: 0 },
      outer: { value: 0 },
      hatchMm: { value: 2.4 },
      spin: { value: 0 },
      suit: { value: new Vector2() },
      lookRad: { value: Math.PI / 2 },
      // The accent, as written (sRGB): the shader's output is not converted.
      accent: { value: new Color().setHex(themeColor('--oc-accent'), LinearSRGBColorSpace) },
      hatch: { value: new Color().setHex(themeColor('--oc-3d-zone-hatch'), LinearSRGBColorSpace) },
    },
    vertexShader: `
      varying vec2 at;
      void main() { at = position.xy; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }
    `,
    fragmentShader: `
      varying vec2 at;
      uniform sampler2D cropMap;
      uniform vec3 lamp;
      uniform float distance, span, colourMix, phi, hasCrop, kind, inner, outer, hatchMm, spin, lookRad;
      // With nothing selected, how much the places that suit models and colour pictures are shown.
      uniform vec2 suit;
      uniform vec3 accent, hatch;
      vec2 gAt(vec3 p, vec2 r, float eyeX) {
        vec3 g = normalize(lamp - p) + normalize(vec3(eyeX, 0.0, distance) - p);
        return vec2(-g.x * r.y + g.y * r.x, dot(g.xy, r));
      }
      float depthAt(vec3 p, vec2 r) {
        float lo = 1e9, hi = -1e9, grMax = 0.0;
        for (int i = 0; i < 9; i++) {
          vec2 g = gAt(p, r, span * (float(i) / 4.0 - 1.0));
          lo = min(lo, g.x);
          hi = max(hi, g.x);
          grMax = max(grMax, abs(g.y));
        }
        float absLo = min(abs(lo), abs(hi)), absHi = max(abs(lo), abs(hi));
        float band = smoothstep(0.15, 0.22, absLo) * (1.0 - smoothstep(0.70, 0.84, absHi));
        float rr = grMax / 0.55;
        return lo * hi <= 0.0 ? 0.0 : smoothstep(0.056, 0.22, hi - lo) * band * exp(-0.5 * rr * rr);
      }
      bool glareAt(vec3 p, vec2 r) {
        float lo = 1e9, hi = -1e9;
        for (int i = 0; i < 9; i++) {
          float gt = gAt(p, r, span * (float(i) / 4.0 - 1.0)).x;
          lo = min(lo, gt);
          hi = max(hi, gt);
        }
        return lo * hi <= 0.0 || min(abs(lo), abs(hi)) < 0.05;
      }
      float colourAt(vec3 p, vec2 r) {
        // Seen from the head centre, as colour pictures are solved.
        vec2 g = abs(gAt(p, r, 0.0));
        float reach = smoothstep(0.22, 0.28, g.x) * (1.0 - smoothstep(0.48, 0.60, g.x));
        float along = min(1.0, pow(0.33 / max(g.x, 0.24), 1.5));
        float br = g.y / 0.46;
        return reach * along * exp(-0.5 * br * br);
      }
      bool cropEdge(vec2 cuv, float px) {
        float lo = 1.0;
        float hi = 0.0;
        vec2 d = vec2(px, 0.0);
        vec2 e = vec2(0.0, px);
        vec2 dg = vec2(px * 0.7071, px * 0.7071);
        float s0 = texture2D(cropMap, cuv + d).r;
        float s1 = texture2D(cropMap, cuv - d).r;
        float s2 = texture2D(cropMap, cuv + e).r;
        float s3 = texture2D(cropMap, cuv - e).r;
        float s4 = texture2D(cropMap, cuv + dg).r;
        float s5 = texture2D(cropMap, cuv - dg).r;
        float s6 = texture2D(cropMap, cuv + vec2(dg.x, -dg.y)).r;
        float s7 = texture2D(cropMap, cuv + vec2(-dg.x, dg.y)).r;
        lo = min(min(min(s0, s1), min(s2, s3)), min(min(s4, s5), min(s6, s7)));
        hi = max(max(max(s0, s1), max(s2, s3)), max(max(s4, s5), max(s6, s7)));
        return lo < 0.5 && hi >= 0.5;
      }
      void main() {
        float c = cos(phi), s = sin(phi);
        vec2 q = vec2(at.x * c - at.y * s, at.x * s + at.y * c);
        vec4 violet = vec4(accent, 1.0);
        if (hasCrop > 0.5) {
          float across = max(2.0 * outer, 1e-4);
          vec2 cuv = vec2(q.x, -q.y) / across + 0.5;
          float m = texture2D(cropMap, cuv).r;
          float rim = min(length(at) - inner, outer - length(at));
          if (cropEdge(cuv, 0.35 / across) || (m >= 0.5 && rim < 0.7)) {
            gl_FragColor = vec4(violet.rgb, 0.9);
            return;
          }
        }
        if (kind > 2.5) discard;
        // A spinning position is seen as each place passes the look, so only its radius counts.
        vec2 seen = spin > 0.5 ? length(at) * vec2(sin(lookRad), cos(lookRad)) : at;
        vec3 p = vec3(seen, 0.0);
        vec2 r = normalize(seen);
        float line = fract((at.x + at.y) / 1.41421 / hatchMm);
        vec4 hatched = vec4(hatch, line < 0.22 ? 0.27 : 0.0);
        if (kind < 1.5) {
          // Depth and colour, faded into each other by colourMix.
          float d = colourMix < 0.999 ? depthAt(p, r) : 0.0;
          float k = colourMix > 0.001 ? colourAt(p, r) : 0.0;
          vec4 depthLook = d < 0.12 ? hatched : vec4(violet.rgb, d * 0.47);
          vec4 colourLook = k < 0.12 ? hatched : vec4(violet.rgb, k * 0.47);
          // Mixed with alpha carried along, so a fade does not flash the hatch through.
          vec4 a = vec4(depthLook.rgb * depthLook.a, depthLook.a), b = vec4(colourLook.rgb * colourLook.a, colourLook.a);
          vec4 m = mix(a, b, colourMix * colourMix * (3.0 - 2.0 * colourMix));
          gl_FragColor = m.a > 0.0 ? vec4(m.rgb / m.a, m.a) : vec4(0.0);
          return;
        }
        bool dead = glareAt(p, r);
        float strength = dead ? 0.0 : max(suit.x > 0.0 ? suit.x * depthAt(p, r) : 0.0, suit.y > 0.0 ? suit.y * colourAt(p, r) : 0.0);
        if (!dead && strength < 0.12) discard;
        gl_FragColor = dead ? hatched : vec4(violet.rgb, strength * 0.47);
      }
    `,
  })
}
