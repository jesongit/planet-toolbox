<script setup lang="ts">
import { computed, ref } from 'vue'
import { ratingBadge, type Item } from '../catalog-core'
import { qualityName } from '../data/quality'
import maxIcon from '../assets/rating/max.svg'
import perfectIcon from '../assets/rating/perfect.svg'

const props = defineProps<{ item: Item; value?: number }>()
const emit = defineEmits<{ badge: [value: number] }>()
const failed = ref('')
const quality = computed(() => qualityName(props.item.qualityRank))
const badge = computed(() => ratingBadge(props.item, props.value))
</script>

<template>
  <div class="item-icon-wrap">
    <span class="item-icon" :data-quality="quality ? item.qualityRank : undefined"
      :role="quality ? 'img' : undefined" :aria-hidden="quality ? undefined : true"
      :aria-label="quality ? `${item.name}，${quality}品质` : undefined">
      <img v-if="item.icon && failed !== item.icon" :src="item.icon" alt="" draggable="false" loading="lazy" @error="failed = item.icon" />
      <svg v-else-if="item.targets" viewBox="0 0 24 24" width="25" height="25" fill="none" stroke="var(--gold)" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
        <path d="M6 3h12v5c0 5-2.5 8-6 8s-6-3-6-8z" fill="var(--yellow-soft)" />
        <path d="M6 5H2q0 7 5 7M18 5h4q0 7-5 7m-5 4v5m-4 0h8" />
        <path d="m12 6 1 2 2 .3-1.5 1.5.3 2.2-1.8-1-1.8 1 .3-2.2L9 8.3l2-.3z" stroke="none" fill="var(--gold)" />
      </svg>
      <template v-else>{{ item.name.slice(0, 1) }}</template>
    </span>
    <button v-if="badge" type="button" class="rating-badge" :class="{ unlocked: value === 4 }"
      :aria-label="`${item.name} ${value === 4 ? '清除标记' : '解锁'} ${badge.label}`"
      :title="value === 4 ? '点击清除该项标记' : `点击解锁 ${badge.label}`"
      @keydown.enter="$event.repeat && $event.preventDefault()" @click.stop="emit('badge', badge.next)">
      <img :src="badge.label === 'MAX' ? maxIcon : perfectIcon" alt="" draggable="false" />
    </button>
  </div>
</template>

<style scoped>
.item-icon-wrap { position: relative; width: 42px; height: 42px; flex: none; display: grid; place-items: start center; }
.item-icon[data-quality] {
  padding: 1px;
  box-shadow: inset 0 0 0 2px var(--quality-edge);
  background: linear-gradient(145deg, color-mix(in srgb, var(--quality-edge) 32%, var(--paper-card)), var(--paper-card));
}
[data-quality="0"] { --quality-edge: #b2bdcb; }
[data-quality="1"] { --quality-edge: #629ee6; }
[data-quality="2"] { --quality-edge: #ae83e5; }
[data-quality="3"] { --quality-edge: #ecb335; }
.item-icon[data-quality="4"] {
  box-shadow: none; border: 2px solid transparent; padding: 0;
  background: linear-gradient(135deg, #ffcedb, #fff0c9, #c2f3ea, #ddd2ff) padding-box,
    linear-gradient(135deg, #ef6392, #e4b54e, #40c1b1, #9963f3) border-box;
}
.rating-badge { position: absolute; z-index: 1; left: 50%; bottom: 0; transform: translateX(-50%); width: 40px; height: 16px; min-height: 16px; padding: 0; border-radius: 5px; background: transparent; box-shadow: none; }
.rating-badge img { width: 100%; height: 100%; object-fit: contain; filter: grayscale(1); opacity: .34; }
.rating-badge.unlocked img { filter: none; opacity: 1; }
.rating-badge:active:enabled { transform: translateX(-50%); }
</style>
