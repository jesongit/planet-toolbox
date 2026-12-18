<script lang="ts">
import { items, type Item } from '../model'
import { indexGifts, type Gift } from '../gifts'
import { atlas } from '../runtime-data.ts'

const seedIcon = import.meta.env.DEV && atlas.icons['50367'] === 'seed-50367' ? '/offline/seed-50367.webp' : atlas.icons['50367']
const findGift = indexGifts(items, seedIcon)
</script>
<script setup lang="ts">
import { ref, shallowRef } from 'vue'
import { giftGuideSource } from '../../offline/lib/neighbor-gift-affinity'
import RecipeSlots from './RecipeSlots.vue'
import ItemIcon from './ItemIcon.vue'

defineProps<{ friend: NonNullable<Item['friend']>; marks: Record<string, number> }>()
const dialog = ref<HTMLDialogElement>()
const selected = shallowRef<Item>()
const gift = ref<Gift>()
const groups = ['like', 'dislike'] as const
function show(value: Gift) {
  gift.value = value
  selected.value = findGift(value)
  dialog.value?.showModal()
}
</script>

<template>
  <div class="friend-info">
    <template v-if="friend.like.length || friend.dislike.length || friend.likeTags.length || friend.dislikeTags.length">
      <template v-for="group in groups" :key="group">
        <strong :class="group">{{ group === 'like' ? '偏爱' : '反感' }}礼物</strong>
        <div class="gifts" :class="group">
          <button v-for="entry in friend[group]" :key="entry.id" aria-haspopup="dialog" @click="show(entry)">
            {{ entry.name }}<b v-if="'affinity' in entry && entry.affinity" :title="giftGuideSource" :aria-label="`好感 +${entry.affinity}`">+{{ entry.affinity }}</b>
          </button>
          <span v-if="!friend[group].length" class="unknown">暂无具名礼物</span>
        </div>
      </template>
      <template v-if="friend.likeTags.length">
        <strong class="like">偏爱词条</strong><span>{{ friend.likeTags.join('、') }}</span>
      </template>
      <template v-if="friend.dislikeTags.length">
        <strong class="dislike">反感词条</strong><span>{{ friend.dislikeTags.join('、') }}</span>
      </template>
    </template>
    <span v-else class="unknown">暂无礼物偏好记录</span>
    <dialog ref="dialog" :aria-label="gift?.name" @close="selected = undefined" @click.self="dialog?.close()">
      <div class="detail">
        <div class="title">
          <ItemIcon v-if="selected" :item="selected" />
          <strong>{{ gift?.name }}</strong>
          <b v-if="gift?.affinity">好感 +{{ gift.affinity }}</b>
          <button aria-label="关闭礼物卡片" @click="dialog?.close()">×</button>
        </div>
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
.friend-info { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 5px 7px; margin: 0 9px 9px; font-size: 12px; line-height: 1.5; overflow-wrap: anywhere; }
.friend-info > strong { padding-top: 2px; }
.like, b { color: var(--green-dark); --tint: var(--green-soft); }
.dislike { color: var(--coral-ink); --tint: var(--coral-soft); }
.gifts { display: flex; flex-wrap: wrap; gap: 4px; align-items: center; }
.gifts button { background: var(--tint); min-height: 24px; font-size: 12px; padding: 2px 8px; }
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
