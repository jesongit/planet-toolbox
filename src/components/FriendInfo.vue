<script lang="ts">
import { items, type Item } from '../model'
import { groupGifts, indexGifts, recommendGifts, type Recommendation } from '../gifts'
import tags from '../../offline/data/gift-tags.json'
import seedIcon from '../../offline/seed-50367.webp'

const findGift = indexGifts(items, seedIcon)
</script>
<script setup lang="ts">
import { computed, ref, shallowRef } from 'vue'
import { giftGuideSource } from '../../offline/lib/neighbor-gift-affinity'
import RecipeSlots from './RecipeSlots.vue'
import ItemIcon from './ItemIcon.vue'

const props = defineProps<{ friend: NonNullable<Item['friend']>; marks: Record<string, number> }>()
const dialog = ref<HTMLDialogElement>()
const selected = shallowRef<Item>()
const gift = ref<Recommendation>()
const expanded = ref(new Set<string>())
const recommendations = computed(() => recommendGifts(props.friend, items, tags, findGift))
const groups = computed(() => groupGifts(recommendations.value, findGift))
const preview = 3
function toggle(kind: string) {
  if (expanded.value.has(kind)) expanded.value.delete(kind)
  else expanded.value.add(kind)
}
function show(value: Recommendation) {
  gift.value = value
  selected.value = findGift(value)
  dialog.value?.showModal()
}
</script>

<template>
  <div class="friend-info">
    <template v-if="recommendations.length">
      <strong class="heading">推荐送礼</strong>
      <div v-for="group in groups" :key="group.kind" class="gift-group" :class="group.kind" role="group" :aria-label="group.label">
        <strong class="category">{{ group.label }}<small>{{ group.entries.length }}</small></strong>
        <div class="gifts">
          <button v-for="entry in expanded.has(group.kind) ? group.entries : group.entries.slice(0, preview)"
            :key="entry.id" aria-haspopup="dialog" @click="show(entry)"
            :title="entry.matched ? `按词条估算 · ${entry.matched.join('、')}` : entry.affinity ? `偏爱礼物 · ${giftGuideSource}` : '偏爱礼物'">
            <span v-if="!entry.matched" class="heart" aria-label="偏爱">♥</span>{{ entry.name }}<b v-if="entry.affinity" :class="{ favorite: !entry.matched }" :aria-label="`好感 +${entry.affinity}`">+{{ entry.affinity }}</b>
          </button>
          <button v-if="group.entries.length > preview" class="more" :aria-expanded="expanded.has(group.kind)"
            :aria-label="`${expanded.has(group.kind) ? '收起' : '展开'}${group.label}`" @click="toggle(group.kind)">
            {{ expanded.has(group.kind) ? '收起' : `另 ${group.entries.length - preview} 件` }}
          </button>
        </div>
      </div>
    </template>
    <span v-else class="unknown">暂无推荐礼物</span>
    <dialog ref="dialog" :aria-label="gift?.name" @close="selected = undefined" @click.self="dialog?.close()">
      <div class="detail">
        <div class="title">
          <ItemIcon v-if="selected" :item="selected" />
          <strong>{{ gift?.name }}</strong>
          <b v-if="gift?.affinity" :class="{ favorite: !gift.matched }">{{ gift.matched ? '预计好感' : '好感' }} +{{ gift.affinity }}</b>
          <button aria-label="关闭礼物卡片" @click="dialog?.close()">×</button>
        </div>
        <p v-if="gift?.matched">命中词条　{{ gift.matched.join('、') }}</p>
        <template v-if="selected">
          <p v-for="line in selected.kind === 'cooking' ? selected.info.slice(0, 1) : selected.info" :key="line">{{ line }}</p>
          <RecipeSlots v-if="selected.kind === 'cooking'" :item="selected" :star="marks[selected.key]" />
        </template>
        <p v-else>暂无详细资料</p>
      </div>
    </dialog>
  </div>
</template>

<style scoped>
.friend-info { margin: 0 9px 9px; font-size: 12px; line-height: 1.5; overflow-wrap: anywhere; }
.heading { display: block; margin-bottom: 5px; }
.gift-group { display: grid; grid-template-columns: 54px minmax(0, 1fr); gap: 6px; align-items: start; color: var(--ink-2); --tint: var(--paper-warm); }
.gift-group + .gift-group { margin-top: 7px; }
.other { color: var(--green-dark); --tint: var(--green-soft); }
.flowers { color: var(--coral-ink); --tint: var(--coral-soft); }
.cooking { color: #086168; --tint: #c7f0f2; }
[data-theme="night"] .cooking { color: #90edf1; --tint: #124750; }
.appearance { color: var(--purple-ink); --tint: var(--purple-soft); }
.furniture { color: var(--blue-ink); --tint: var(--blue-soft); }
.category { display: flex; gap: 3px; align-items: center; justify-content: center; min-height: 26px; white-space: nowrap; }
.category small { font-size: 10px; font-variant-numeric: tabular-nums; }
.gifts { display: flex; flex-wrap: wrap; gap: 4px; align-items: center; }
.gifts button { color: inherit; background: var(--tint); min-height: 26px; font-size: 12px; padding: 2px 7px; max-width: 100%; }
.gifts .more { background: transparent; border: 1px dashed var(--line-strong); font-weight: 500; }
.gifts button:hover { box-shadow: inset 0 0 0 1px currentColor; }
.heart { margin-right: 3px; color: var(--coral-ink); }
b { margin-left: 4px; white-space: nowrap; color: var(--green-dark); }
b.favorite { color: var(--coral-ink); }
.unknown { color: var(--ink-2); grid-column: 1 / -1; }
dialog { color: var(--ink); background: var(--paper-card); border: 1px solid var(--line-strong); border-radius: 16px; width: min(400px, 90%); max-height: 88%; padding: 0; }
dialog::backdrop { background: #16253570; }
.detail { padding: 12px; font-size: 13px; }
.title { display: flex; gap: 7px; align-items: center; font-size: 15px; }
.title b { font-size: 12px; }
.title button { margin-left: auto; font-size: 18px; flex: none; }
p { margin-top: 7px; }
</style>
