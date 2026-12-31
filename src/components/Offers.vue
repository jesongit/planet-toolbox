<script setup lang="ts">
import { computed, ref } from 'vue'
import type { Item } from '../model'
import { canVisit, type OfferContact } from '../offer-contact.ts'
const props = defineProps<{ item: Item; label?: string; busy?: boolean }>()
defineEmits<{ copy: [contact: OfferContact] }>()
const selected = ref('')
const offers = computed(() => props.item.offers ?? [])
const current = computed(() => Math.max(0, offers.value.findIndex(offer => offer.key === selected.value)))
const offer = computed(() => offers.value[current.value])
const nameParts = computed(() => {
  const chars = Array.from(props.item.name)
  return chars.length > 4 ? [chars.slice(0, -2).join(''), chars.slice(-2).join('')] : null
})
function nextOffer() {
  selected.value = offers.value[(current.value + 1) % offers.value.length].key
}
</script>
<template>
  <div v-if="offer" class="offers offer">
    <div class="quote">
      <strong :title="item.name" :class="{ split: nameParts }">
        <template v-if="nameParts">
          <span class="name-start">{{ nameParts[0] }}</span><span>{{ nameParts[1] }}</span>
        </template>
        <template v-else>{{ item.name }}</template>
      </strong>
      <span v-if="label" class="channel">{{ label }}</span>
      <b :title="offer.section === 'shop' ? `参考价 ${offer.quotePrice ?? '—'}` : offer.info[0]"
        :aria-label="offer.quotePrice ? `${offer.quotePrice} 碎钱` : '暂无价格'">
        <img v-if="offer.quotePrice" src="/brand/coin.webp" alt="" /><span>{{ offer.quotePrice ?? '—' }}</span>
      </b>
    </div>
    <div class="identity">
      <button :disabled="!!busy || !offer.copy" :aria-label="`星空码 ${offer.copy || '暂无'}${offer.copy && canVisit(offer.copy) ? '，复制并拜访' : ''}`"
        :title="offer.copy ? `点击复制星空码 ${offer.copy}${canVisit(offer.copy) ? ' 并拜访' : ''}` : '暂无星空码'"
        @click="offer.copy && $emit('copy', { label: '星空码', value: offer.copy })">{{ offer.copy || (offer.extra ? '—' : '仅缓存') }}</button>
      <button :disabled="!!busy || !offer.uid" :aria-label="`UID ${offer.uid || '暂无'}`" :title="offer.uid ? `点击复制 UID ${offer.uid}` : '暂无 UID'"
        @click="offer.uid && $emit('copy', { label: 'UID', value: offer.uid })">{{ offer.uid || '—' }}</button>
    </div>
    <button class="next" aria-label="换一条" title="下一条报价" :disabled="offers.length < 2" @click="nextOffer">
      <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M3 10a9 9 0 0 1 15-5l3 3m0-5v5h-5M21 14a9 9 0 0 1-15 5l-3-3m0 5v-5h5" />
      </svg>
    </button>
  </div>
</template>
<style scoped>
.offer, .identity, b { display: flex; align-items: center; white-space: nowrap; gap: 3px; }
.offer { flex: 1; min-width: 0; font-variant-numeric: tabular-nums; }
.quote { display: contents; }
.name-start, b span, .identity button { overflow: hidden; text-overflow: ellipsis; }
strong { max-width: 42%; font-size: 13px; }
strong.split { display: flex; min-width: 4em; }
.channel { flex: none; color: var(--green-dark); background: var(--green-soft); padding: 2px 3px; border-radius: 5px; font-size: 11px; }
b { flex: none; max-width: 35%; color: var(--green-dark); gap: 1px; font-size: 12px; }
img { flex: none; width: 15px; height: 15px; object-fit: contain; }
b, .identity button { font-family: 'Segoe UI', var(--font-sans); font-weight: 600; }
.identity { margin-left: auto; min-width: 63px; }
.identity button { min-width: 30px; border-radius: 6px; background: var(--blue-soft); color: var(--blue-ink); padding: 0 2px; min-height: 25px; font-size: 11px; }
.identity button + button { background: var(--paper-warm); color: var(--ink-2); }
.identity button:hover:enabled { box-shadow: inset 0 0 0 1px currentColor; }
.next { flex: none; display: grid; place-items: center; width: 22px; padding: 0; color: var(--blue-ink); }
.next:disabled { display: none; }
@container (min-width: 385px) {
  .offer, .identity { gap: 5px; }
  strong { font-size: 14px; }
  .channel, .identity button { font-size: 12px; padding-inline: 5px; }
  b { font-size: 13px; gap: 2px; }
}
</style>
