<script lang="ts">
// 切换分类或搜索时保留本次搭配，重启后恢复网站推荐。
const choicesByRecipe = new Map<string, Record<number, number>>()
</script>
<script setup lang="ts">
import { computed, reactive } from 'vue'
import type { Item } from '../model'
import { cookingSlots, cookingValue, formatPrice, formatProfit } from '../cooking'

const props = defineProps<{ item: Item; star?: number }>()
const emit = defineEmits<{ change: [] }>()
const selected = computed(() => {
  const key = props.item.key
  if (!choicesByRecipe.has(key)) choicesByRecipe.set(key, reactive<Record<number, number>>({}))
  return choicesByRecipe.get(key)!
})
const slots = computed(() => cookingSlots(props.item.slots ?? [], selected.value))
const estimate = computed(() => cookingValue(slots.value, props.item.stamina, props.star))
const metrics = computed(() => {
  const value = estimate.value
  return [
    { label: '售价', amount: value?.price, hint: `按 ${props.star || 1} 星熟练度估算` },
    { label: '利润', amount: value?.profit, hint: value ? `售价减去食材成本 ${formatPrice(value.cost)}` : '', profit: true },
    { label: '性价比', amount: value?.coinsPerStamina, hint: '售价 ÷ 恢复体力，每点体力花费越少越划算' },
  ]
})
function choose(slot: number, event: Event) {
  selected.value[slot] = (event.target as HTMLSelectElement).selectedIndex
  emit('change')
}
</script>

<template>
  <div class="recipe-slots" @click.stop>
    <div class="estimate" aria-live="polite">
      <div class="energy" title="恢复体力">
        <svg viewBox="0 0 20 20" width="14" height="14" aria-hidden="true"><path fill="currentColor" d="M11 1 3 11h6l-1 8 9-11h-6l2-7z" /></svg>
        <strong>{{ item.stamina ?? '—' }}体力</strong>
      </div>
      <div v-for="m in metrics" :key="m.label" :title="m.hint" :class="{ gain: m.profit, loss: m.profit && (m.amount ?? 0) < 0 }">
        <span>{{ m.label }}</span>
        <strong v-if="m.amount !== undefined" class="coins">{{ m.profit ? formatProfit(m.amount) : formatPrice(m.amount) }}</strong>
        <strong v-else>—</strong>
      </div>
    </div>
    <small v-if="!estimate">{{ slots.length ? '食材或价格待确认' : '配方暂未收录' }}</small>
    <div v-for="slot in slots" :key="slot.slot" class="recipe-slot">
      <div class="rule">
        <span>{{ slot.label }}</span>
        <strong v-if="slot.current?.price !== undefined" class="coins" title="食材单价">{{ formatPrice(slot.current.price) }}</strong>
        <span v-else>未定价</span>
      </div>
      <template v-if="slot.current">
        <select :aria-label="`${item.name} 第${slot.slot}格 ${slot.label}`" :title="slot.current.name"
          :value="slot.index" :disabled="slot.choices.length === 1" @change="choose(slot.slot, $event)">
          <option v-for="(choice, i) in slot.choices" :key="choice.itemId" :value="i"
            :data-price="choice.price === undefined ? undefined : formatPrice(choice.price)">{{ choice.name }}</option>
        </select>
        <div class="source"><b v-if="slot.fixed">固定</b>{{ slot.current.source }}<span v-if="slot.current.candidate && !slot.current.source.includes('待确认')">（地点待确认）</span></div>
      </template>
      <div v-else class="source">可用食材待核实</div>
    </div>
  </div>
</template>

<style scoped>
.recipe-slots { container-type: inline-size; display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 4px; margin-top: 5px; color: var(--ink-2); font-size: 12px; line-height: 1.4; overflow-wrap: anywhere; font-variant-numeric: tabular-nums; }
.estimate, small { grid-column: 1 / -1; }
.estimate { display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: 2px 4px; font-size: 12px; line-height: 22px; }
.estimate > div { display: inline-flex; align-items: center; gap: 2px; white-space: nowrap; }
.estimate strong { color: var(--ink); }
.estimate .energy, .energy strong { color: var(--green-dark); }
.estimate .gain strong { color: var(--blue-ink); }
.estimate .loss strong { color: var(--coral-ink); }
.coins { display: inline-flex; align-items: center; gap: 2px; white-space: nowrap; }
.coins::before { content: ''; width: 1.1em; height: 1.1em; background: url('/brand/coin.webp') center / contain no-repeat; }
.recipe-slot { min-width: 0; padding: 2px 5px; border-radius: 9px; background: color-mix(in srgb, var(--paper-warm) 70%, transparent); }
.rule { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 0 3px; }
.rule strong { color: var(--ink); }
select { display: flex; align-items: center; justify-content: space-between; width: 100%; min-height: 23px; margin: 1px 0; padding: 2px 5px; border: 1px solid var(--line-soft); border-radius: 6px; background: var(--paper-card); color: var(--ink); font: inherit; font-weight: 600; text-overflow: ellipsis; }
select:disabled { opacity: 1; -webkit-text-fill-color: var(--ink); }
@container (max-width: 330px) {
  .estimate { font-size: 11.5px; column-gap: 2px; }
  .estimate .coins, .estimate > div { gap: 1px; }
}
.source b { margin-right: 4px; color: var(--green-dark); }
@supports (appearance: base-select) {
  select, select::picker(select) { appearance: base-select; }
  select:disabled::picker-icon { display: none; }
  select::picker(select) { background: var(--paper-card); border: 1px solid var(--line-strong); border-radius: 9px; max-height: 48vh; }
  option { gap: 4px; padding: 5px; font-size: 12px; }
  option:is(:hover,:checked,:focus) { background: var(--blue-soft); color: var(--blue-ink); }
  option[data-price]::after { content: attr(data-price); margin-left: auto; padding-left: 17px; background: url('/brand/coin.webp') left center / 15px no-repeat; }
}
</style>
