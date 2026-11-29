<template>
  <UiDialog wide :title="t('wizard.title')" @close="busy || $emit('close')">
    <div class="layout">
      <div class="pick">
        <UiSelect :model-value="lampId" :label="t('wizard.lamp')" :options="lampOptions" @update:model-value="setLamp" />
        <div class="cards" role="listbox" :aria-label="t('wizard.templates')" tabindex="0" @keydown="onGridKey">
          <button
            v-for="c in cards"
            :key="c.key"
            :ref="(el) => (cardEls[c.key] = el as HTMLElement | null)"
            type="button"
            role="option"
            class="card"
            tabindex="-1"
            :aria-selected="picked === c.key"
            :class="{ on: picked === c.key }"
            @click="picked = c.key"
            @dblclick="create"
          >
            <span class="figure">
              <img v-if="c.thumb && thumbUrls[c.thumb]" :src="thumbUrls[c.thumb]" alt="" />
              <UiIcon v-else :path="c.icon" :size="28" class="muted" />
            </span>
            <span class="name ellipsis" :data-tooltip="c.title" data-tooltip-overflow>{{ c.title }}</span>
            <span class="small muted ellipsis">{{ c.tag }}</span>
          </button>
        </div>
        <div v-if="community.state === 'loading'" class="small muted">{{ t('wizard.communityLoading') }}</div>
        <div v-else-if="community.state === 'offline'" class="small muted">{{ t('wizard.communityOffline') }}</div>
        <div v-else-if="community.state === 'failed'" class="small muted row">
          <span>{{ t('wizard.communityFailed') }}</span>
          <a role="button" tabindex="0" @click="loadCommunity" @keydown.enter="loadCommunity">{{ t('wizard.retry') }}</a>
        </div>
        <div v-if="hiddenCount" class="small muted row">
          <span>{{ t('wizard.hiddenOther', { n: hiddenCount }) }}</span>
          <a role="button" tabindex="0" @click="showAll = true" @keydown.enter="showAll = true">{{ t('wizard.showAll') }}</a>
        </div>
      </div>

      <div class="detail">
        <div class="preview">
          <img v-if="current?.thumb && thumbUrls[current.thumb]" :src="thumbUrls[current.thumb]" alt="" />
          <img v-else-if="lampPicture" :src="lampPicture" alt="" />
        </div>
        <div class="name">{{ current?.title }}</div>
        <div v-if="current?.description" class="small muted desc">{{ current.description }}</div>
        <div v-if="current?.community" class="small muted">
          {{ t('wizard.by') }}
          <a role="button" tabindex="0" @click="openInBrowser(profileOf(current.community))" @keydown.enter="openInBrowser(profileOf(current.community))">{{ current.community.author.name || current.community.author.login }}</a>
        </div>
        <div v-if="current?.mine" class="row">
          <a role="button" tabindex="0" class="small" @click="removing = current.mine.name" @keydown.enter="removing = current.mine.name">{{ t('wizard.deleteTemplateShort') }}</a>
        </div>
        <div v-if="current?.key === 'builtin:spin' && lampId === 'held'" class="notice warn small">
          <UiIcon :path="mdiAlertOutline" />
          <div class="grow">
            {{ t('wizard.spinSideLight') }}
            <a role="button" tabindex="0" @click="setLamp('far')" @keydown.enter="setLamp('far')">{{ t('wizard.useTopLight') }}</a>
          </div>
        </div>

        <div class="grow"></div>
        <label class="field">
          <span class="small muted">{{ t('holo.designName') }}</span>
          <input v-model="name" class="text-input" autocomplete="off" @input="nameTouched = true" @keydown.enter.prevent="create" />
          <span v-if="nameError" class="small field-error">{{ nameError }}</span>
        </label>
        <div class="field">
          <span class="small muted">{{ t('holo.designLocation') }}</span>
          <div class="location-row">
            <span class="grow small muted ellipsis" :data-tooltip="location || undefined">{{ location }}</span>
            <UiButton variant="ghost" :disabled="busy" @click="chooseLocation">{{ t('holo.chooseLocation') }}</UiButton>
          </div>
        </div>
        <UiAdvanced>
          <label class="field">
            <span class="small muted">{{ t('wizard.description') }}</span>
            <textarea v-model="description" class="text-input area" rows="2"></textarea>
          </label>
          <label class="switch-row">
            <span class="grow small">{{ t('wizard.showAllLamps') }}</span>
            <UiSwitch v-model="showAll" :aria-label="t('wizard.showAllLamps')" />
          </label>
          <a role="button" tabindex="0" class="small" @click="openInBrowser(TEMPLATES_REPOSITORY_URL)" @keydown.enter="openInBrowser(TEMPLATES_REPOSITORY_URL)">{{ t('wizard.libraryPage') }}</a>
        </UiAdvanced>
        <div v-if="error" class="small field-error">{{ error }}</div>
      </div>
    </div>

    <UiDialog v-if="removing" :title="t('wizard.deleteTemplateTitle')" @close="removing = ''">
      <p>{{ t('wizard.deleteTemplateBody', { name: removing }) }}</p>
      <template #actions>
        <UiButton variant="ghost" @click="removing = ''">{{ t('common.cancel') }}</UiButton>
        <UiButton variant="danger" @click="removeTemplate">{{ t('common.delete') }}</UiButton>
      </template>
    </UiDialog>

    <template #actions>
      <UiButton variant="ghost" :disabled="busy" @click="$emit('close')">{{ t('common.cancel') }}</UiButton>
      <UiButton variant="solid" :disabled="!canCreate" @click="create">{{ busy ? t('wizard.creating') : t('wizard.create') }}</UiButton>
    </template>
  </UiDialog>
</template>

<script setup lang="ts">
import { mdiAlertOutline, mdiEarth, mdiShapeOutline } from '@mdi/js'
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { call, defaultDesignLocation, openInBrowser, pickFolder } from '../api'
import { communityThumb, fetchCommunity, profileOf, TEMPLATES_REPOSITORY_URL, type CommunityTemplate } from '../holo/community'
import { lampPresetOf, lampsNear, namedLamps, SUITS_LAMP, type Lamp } from '../holo/lampMatch'
import { lampPictures } from '../holo/lampPictures'
import { DESIGN_TEMPLATES, type DesignTemplate, type UserTemplate } from '../holo/templates'
import { t } from '../i18n'
import { useStudio } from '../stores/studio'
import UiAdvanced from './UiAdvanced.vue'
import UiButton from './UiButton.vue'
import UiDialog from './UiDialog.vue'
import UiIcon from './UiIcon.vue'
import UiSelect from './UiSelect.vue'
import UiSwitch from './UiSwitch.vue'

/** Where a new design starts from. A built-in template takes the chosen lamp; the others keep their own. */
export type DesignStart =
  | { kind: 'builtIn'; template: DesignTemplate; lamp: Lamp }
  | { kind: 'mine'; name: string }
  | { kind: 'community'; template: CommunityTemplate }
export interface DesignTarget {
  name: string
  dir: string
  location: string
  description: string
}

const props = defineProps<{
  /** Makes the design and saves it in its folder; a failure stays in the dialog. */
  create: (start: DesignStart, target: DesignTarget) => Promise<void>
  nameError: (name: string) => string
  joinPath: (parent: string, name: string) => string
}>()
defineEmits<{ close: [] }>()
const s = useStudio()

// ---- The lamp: a filter over the templates, and the lamp a built-in template starts with ----
const LAMP_KEY = 'discratcher.holo.newDesignLamp'
const lamps = computed(() => namedLamps())
const lampId = ref(readLamp())
function readLamp() {
  try {
    return localStorage.getItem(LAMP_KEY) || 'held'
  } catch {
    return 'held'
  }
}
const lamp = computed(() => lamps.value.find((l) => l.id === lampId.value) ?? lamps.value[0])
function setLamp(id: string) {
  lampId.value = id
  try {
    localStorage.setItem(LAMP_KEY, id)
  } catch {
    // Remembered for this session only.
  }
}
const lampLabel = (l: { builtIn: boolean; name: string }) => (l.builtIn ? t(l.name) : l.name)
const lampNameOf = (l: Lamp) => {
  const id = lampPresetOf(l)
  const named = lamps.value.find((x) => x.id === id)
  return named ? lampLabel(named) : t('holo.lampCustom')
}

// ---- The templates ----
const mine = ref<UserTemplate[]>([])
const community = reactive<{ state: 'loading' | 'ready' | 'offline' | 'failed'; templates: CommunityTemplate[] }>({ state: 'loading', templates: [] })
const showAll = ref(false)
const thumbUrls = reactive<Record<string, string>>({})

interface Card {
  key: string
  title: string
  tag: string
  icon: string
  description?: string | null
  thumb?: string
  lamp?: Lamp
  builtIn?: DesignTemplate
  mine?: UserTemplate
  community?: CommunityTemplate
}
const suits = (c: Card) => !c.lamp || lampsNear(c.lamp, lamp.value, SUITS_LAMP)
const allCards = computed<Card[]>(() => [
  ...DESIGN_TEMPLATES.map((tpl) => ({ key: `builtin:${tpl.id}`, title: t(tpl.name), tag: t('wizard.builtIn'), icon: tpl.icon, builtIn: tpl })),
  ...mine.value.map((u) => {
    const l = u.lampMm ? { lampMm: u.lampMm, distanceMm: u.distanceMm ?? 350 } : undefined
    return { key: `mine:${u.name}`, title: u.name, tag: l ? lampNameOf(l) : t('wizard.myTemplates'), icon: mdiShapeOutline, description: u.description, lamp: l, mine: u }
  }),
  ...community.templates.map((c) => ({
    key: `community:${c.id}`,
    title: c.name,
    tag: c.author.name || c.author.login,
    icon: mdiEarth,
    description: c.description,
    thumb: c.thumb,
    lamp: { lampMm: c.lampMm, distanceMm: c.distanceMm },
    community: c,
  })),
])
const cards = computed(() => (showAll.value ? allCards.value : allCards.value.filter(suits)))
const hiddenCount = computed(() => allCards.value.length - cards.value.length)
const lampOptions = computed(() =>
  lamps.value.map((l) => {
    const n = allCards.value.filter((c) => c.lamp && lampsNear(c.lamp, l, SUITS_LAMP)).length
    return { value: l.id, label: n ? `${lampLabel(l)}（${n}）` : lampLabel(l) }
  }),
)

const picked = ref(`builtin:${DESIGN_TEMPLATES[0].id}`)
const current = computed(() => allCards.value.find((c) => c.key === picked.value))
// A template hidden by the lamp is not left picked.
watch(cards, (list) => {
  if (!list.some((c) => c.key === picked.value)) picked.value = list[0]?.key ?? ''
})

const lampPicture = computed(() => {
  try {
    const id = lamp.value.id
    // Side light suits models, light from above colour pictures (see `usability.ts`).
    const suit: [number, number] = id === 'held' ? [1, 0] : id === 'far' ? [0, 1] : [1, 1]
    return lampPictures({ [id]: { at: lamp.value.lampMm, suit } }, Math.round(200 * (window.devicePixelRatio || 1)))[id]
  } catch {
    return ''
  }
})

watch(
  () => cards.value.map((c) => c.thumb).filter((x): x is string => !!x),
  (paths) => {
    for (const p of paths) if (!(p in thumbUrls)) {
      thumbUrls[p] = ''
      communityThumb(p).then((url) => (thumbUrls[p] = url), () => {})
    }
  },
)

async function loadMine() {
  try {
    mine.value = await call('design_templates')
  } catch {
    mine.value = []
  }
}
async function loadCommunity() {
  community.state = 'loading'
  try {
    const l = await fetchCommunity()
    community.templates = l.templates
    community.state = l.offline ? 'offline' : 'ready'
  } catch {
    community.state = 'failed'
  }
}

const removing = ref('')
async function removeTemplate() {
  const n = removing.value
  removing.value = ''
  try {
    await call('design_template_delete', { name: n })
  } catch (e) {
    error.value = String(e)
  }
  await loadMine()
}

// ---- The design's name and folder, asked here so creating saves it straight away ----
const name = ref('')
const nameTouched = ref(false)
const description = ref('')
const location = ref('')
const error = ref('')
const busy = ref(false)
const nameError = computed(() => props.nameError(name.value.trim()))
const canCreate = computed(() => !busy.value && !!current.value && !nameError.value && !!location.value.trim())

/** The template's name, numbered past any folder already there. */
async function suggestName() {
  const base = current.value?.builtIn ? t('holo.untitled') : (current.value?.title ?? t('holo.untitled'))
  for (let i = 1; i < 50; i++) {
    const candidate = i === 1 ? base : `${base} ${i}`
    try {
      const state = await call<string>('design_folder_state', { dir: props.joinPath(location.value, candidate) })
      if (state === 'missing' || state === 'empty') return candidate
    } catch {
      return candidate
    }
  }
  return base
}
async function refreshName() {
  if (nameTouched.value || !location.value) return
  const n = await suggestName()
  if (!nameTouched.value) name.value = n
}
watch([picked, location], () => void refreshName())
watch([name, picked], () => (error.value = ''))

async function chooseLocation() {
  const p = await pickFolder(location.value || undefined)
  if (p) location.value = p
}

async function create() {
  const c = current.value
  if (!canCreate.value || !c) return
  const target: DesignTarget = { name: name.value.trim(), location: location.value.trim(), dir: props.joinPath(location.value.trim(), name.value.trim()), description: description.value.trim() }
  busy.value = true
  error.value = ''
  try {
    const state = await call<string>('design_folder_state', { dir: target.dir })
    if (state !== 'missing' && state !== 'empty') {
      error.value = t('wizard.folderTaken')
      return
    }
    const start: DesignStart = c.builtIn
      ? { kind: 'builtIn', template: c.builtIn, lamp: { lampMm: [...lamp.value.lampMm], distanceMm: lamp.value.distanceMm } }
      : c.mine
        ? { kind: 'mine', name: c.mine.name }
        : { kind: 'community', template: c.community! }
    await props.create(start, target)
  } catch (e) {
    error.value = String(e)
  } finally {
    busy.value = false
  }
}

// ---- Keyboard: arrows move through the grid, Enter creates ----
const cardEls: Record<string, HTMLElement | null> = {}
function onGridKey(e: KeyboardEvent) {
  const list = cards.value
  const at = Math.max(0, list.findIndex((c) => c.key === picked.value))
  const step = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: 3, ArrowUp: -3 }[e.key]
  if (e.key === 'Enter') {
    e.preventDefault()
    void create()
    return
  }
  if (step == null) return
  e.preventDefault()
  const next = list[Math.min(list.length - 1, Math.max(0, at + step))]
  if (!next) return
  picked.value = next.key
  cardEls[next.key]?.focus()
}

onMounted(async () => {
  if (!lamps.value.some((l) => l.id === lampId.value)) lampId.value = 'held'
  void loadMine()
  void loadCommunity()
  location.value = s.designLocation || (await defaultDesignLocation())
})
</script>

<style scoped>
.layout { display: grid; grid-template-columns: 1fr 240px; gap: var(--oc-space-md); min-height: 400px; }
.pick { display: flex; flex-direction: column; gap: var(--oc-space-sm); min-width: 0; }
.cards { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: var(--oc-space-sm); max-height: 420px; overflow-y: auto; align-content: start; padding: 2px; outline: none; }
.card { display: flex; flex-direction: column; align-items: stretch; gap: var(--oc-space-2xs); padding: var(--oc-space-xs); border: 1px solid var(--oc-border-muted); border-radius: var(--oc-radius-control); background: var(--oc-bg-base); color: var(--oc-fg-default); text-align: left; min-width: 0; }
.card:hover { border-color: var(--oc-border-strong); }
.card.on { border-color: var(--oc-accent); background: var(--oc-bg-accent-subtle); }
.card:focus-visible { outline: 2px solid var(--oc-accent); outline-offset: 1px; }
.figure { display: grid; place-items: center; aspect-ratio: 1; border-radius: var(--oc-radius-control); background: var(--oc-bg-surface); overflow: hidden; }
.figure img { width: 100%; height: 100%; object-fit: cover; }
.name { font-weight: 600; }
.ellipsis { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.detail { display: flex; flex-direction: column; gap: var(--oc-space-sm); min-width: 0; }
.preview { display: grid; place-items: center; aspect-ratio: 1; border-radius: var(--oc-radius-control); background: var(--oc-bg-base); overflow: hidden; }
.preview img { width: 100%; height: 100%; object-fit: contain; }
.desc { display: -webkit-box; -webkit-line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; }
.row { display: flex; gap: var(--oc-space-xs); align-items: center; }
.grow { flex: 1; min-width: 0; }
.field { display: flex; flex-direction: column; gap: var(--oc-space-2xs); }
.location-row { display: flex; align-items: center; gap: var(--oc-space-sm); min-width: 0; }
.location-row > :not(.grow) { flex: none; }
.field-error { color: var(--oc-fg-danger); }
.text-input { width: 100%; min-width: 0; height: var(--oc-size-md); padding: 0 var(--oc-space-sm); border: 0; border-radius: var(--oc-radius-control); background: var(--oc-bg-input); color: var(--oc-fg-default); }
.text-input.area { height: auto; padding: var(--oc-space-xs) var(--oc-space-sm); resize: vertical; font: inherit; }
.switch-row { display: flex; align-items: center; gap: var(--oc-space-sm); }
</style>
