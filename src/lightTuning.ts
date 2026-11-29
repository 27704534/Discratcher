// TEMPORARY: values of the light theme, tuned by hand from a panel (`LightTuning.vue`) and copied
// out as JSON. Remove once the values are written back into tokens.css and the shader.
import { reactive, watch } from 'vue'
import { scheme } from './theme'

export const lightTuning = reactive({
  /** Stage backdrop, before the tone curve: edge and centre. */
  stageEdge: 1.3,
  stageCentre: 1.42,
  /** How much the stage darkens towards the corners. */
  vignette: 0.08,
  /** What the disc mirrors: the room below and above. */
  roomLow: 0.3,
  roomHigh: 0.62,
  /** Card: white's opacity, and its shadow. */
  cardAlpha: 1,
  shadowY: 4,
  shadowBlur: 16,
  shadowAlpha: 0.08,
  contactAlpha: 0.05,
  /** Between cards in the calibration list, px. */
  gap: 6,
})

const TOKENS = ['--oc-bg-glass', '--oc-glass-edge', '--oc-card-gap'] as const

function apply() {
  const root = document.documentElement
  if (scheme.value !== 'light') {
    for (const t of TOKENS) root.style.removeProperty(t)
    return
  }
  const t = lightTuning
  root.style.setProperty('--oc-bg-glass', `rgba(255, 255, 255, ${t.cardAlpha})`)
  root.style.setProperty('--oc-glass-edge', `0 1px 2px rgba(31, 36, 48, ${t.contactAlpha}), 0 ${t.shadowY}px ${t.shadowBlur}px rgba(31, 36, 48, ${t.shadowAlpha})`)
  root.style.setProperty('--oc-card-gap', `${t.gap}px`)
}

watch([lightTuning, scheme], apply, { deep: true, immediate: true })
