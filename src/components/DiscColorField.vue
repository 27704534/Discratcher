<template>
  <!-- The recordable side's colour, optional: unset until picked, and it can be unset again. -->
  <div class="disc-color">
    <span class="small muted grow">{{ t('share.color') }}</span>
    <span v-if="!modelValue" class="small muted">{{ t('share.colorNone') }}</span>
    <UiButton v-else variant="ghost" @click="$emit('update:modelValue', '')">{{ t('share.colorClear') }}</UiButton>
    <UiColorPicker
      :model-value="modelValue || UNSET_START"
      :label="t('share.color')"
      class="swatch disc-thumb"
      :style="{ '--dye': modelValue || 'transparent' }"
      @update:model-value="(v) => $emit('update:modelValue', v.toLowerCase())"
    />
  </div>
  <p class="small muted">{{ t('share.colorHint') }}</p>
</template>

<script setup lang="ts">
import { t } from '../i18n'
import UiButton from './UiButton.vue'
import UiColorPicker from './UiColorPicker.vue'

defineProps<{ modelValue: string }>()
defineEmits<{ 'update:modelValue': [string] }>()

/** Where the picker opens before a colour is given: a recordable disc's usual violet grey. */
const UNSET_START = '#8a87a8'
</script>

<style scoped>
.disc-color { display: flex; align-items: center; gap: var(--oc-space-sm); }
.grow { flex: 1; }
/* The picker's own button, drawn as the disc; the selector outweighs that button's reset. */
.disc-color .swatch { flex: none; width: var(--oc-size-md); height: var(--oc-size-md); border-radius: 50%; }
p { margin: 0; line-height: 1.5; }
</style>
