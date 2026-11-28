<template>
  <section class="section">
    <div class="title">{{ t('carve.tone') }}</div>
    <UiSwitch v-model="layer.invert">{{ t('carve.invert') }}</UiSwitch>
    <UiSlider v-model="layer.brightness" :label="t('carve.brightness')" :min="-100" :max="100" :step="1" />
    <UiSlider v-model="layer.contrast" :label="t('carve.contrast')" :min="-100" :max="100" :step="1" />
    <UiSwitch v-model="layer.pixelated">{{ t('carve.pixelated') }}</UiSwitch>
  </section>
  <section class="section">
    <div class="title">{{ t('carve.effects') }}</div>
    <UiSwitch :model-value="layer.ring" @update:model-value="setRing">{{ t('carve.ring') }}</UiSwitch>
    <UiSwitch v-model="layer.repeat">{{ t('carve.repeat') }}</UiSwitch>
    <template v-if="layer.repeat">
      <UiSlider v-model="layer.repeatDensity" :label="t('carve.repeatDensity')" :min="20" :max="100" :step="1" :format="(v) => `${Math.round(v)}%`" />
      <UiSlider v-model="layer.repeatAngle" :label="t('carve.repeatAngle')" :min="-90" :max="90" :step="0.5" :format="(v) => `${v.toFixed(1)}°`" />
      <UiSlider v-model="layer.repeatStagger" :label="t('carve.repeatStagger')" :min="0" :max="50" :step="1" :format="(v) => `${Math.round(v)}%`" />
    </template>
  </section>
</template>

<script setup lang="ts">
// How a picture's greys are carved, and its ring and repeats: the carve page's and the hologram's flat
// pictures alike.
import { t } from '../i18n'
import { ringCoverSize } from '../ringMap'
import type { Layer } from '../types'
import UiSlider from './UiSlider.vue'
import UiSwitch from './UiSwitch.vue'

const props = defineProps<{ layer: Layer }>()

/** Bent into a ring, a picture keeps its place and turn and is sized to reach the rim; back flat, to its old size. */
function setRing(on: boolean) {
  const l = props.layer
  if (l.ring === on) return
  const ring = ringCoverSize(l)
  const flat = Math.max(l.width, l.height) / Math.max(1, Math.min(l.width, l.height))
  Object.assign(l, { ring: on, size: on ? l.size * (ring / flat) : l.size * (flat / ring) })
}
</script>
