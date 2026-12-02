// The lamp the designs are lit by, drawn as a small glowing ball with a soft cone of light from it
// onto the disc. Shared by the designer and the viewing guide on the burn page. Millimetres.
import {
  AdditiveBlending,
  BufferGeometry,
  DoubleSide,
  Float32BufferAttribute,
  Mesh,
  MeshBasicMaterial,
  ShaderMaterial,
  SphereGeometry,
  Uint16BufferAttribute,
  type Vector3,
} from 'three'
import { tint } from '../theme'

const SEGMENTS = 96

export interface LampModel {
  mesh: Mesh<SphereGeometry, MeshBasicMaterial>
  cone: Mesh<BufferGeometry, ShaderMaterial>
  /** Spread the cone from `at` to the disc's rim of `radiusMm`. */
  aim: (at: Vector3, radiusMm: number) => void
  /** 0 hidden to 1 shown, eased by the caller; the ball stays. */
  fade: (f: number) => void
  dispose: () => void
}

export function createLampModel(): LampModel {
  const mesh = new Mesh(new SphereGeometry(7, 24, 16), tint(new MeshBasicMaterial(), '--oc-3d-lamp'))

  // Vertex 0 is the apex at the lamp (along = 0); vertices 1..N are the disc outer circle (along = 1).
  const along = new Float32Array(SEGMENTS + 1)
  const indices = new Uint16Array(SEGMENTS * 3)
  for (let i = 0; i < SEGMENTS; i++) {
    along[i + 1] = 1
    indices[i * 3] = 0
    indices[i * 3 + 1] = i + 1
    indices[i * 3 + 2] = ((i + 1) % SEGMENTS) + 1
  }
  const geo = new BufferGeometry()
  geo.setAttribute('position', new Float32BufferAttribute(new Float32Array((SEGMENTS + 1) * 3), 3))
  geo.setAttribute('along', new Float32BufferAttribute(along, 1))
  geo.setIndex(new Uint16BufferAttribute(indices, 1))
  const mat = new ShaderMaterial({
    transparent: true,
    depthWrite: false,
    blending: AdditiveBlending,
    side: DoubleSide,
    uniforms: { fade: { value: 1 } },
    vertexShader: `
      attribute float along;
      varying float vAlong;
      void main() {
        vAlong = along;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
      }
    `,
    fragmentShader: `
      uniform float fade;
      varying float vAlong;
      void main() {
        float f = fade * fade * (3.0 - 2.0 * fade);
        float alpha = mix(0.02, 0.10, vAlong) * f;
        gl_FragColor = vec4(1.0, 0.953, 0.839, alpha);
      }
    `,
  })
  const cone = new Mesh(geo, mat)
  cone.renderOrder = 11
  cone.raycast = () => {}

  function aim(at: Vector3, radiusMm: number) {
    const pos = geo.getAttribute('position') as Float32BufferAttribute
    pos.setXYZ(0, at.x, at.y, at.z)
    for (let i = 0; i < SEGMENTS; i++) {
      const a = (i / SEGMENTS) * Math.PI * 2
      pos.setXYZ(i + 1, Math.cos(a) * radiusMm, Math.sin(a) * radiusMm, 0)
    }
    pos.needsUpdate = true
    geo.computeBoundingSphere()
  }

  function fade(f: number) {
    mat.uniforms.fade.value = f
    cone.visible = f > 0
  }

  function dispose() {
    mesh.geometry.dispose()
    mesh.material.dispose()
    geo.dispose()
    mat.dispose()
  }

  return { mesh, cone, aim, fade, dispose }
}
