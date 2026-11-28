<template>
  <UiDialog :title="t('wizard.title')" @close="$emit('close')">
    <div class="steps small" aria-hidden="true">
      <span :class="{ on: step === 1 }">{{ t('wizard.stepLamp') }}</span>
      <UiIcon :path="mdiChevronRight" :size="16" class="muted" />
      <span :class="{ on: step === 2 }">{{ t('wizard.stepStart') }}</span>
    </div>

    <template v-if="step === 1">
      <div class="cards three" role="radiogroup" :aria-label="t('wizard.stepLamp')">
        <button
          v-for="l in LAMPS"
          :key="l.id"
          type="button"
          role="radio"
          class="card"
          :aria-checked="lamp === l.id"
          :class="{ on: lamp === l.id }"
          @click="lamp = l.id"
          @dblclick="next"
        >
          <span class="figure">
            <img v-if="pictures[l.id]" class="disc" :src="pictures[l.id]" alt="" />
            <svg class="marks" viewBox="0 0 100 100" aria-hidden="true">
              <line v-bind="ray(l.azimuthDeg)" class="ray" />
              <g :transform="lampAt(l.azimuthDeg)"><path :d="mdiLightbulbOn" class="bulb" /></g>
              <g v-if="l.modelAt != null" :transform="itemAt(l.modelAt)"><path :d="mdiCube" class="item" /></g>
              <g v-if="l.pictureAt != null" :transform="itemAt(l.pictureAt)"><path :d="mdiImage" class="item" /></g>
            </svg>
          </span>
          <span class="name">{{ t(l.name) }}</span>
          <span class="small" :class="l.id === 'farRight' ? 'muted' : 'tag'">{{ t(l.fits) }}</span>
        </button>
      </div>
    </template>

    <template v-else>
      <div class="cards two" role="radiogroup" :aria-label="t('wizard.stepStart')">
        <button
          v-for="tpl in DESIGN_TEMPLATES"
          :key="tpl.id"
          type="button"
          role="radio"
          class="card left"
          :aria-checked="template === tpl.id"
          :class="{ on: template === tpl.id }"
          @click="template = tpl.id"
          @dblclick="create"
        >
          <UiIcon :path="tpl.icon" :size="24" />
          <span class="name">{{ t(tpl.name) }}</span>
        </button>
      </div>
      <template v-if="mine.length">
        <div class="small muted">{{ t('wizard.myTemplates') }}</div>
        <div class="cards two" role="radiogroup" :aria-label="t('wizard.myTemplates')">
          <div v-for="u in mine" :key="u.name" class="wrap">
            <button
              type="button"
              role="radio"
              class="card left"
              :aria-checked="template === userKey(u.name)"
              :class="{ on: template === userKey(u.name) }"
              @click="template = userKey(u.name)"
              @dblclick="create"
            >
              <UiIcon :path="mdiShapeOutline" :size="24" />
              <span class="name ellipsis" :data-tooltip="u.name" data-tooltip-overflow>{{ u.name }}</span>
              <span v-if="u.description" class="small muted desc">{{ u.description }}</span>
            </button>
            <UiButton class="remove" icon-only variant="ghost" :icon="mdiTrashCanOutline" :aria-label="t('wizard.deleteTemplate', { name: u.name })" @click="removing = u.name" />
          </div>
        </div>
      </template>
      <div v-if="template === 'spin' && lamp === 'held'" class="notice warn">
        <UiIcon :path="mdiAlertOutline" />
        <div class="grow">
          {{ t('wizard.spinSideLight') }}
          <a role="button" tabindex="0" @click="lamp = 'far'" @keydown.enter="lamp = 'far'">{{ t('wizard.useTopLight') }}</a>
        </div>
      </div>
    </template>

    <UiDialog v-if="removing" :title="t('wizard.deleteTemplateTitle')" @close="removing = ''">
      <p>{{ t('wizard.deleteTemplateBody', { name: removing }) }}</p>
      <template #actions>
        <UiButton variant="ghost" @click="removing = ''">{{ t('common.cancel') }}</UiButton>
        <UiButton variant="danger" @click="removeTemplate">{{ t('common.delete') }}</UiButton>
      </template>
    </UiDialog>

    <template #actions>
      <UiButton v-if="step === 1" variant="ghost" @click="$emit('close')">{{ t('common.cancel') }}</UiButton>
      <UiButton v-else variant="ghost" @click="step = 1">{{ t('common.back') }}</UiButton>
      <UiButton v-if="step === 1" variant="solid" @click="next">{{ t('wizard.next') }}</UiButton>
      <UiButton v-else variant="solid" @click="create">{{ t('wizard.create') }}</UiButton>
    </template>
  </UiDialog>
</template>

<script setup lang="ts">
import { mdiAlertOutline, mdiChevronRight, mdiCube, mdiImage, mdiLightbulbOn, mdiShapeOutline, mdiTrashCanOutline } from '@mdi/js'
import { onMounted, ref } from 'vue'
import { LAMP_PRESETS, lampMmToCylindrical, type LampPresetId } from '../holo/constants'
import { lampPictures } from '../holo/lampPictures'
import { call } from '../api'
import { DESIGN_TEMPLATES, type DesignTemplate, type UserTemplate } from '../holo/templates'
import { t } from '../i18n'
import { notifyError } from '../notices'
import UiButton from './UiButton.vue'
import UiDialog from './UiDialog.vue'
import UiIcon from './UiIcon.vue'

const emit = defineEmits<{ close: []; create: [lamp: LampPresetId, template: DesignTemplate]; createMine: [name: string] }>()

/**
 * Side light suits models, light from above suits colour pictures; the corner light some of each
 * (see `usability.ts`). A small model and picture stand where their zones are widest, clockwise
 * from 12 o'clock.
 */
interface LampCard {
  id: LampPresetId
  name: string
  fits: string
  suit: [number, number]
  modelAt?: number
  pictureAt?: number
}
const LAMPS = ([
  { id: 'held', name: 'holo.lampHeld', fits: 'wizard.fitsModels', suit: [1, 0], modelAt: 180 },
  { id: 'far', name: 'holo.lampFar', fits: 'wizard.fitsPictures', suit: [0, 1], pictureAt: 90 },
  { id: 'farRight', name: 'holo.lampFarRight', fits: 'wizard.fitsBoth', suit: [1, 1], modelAt: 142, pictureAt: 277 },
] satisfies LampCard[]).map((l): LampCard & { azimuthDeg: number } => ({ ...l, suit: l.suit as [number, number], azimuthDeg: lampMmToCylindrical(LAMP_PRESETS[l.id as LampPresetId]).azimuthDeg }))

const step = ref<1 | 2>(1)
const lamp = ref<LampPresetId>('held')
const template = ref<string>(DESIGN_TEMPLATES[0].id)
const pictures = ref<Partial<Record<LampPresetId, string>>>({})
/** The templates the user saved; picked by `userKey`, so no name can be mistaken for a built-in id. */
const mine = ref<UserTemplate[]>([])
const removing = ref('')
const userKey = (name: string) => `user:${name}`

async function loadMine() {
  try {
    mine.value = await call<UserTemplate[]>('design_templates')
  } catch {
    mine.value = []
  }
}
async function removeTemplate() {
  const name = removing.value
  removing.value = ''
  try {
    await call('design_template_delete', { name })
    if (template.value === userKey(name)) template.value = DESIGN_TEMPLATES[0].id
  } catch (e) {
    notifyError(String(e))
  }
  await loadMine()
}

onMounted(() => {
  void loadMine()
  try {
    pictures.value = lampPictures(Object.fromEntries(LAMPS.map((l) => [l.id, { at: LAMP_PRESETS[l.id], suit: l.suit }])), Math.round(112 * 2 * (window.devicePixelRatio || 1)))
  } catch {
    // Without WebGL the cards still show where each lamp stands.
  }
})

/** The disc picture spans 14 to 86 of the 100-unit figure; the lamp stands just outside it. */
const polar = (deg: number, r: number) => [50 + r * Math.sin((deg * Math.PI) / 180), 50 - r * Math.cos((deg * Math.PI) / 180)]
function ray(deg: number) {
  const [x1, y1] = polar(deg, 40)
  const [x2, y2] = polar(deg, 30)
  return { x1, y1, x2, y2 }
}
function lampAt(deg: number) {
  const [x, y] = polar(deg, 44)
  return `translate(${x - 6} ${y - 6}) scale(0.5)`
}
/** A small model or picture on the middle of the written ring (41 mm of the disc's 60). */
function itemAt(deg: number) {
  const [x, y] = polar(deg, (36 * 41) / 60)
  return `translate(${x - 5} ${y - 5}) scale(${10 / 24})`
}

function next() {
  step.value = 2
}
function create() {
  const own = mine.value.find((u) => userKey(u.name) === template.value)
  // A template the user saved keeps its own lamp: the one chosen first is for built-in ones.
  if (own) return emit('createMine', own.name)
  const tpl = DESIGN_TEMPLATES.find((x) => x.id === template.value) ?? DESIGN_TEMPLATES[0]
  emit('create', lamp.value, tpl)
}
</script>

<style scoped>
.steps { display: flex; align-items: center; gap: var(--oc-space-2xs); color: var(--oc-fg-muted); }
.steps .on { color: var(--oc-fg-default); font-weight: 600; }
.cards { display: grid; gap: var(--oc-space-sm); }
.cards.three { grid-template-columns: repeat(3, 1fr); }
.cards.two { grid-template-columns: repeat(3, 1fr); }
.card { display: flex; flex-direction: column; align-items: center; gap: var(--oc-space-2xs); padding: var(--oc-space-sm); border: 1px solid var(--oc-border-muted); border-radius: var(--oc-radius-control); background: var(--oc-bg-base); color: var(--oc-fg-default); text-align: center; }
.card.left { align-items: flex-start; text-align: left; padding: var(--oc-space-md); }
.wrap { position: relative; display: flex; }
.wrap .card { flex: 1; min-width: 0; }
.wrap .remove { position: absolute; top: var(--oc-space-2xs); right: var(--oc-space-2xs); opacity: 0; }
.wrap:hover .remove, .wrap:focus-within .remove { opacity: 1; }
.name.ellipsis { max-width: 100%; }
.desc { display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
.card:hover { border-color: var(--oc-border-strong); }
.card.on { border-color: var(--oc-accent); background: var(--oc-bg-accent-subtle); }
.name { font-weight: 600; }
.tag { color: var(--oc-fg-accent); }
.figure { position: relative; width: 112px; height: 112px; }
.disc { position: absolute; left: 14%; top: 14%; width: 72%; height: 72%; }
.marks { position: absolute; inset: 0; width: 100%; height: 100%; overflow: visible; }
.ray { stroke: var(--oc-accent); stroke-width: 1.2; stroke-dasharray: 2 2; }
.bulb { fill: var(--oc-accent); }
.item { fill: var(--oc-accent-fg); }
</style>
