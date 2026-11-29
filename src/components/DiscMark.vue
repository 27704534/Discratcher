<template>
  <!-- A blank disc to scale, on the frame's own background: 120 mm across, the data area from 46 mm, the clamping ring
       from 33 mm and the 15 mm hole, with the light caught across the recordable side. -->
  <svg class="disc-mark" viewBox="0 0 100 100" aria-hidden="true">
    <circle class="face" cx="50" cy="50" r="48" />
    <path class="sheen" d="M50 50 L84.6 16.7 A48 48 0 0 1 95.1 33.6 Z M50 50 L15.4 83.3 A48 48 0 0 1 4.9 66.4 Z" />
    <circle class="hub" cx="50" cy="50" r="18.4" />
    <circle class="hub-tint" cx="50" cy="50" r="18.4" />
    <circle class="line faint" cx="50" cy="50" r="13.2" />
    <circle class="line" cx="50" cy="50" r="48" />
    <circle class="hole" cx="50" cy="50" r="6" />
  </svg>
</template>

<style scoped>
.disc-mark { display: block; width: 100%; height: auto; aspect-ratio: 1; }
.face { fill: currentColor; fill-opacity: 0.07; }
.sheen { fill: currentColor; fill-opacity: 0.09; }
.hub { fill: var(--oc-bg-base); stroke: currentColor; stroke-opacity: 0.35; stroke-width: 1px; vector-effect: non-scaling-stroke; }
.hub-tint { fill: currentColor; fill-opacity: 0.04; }
.line { fill: none; stroke: currentColor; stroke-opacity: 0.55; stroke-width: 1.25px; vector-effect: non-scaling-stroke; }
.line.faint { stroke-opacity: 0.2; }
.hole { fill: var(--oc-bg-base); stroke: currentColor; stroke-opacity: 0.55; stroke-width: 1.25px; vector-effect: non-scaling-stroke; }
</style>
