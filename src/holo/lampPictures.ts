// Small pictures of the disc under each lamp preset, for the new-design wizard: the lamp's glare
// band hatched and the places that suit models or colour pictures shaded, by the same shader the
// editor uses, drawn once and kept.
import { Color, Mesh, MeshBasicMaterial, OrthographicCamera, RingGeometry, Scene, Vector2, Vector3, WebGLRenderer } from 'three'
import { DEFAULT_DATA_INNER_MM, DEFAULT_DATA_OUTER_MM, DEFAULT_DISTANCE_MM, DISC_HOLE_RADIUS_MM, physicalOuterMm, type Vec3 } from './constants'
import { ZONE_KIND_VALUE, zonesMaterial } from './usability'
import { themeColor } from '../theme'

const cache = new Map<string, string>()

/** What one picture shows: the lamp, and how much the places suiting models and colour pictures are shaded. */
export interface LampPicture {
  at: Vec3
  suit: [models: number, colour: number]
}

/** One PNG data URL per lamp, `px` across, of the disc seen from the eye. */
export function lampPictures(lamps: Record<string, LampPicture>, px: number, dataOuterMm = DEFAULT_DATA_OUTER_MM): Record<string, string> {
  const key = (id: string, l: LampPicture) => `${id}:${l.at}:${l.suit}:${px}:${dataOuterMm}`
  const missing = Object.entries(lamps).filter(([id, l]) => !cache.has(key(id, l)))
  if (missing.length) {
    const canvas = document.createElement('canvas')
    const renderer = new WebGLRenderer({ canvas, antialias: true, alpha: true, preserveDrawingBuffer: true })
    renderer.setPixelRatio(1)
    renderer.setSize(px, px, false)
    renderer.setClearColor(new Color(0), 0)
    const r = physicalOuterMm(dataOuterMm)
    const camera = new OrthographicCamera(-r, r, r, -r, -10, 10)
    const scene = new Scene()
    const base = new Mesh(new RingGeometry(DISC_HOLE_RADIUS_MM, r, 128), new MeshBasicMaterial({ color: themeColor('--oc-3d-disc-face') }))
    const data = new Mesh(new RingGeometry(DEFAULT_DATA_INNER_MM, dataOuterMm, 128), new MeshBasicMaterial({ color: themeColor('--oc-3d-disc-data') }))
    const zones = zonesMaterial()
    zones.uniforms.kind.value = ZONE_KIND_VALUE.none
    zones.uniforms.distance.value = DEFAULT_DISTANCE_MM
    zones.uniforms.hatchMm.value = 5
    const glare = new Mesh(new RingGeometry(DEFAULT_DATA_INNER_MM, dataOuterMm, 128), zones)
    data.position.z = 0.01
    glare.position.z = 0.02
    scene.add(base, data, glare)
    try {
      for (const [id, l] of missing) {
        ;(zones.uniforms.lamp.value as Vector3).set(...l.at)
        ;(zones.uniforms.suit.value as Vector2).set(...l.suit)
        renderer.render(scene, camera)
        cache.set(key(id, l), canvas.toDataURL('image/png'))
      }
    } finally {
      for (const m of [base, data, glare]) {
        m.geometry.dispose()
        ;(m.material as MeshBasicMaterial).dispose()
      }
      renderer.dispose()
      renderer.forceContextLoss()
    }
  }
  return Object.fromEntries(Object.entries(lamps).map(([id, l]) => [id, cache.get(key(id, l)) ?? '']))
}
