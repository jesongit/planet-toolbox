<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import type { Item } from '../model'
import starIcon from '../assets/rating/star.svg'
import chefHatIcon from '../assets/rating/chef-hat.svg'

const props = defineProps<{ item: Item; value: number }>()
const emit = defineEmits<{ mark: [value: number] }>()
const creature = computed(() => props.item.kind === 'creatures')
const radiant = computed(() => creature.value && props.value === 4)
const dialog = ref<HTMLDialogElement>()
const pending = ref(0)
function cancel() {
  pending.value = 0
  dialog.value?.close()
}
watch([() => props.item.key, () => props.value, creature], cancel, { flush: 'sync' })
function choose(n: number) {
  if (!radiant.value) return emit('mark', props.value === n ? 0 : n)
  pending.value = n
  nextTick(() => dialog.value?.showModal())
}
function downgrade() {
  if (!radiant.value || !pending.value || !dialog.value?.open) return
  const n = pending.value
  cancel()
  emit('mark', n)
}
</script>

<template>
  <div v-if="item.max > 1" class="stars" :class="{ radiant }" role="group"
    :aria-label="`${item.name}，${radiant ? '已焕彩' : `当前 ${value} 星`}`">
    <button v-for="n in Math.min(3, item.max)" :key="n" :class="{ lit: n <= value }"
      :aria-pressed="radiant ? undefined : value === n" :aria-haspopup="radiant ? 'dialog' : undefined"
      :aria-label="radiant ? `${item.name} 已焕彩，改为普通 ${n} 星` : `${item.name} ${n} 星`"
      :title="radiant ? `已焕彩，改为普通 ${n} 星…` : value === n ? '取消标记' : `${n} 星`" @click="choose(n)">
      <img :src="creature ? starIcon : chefHatIcon" alt="" draggable="false" />
    </button>
  </div>
  <button v-else-if="item.max === 1" class="switch-mark" :class="{ recorded: value }" :aria-pressed="!!value"
    :aria-label="`${item.name} ${value ? '取消标记' : '标记'}`" :title="value ? '取消标记' : '标记已收集'" @click="emit('mark', value ? 0 : 1)">
    <svg viewBox="0 0 24 24" width="18" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 6 9 17l-5-5" /></svg>
  </button>
  <dialog v-if="radiant && pending" ref="dialog" :aria-label="`确认将${item.name}改为普通 ${pending} 星？`"
    @cancel.prevent="cancel" @click.self="cancel">
    <div>
      <strong>将「{{ item.name }}」改为普通 {{ pending }} 星？</strong>
      <p>确认后会移除焕彩标记。</p>
      <footer>
        <button class="soft" autofocus @click="cancel">取消</button>
        <button class="danger" @click="downgrade">确认改为 {{ pending }} 星</button>
      </footer>
    </div>
  </dialog>
</template>

<style scoped>
.radiant button:nth-child(1) svg { color: #ee5483; }
.radiant button:nth-child(2) svg { color: #9969e6; }
.radiant button:nth-child(3) svg { color: #0cabb2; }
.radiant svg { stroke: color-mix(in srgb, currentColor 75%, var(--ink)); stroke-width: 1.2; }
dialog { padding: 0; width: min(300px, 90%); max-height: 90%; color: var(--ink); background: var(--paper-card); border: 1px solid var(--line-strong); border-radius: 16px; }
dialog > div { padding: 14px; overflow-wrap: anywhere; }
dialog::backdrop { background: #16253570; }
p { color: var(--ink-2); margin: 6px 0 12px; }
footer { display: flex; justify-content: flex-end; gap: 8px; flex-wrap: wrap; }
</style>
