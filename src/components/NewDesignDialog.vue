<template>
  <UiDialog wide :title="t('wizard.title')" @close="busy || $emit('close')">
    <div class="layout">
      <div class="pick">
        <UiSelect :model-value="lampId" :label="t('wizard.lamp')" :options="lampOptions" @update:model-value="setLamp" />
        <div class="cards" role="listbox" :aria-label="t('wizard.templates')" tabindex="0" @keydown="onGridKey">
          <section v-for="g in groups" :key="g.key" class="group" role="group" :aria-label="g.title">
            <div class="small muted">{{ g.title }}</div>
            <div class="grid">
              <button
                v-for="c in g.cards"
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
            <template v-if="g.key === 'library'">
              <div v-if="community.state === 'loading'" class="small muted">{{ t('wizard.communityLoading') }}</div>
              <div v-else-if="community.state === 'offline'" class="small muted">{{ t('wizard.communityOffline') }}</div>
              <div v-else-if="community.state === 'failed'" class="small muted row">
                <span>{{ t('wizard.communityFailed') }}</span>
                <a role="button" tabindex="0" @click="loadCommunity" @keydown.enter="loadCommunity">{{ t('wizard.retry') }}</a>
              </div>
            </template>
          </section>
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
        <div v-if="current?.newer" class="small muted">{{ t('wizard.newer') }}</div>
        <div v-if="current?.local" class="row">
          <a role="button" tabindex="0" class="small" @click="removing = current.local.name" @keydown.enter="removing = current.local.name">{{ t('wizard.deleteTemplateShort') }}</a>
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
      <p>{{ t('wizard.deleteTemplateBody', { name: removingTitle }) }}</p>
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
import { mdiCircleOutline, mdiEarth, mdiShapeOutline } from '@mdi/js'
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { call, defaultDesignLocation, openInBrowser, pickFolder } from '../api'
import { communityThumb, fetchCommunity, profileOf, TEMPLATES_REPOSITORY_URL, type CommunityTemplate } from '../holo/community'
import { lampsNear, namedLamps, SUITS_LAMP, type Lamp } from '../holo/lampMatch'
import { lampPictures } from '../holo/lampPictures'
import type { LocalTemplate } from '../holo/templates'
import { t } from '../i18n'
import { useStudio } from '../stores/studio'
import UiAdvanced from './UiAdvanced.vue'
import UiButton from './UiButton.vue'
import UiDialog from './UiDialog.vue'
import UiIcon from './UiIcon.vue'
import UiSelect from './UiSelect.vue'
import UiSwitch from './UiSwitch.vue'

/** Where a new design starts from. Every template keeps its own lamp; only the blank start takes the chosen one. */
export type DesignStart =
  | { kind: 'blank'; lamp: Lamp }
  /** A template on this machine, by its folder. */
  | { kind: 'local'; name: string }
  /** One from the library, downloaded first unless already here. */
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

// ---- The lamp: a filter over the templates, and the lamp a blank design starts with ----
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

// ---- The templates: those on this machine, then those in the library not yet here ----
const local = ref<LocalTemplate[]>([])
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
  /** On this machine, by its folder. */
  local?: LocalTemplate
  /** From the library: where it came from, for one already here. */
  community?: CommunityTemplate
  /** A newer version of one already here, used in its place. */
  newer?: CommunityTemplate
}
const suits = (c: Card) => !c.lamp || lampsNear(c.lamp, lamp.value, SUITS_LAMP)
const latest = computed(() => new Map(community.templates.map((c) => [c.id, c])))
const localCards = computed<Card[]>(() => [
  { key: 'blank', title: t('template.empty'), tag: t('wizard.blankTag'), icon: mdiCircleOutline },
  ...local.value.map((u): Card => {
    const l = u.lampMm ? { lampMm: u.lampMm, distanceMm: u.distanceMm ?? 350 } : undefined
    const base = { key: `local:${u.name}`, description: u.description, lamp: l, local: u }
    if (!u.source) return { ...base, title: u.name, tag: t('wizard.savedHere'), icon: mdiShapeOutline }
    const now = latest.value.get(u.source.id)
    return { ...base, title: u.source.name, tag: t('wizard.fromLibrary'), icon: mdiEarth, thumb: u.source.thumb, community: u.source, newer: now && now.version > u.source.version ? now : undefined }
  }),
])
const libraryCards = computed<Card[]>(() => {
  const here = new Set(local.value.flatMap((u) => (u.source ? [u.source.id] : [])))
  return community.templates
    .filter((c) => !here.has(c.id))
    .map((c) => ({
      key: `library:${c.id}`,
      title: c.name,
      tag: c.author.name || c.author.login,
      icon: mdiEarth,
      description: c.description,
      thumb: c.thumb,
      lamp: { lampMm: c.lampMm, distanceMm: c.distanceMm },
      community: c,
    }))
})
const allCards = computed(() => [...localCards.value, ...libraryCards.value])
const shown = (list: Card[]) => (showAll.value ? list : list.filter(suits))
const groups = computed(() => [
  { key: 'local', title: t('wizard.local'), cards: shown(localCards.value) },
  { key: 'library', title: t('wizard.library'), cards: shown(libraryCards.value) },
].filter((g) => g.cards.length || (g.key === 'library' && community.state !== 'ready')))
/** In the order shown, for the arrow keys. */
const cards = computed(() => groups.value.flatMap((g) => g.cards))
const hiddenCount = computed(() => allCards.value.length - cards.value.length)
const lampOptions = computed(() =>
  lamps.value.map((l) => {
    const n = allCards.value.filter((c) => c.lamp && lampsNear(c.lamp, l, SUITS_LAMP)).length
    return { value: l.id, label: n ? `${lampLabel(l)}（${n}）` : lampLabel(l) }
  }),
)

const picked = ref('blank')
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

async function loadLocal() {
  try {
    local.value = await call('design_templates')
  } catch {
    local.value = []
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
const removingTitle = computed(() => {
  const u = local.value.find((x) => x.name === removing.value)
  return u?.source?.name ?? removing.value
})
async function removeTemplate() {
  const n = removing.value
  removing.value = ''
  try {
    await call('design_template_delete', { name: n })
  } catch (e) {
    error.value = String(e)
  }
  await loadLocal()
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
  const base = current.value?.key === 'blank' ? t('holo.untitled') : (current.value?.title ?? t('holo.untitled'))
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
    const start: DesignStart = c.key === 'blank'
      ? { kind: 'blank', lamp: { lampMm: [...lamp.value.lampMm], distanceMm: lamp.value.distanceMm } }
      : c.newer
        ? { kind: 'community', template: c.newer }
        : c.local
          ? { kind: 'local', name: c.local.name }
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
  void loadLocal()
  void loadCommunity()
  location.value = s.designLocation || (await defaultDesignLocation())
})
</script>

<style scoped>
.layout { display: grid; grid-template-columns: 1fr 240px; gap: var(--oc-space-md); min-height: 400px; }
.pick { display: flex; flex-direction: column; gap: var(--oc-space-sm); min-width: 0; }
.cards { display: flex; flex-direction: column; gap: var(--oc-space-md); max-height: 420px; overflow-y: auto; padding: 2px; outline: none; }
.group { display: flex; flex-direction: column; gap: var(--oc-space-xs); }
.grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: var(--oc-space-sm); }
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
