<script lang="ts">
import { items, type Item } from '../model'
import { indexGifts, recommendGifts, type Recommendation } from '../gifts'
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
const expanded = ref(false)
const recommendations = computed(() => recommendGifts(props.friend, items, tags, findGift))
const preview = 8
const shown = computed(() => expanded.value ? recommendations.value : recommendations.value.slice(0, preview))
function show(value: Recommendation) {
  gift.value = value
  selected.value = findGift(value)
  dialog.value?.showModal()
}
</script>

<template>
  <div class="friend-info">
    <template v-if="recommendations.length">
      <div class="heading">
        <strong>推荐送礼</strong>
        <button v-if="recommendations.length > preview" :aria-expanded="expanded" @click="expanded = !expanded">
          {{ expanded ? '收起' : `查看全部 ${recommendations.length} 件` }}
        </button>
      </div>
      <div class="gifts">
        <button v-for="entry in shown" :key="entry.id" aria-haspopup="dialog" @click="show(entry)"
          :class="{ favorite: !entry.matched }"
          :title="entry.matched ? `按词条估算 · ${entry.matched.join('、')}` : entry.affinity ? `偏爱礼物 · ${giftGuideSource}` : '偏爱礼物'">
          {{ entry.name }}<b v-if="entry.affinity" :aria-label="`好感 +${entry.affinity}`">+{{ entry.affinity }}</b>
        </button>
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
.heading { display: flex; align-items: center; justify-content: space-between; margin-bottom: 5px; }
.heading button { color: var(--blue-book); font-size: 12px; padding: 3px 5px; }
.gifts { display: flex; flex-wrap: wrap; gap: 4px; align-items: center; }
.gifts button { color: var(--green-dark); background: var(--green-soft); min-height: 26px; font-size: 12px; padding: 2px 8px; max-width: 100%; }
.title b { color: var(--green-dark); }
.gifts button.favorite { background: var(--coral-soft); }
.gifts button.favorite, .title b.favorite { color: var(--coral-ink); }
.gifts button:hover { box-shadow: inset 0 0 0 1px currentColor; }
b { margin-left: 4px; white-space: nowrap; }
.unknown { color: var(--ink-2); grid-column: 1 / -1; }
dialog { color: var(--ink); background: var(--paper-card); border: 1px solid var(--line-strong); border-radius: 16px; width: min(400px, 90%); max-height: 88%; padding: 0; }
dialog::backdrop { background: #16253570; }
.detail { padding: 12px; font-size: 13px; }
.title { display: flex; gap: 7px; align-items: center; font-size: 15px; }
.title b { font-size: 12px; }
.title button { margin-left: auto; font-size: 18px; flex: none; }
p { margin-top: 7px; }
</style>
