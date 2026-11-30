<template>
  <div class="dev-pose">
    <div class="head small">
      <span class="grow">Disc pose: {{ s.view }}</span>
      <UiButton icon-only variant="ghost" :icon="mdiClose" aria-label="Close" @click="close" />
    </div>
    <template v-if="poseTuner.tune">
      <UiSlider v-for="f in FIELDS" :key="f.key" v-model="poseTuner.tune[f.key]" :label="f.key" :min="f.min" :max="f.max" :step="0.005" :format="(v) => v.toFixed(3)" />
      <code class="mono small selectable">{{ poseSource(poseTuner.tune) }}</code>
      <div class="row">
        <UiButton variant="solid" @click="copy">{{ copied ? 'Copied' : 'Copy' }}</UiButton>
        <UiButton variant="ghost" @click="reset">Reset</UiButton>
      </div>
    </template>
  </div>
</template>

<script setup lang="ts">
// Dev builds only, and so never translated: sliders for the decorative disc's pose on the
// current page, and the values to paste into DiscStage's poseFor.
import { mdiClose } from '@mdi/js'
import { ref } from 'vue'
import { poseSource, poseTuner, type PoseTune } from '../devPose'
import { useStudio } from '../stores/studio'
import UiButton from './UiButton.vue'
import UiSlider from './UiSlider.vue'

const s = useStudio()
const FIELDS: { key: keyof PoseTune; min: number; max: number }[] = [
  { key: 'xShare', min: -1.5, max: 1.5 },
  { key: 'y', min: -2, max: 2 },
  { key: 'scale', min: 0.2, max: 3 },
  { key: 'tiltX', min: -1.57, max: 1.57 },
  { key: 'tiltY', min: -1.57, max: 1.57 },
  { key: 'dim', min: 0, max: 1 },
  { key: 'lean', min: 0, max: 0.5 },
]

const copied = ref(false)
async function copy() {
  if (!poseTuner.tune) return
  await navigator.clipboard.writeText(poseSource(poseTuner.tune)).catch(() => {})
  copied.value = true
  setTimeout(() => (copied.value = false), 1200)
}
const reset = () => poseTuner.base && (poseTuner.tune = { ...poseTuner.base })
function close() {
  poseTuner.open = false
  poseTuner.tune = null
}
</script>

<style scoped>
.dev-pose { position: fixed; left: calc(var(--oc-rail-width) + var(--oc-space-md)); bottom: var(--oc-space-md); z-index: var(--oc-z-overlay); width: 300px; padding: var(--oc-space-md); display: flex; flex-direction: column; gap: var(--oc-space-sm); background: var(--oc-bg-surface); border: 1px solid var(--oc-border-default); border-radius: var(--oc-radius-surface); box-shadow: var(--oc-shadow-md); }
.head, .row { display: flex; align-items: center; gap: var(--oc-space-sm); }
.grow { flex: 1; }
code { word-break: break-all; color: var(--oc-fg-muted); }
</style>
