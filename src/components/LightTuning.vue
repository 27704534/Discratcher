<template>
  <!-- TEMPORARY: tuning the light theme by hand. Remove with src/lightTuning.ts. -->
  <div v-if="scheme === 'light'" class="tuning" :class="{ open }">
    <button type="button" class="head" @click="open = !open">
      <span class="grow">浅色调试</span>
      <span class="small muted">{{ open ? '收起' : '展开' }}</span>
    </button>
    <template v-if="open">
      <div class="sliders">
        <UiSlider v-for="s in SLIDERS" :key="s.key" v-model="lightTuning[s.key]" :label="s.label" :min="s.min" :max="s.max" :step="s.step" :format="(v) => String(v)" />
      </div>
      <div class="row">
        <UiButton variant="ghost" @click="reset">重置</UiButton>
        <span class="grow"></span>
        <UiButton variant="solid" :icon="copied ? mdiCheck : mdiContentCopy" @click="copy">{{ copied ? '已复制' : '复制 JSON' }}</UiButton>
      </div>
    </template>
  </div>
</template>

<script setup lang="ts">
import { mdiCheck, mdiContentCopy } from '@mdi/js'
import { ref } from 'vue'
import { lightTuning } from '../lightTuning'
import { scheme } from '../theme'
import UiButton from './UiButton.vue'
import UiSlider from './UiSlider.vue'

type Key = keyof typeof lightTuning
const SLIDERS: { key: Key; label: string; min: number; max: number; step: number }[] = [
  { key: 'stageEdge', label: '舞台亮度（边缘）', min: 0.6, max: 2.5, step: 0.01 },
  { key: 'stageCentre', label: '舞台亮度（中心）', min: 0.6, max: 2.5, step: 0.01 },
  { key: 'vignette', label: '舞台暗角', min: 0, max: 0.5, step: 0.01 },
  { key: 'roomLow', label: '光盘反射环境（下）', min: 0, max: 1.5, step: 0.01 },
  { key: 'roomHigh', label: '光盘反射环境（上）', min: 0, max: 1.5, step: 0.01 },
  { key: 'cardAlpha', label: '卡片不透明度', min: 0.5, max: 1, step: 0.01 },
  { key: 'shadowY', label: '阴影下移 px', min: 0, max: 16, step: 1 },
  { key: 'shadowBlur', label: '阴影模糊 px', min: 0, max: 48, step: 1 },
  { key: 'shadowAlpha', label: '阴影浓度', min: 0, max: 0.3, step: 0.005 },
  { key: 'contactAlpha', label: '贴边阴影浓度', min: 0, max: 0.3, step: 0.005 },
  { key: 'gap', label: '卡片间距 px', min: 0, max: 16, step: 1 },
]
const initial = { ...lightTuning }
const open = ref(true)
const copied = ref(false)

function reset() {
  Object.assign(lightTuning, initial)
}
async function copy() {
  await navigator.clipboard.writeText(JSON.stringify(lightTuning, null, 2))
  copied.value = true
  setTimeout(() => (copied.value = false), 1500)
}
</script>

<style scoped>
.tuning { position: fixed; right: 16px; bottom: 16px; z-index: 1500; width: 280px; max-height: calc(100vh - 80px); overflow-y: auto; display: flex; flex-direction: column; gap: var(--oc-space-sm); padding: var(--oc-space-sm) var(--oc-space-md); border-radius: var(--oc-radius-surface); background: var(--oc-bg-surface); border: 1px solid var(--oc-border-default); box-shadow: var(--oc-shadow-lg); }
.head { display: flex; align-items: center; gap: var(--oc-space-sm); height: var(--oc-size-md); padding: 0; border: 0; background: transparent; color: var(--oc-fg-default); font-weight: 600; text-align: left; cursor: pointer; }
.sliders { display: flex; flex-direction: column; gap: var(--oc-space-sm); }
</style>
