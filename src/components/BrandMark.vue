<template>
  <!-- The D: a bar and half a disc, the disc's ends rounded and its hole in the flat edge.
       `colourful` draws it as the app icon does: the accent, lighter at the top, and the rainbow
       its tracks catch; otherwise it is one colour, the text's. -->
  <svg viewBox="0 0 466 600" fill="currentColor" aria-hidden="true">
    <defs v-if="colourful">
      <linearGradient :id="`${id}-v`" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" class="top" />
        <stop offset="1" class="bottom" />
      </linearGradient>
      <linearGradient :id="`${id}-rainbow`" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0" stop-color="#FF7AA8" />
        <stop offset="0.3" stop-color="#FFD36B" />
        <stop offset="0.55" stop-color="#7CF0B4" />
        <stop offset="0.8" stop-color="#7CC4FF" />
        <stop offset="1" stop-color="#C9A8FF" />
      </linearGradient>
      <clipPath :id="`${id}-disc`"><path :d="DISC" /></clipPath>
      <filter :id="`${id}-soft`" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="16" /></filter>
    </defs>
    <g :fill="colourful ? `url(#${id}-v)` : undefined">
      <path :d="BAR" />
      <path :d="DISC" />
    </g>
    <!-- Light caught by the tracks: the diffraction a carved picture is made of. -->
    <g v-if="colourful" :clip-path="`url(#${id}-disc)`">
      <g :filter="`url(#${id}-soft)`" opacity="0.8">
        <path d="M160 300L298.3 -10.6A340 340 0 0 1 435.1 100.2Z" :fill="`url(#${id}-rainbow)`" />
        <path d="M160 300L435.1 499.8A340 340 0 0 1 298.3 610.6Z" :fill="`url(#${id}-rainbow)`" />
      </g>
    </g>
  </svg>
</template>

<script setup lang="ts">
import { useId } from 'vue'

defineProps<{ colourful?: boolean }>()

const BAR = 'M56 0H126A14 14 0 0 1 140 14V586A14 14 0 0 1 126 600H56A56 56 0 0 1 0 544V56A56 56 0 0 1 56 0Z'
const DISC = 'M160 14A14 14 0 0 1 174 0.33A300 300 0 0 1 174 599.67A14 14 0 0 1 160 586V364A64 64 0 0 0 160 236Z'
// Ids are page-wide: each mark needs its own.
const id = `brand-${useId()}`
</script>

<style scoped>
/* As the icon's #A56BFF to #7B36F2, made from whichever accent is chosen. */
.top { stop-color: color-mix(in oklab, var(--oc-accent) 72%, white); }
.bottom { stop-color: var(--oc-accent); }
</style>
