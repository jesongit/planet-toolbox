<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { filterInventory, type InventoryRow } from '../enhanced-inventory'

const props = defineProps<{ rows:InventoryRow[]; busy:boolean; message:string }>()
const emit = defineEmits<{ close:[]; refresh:[] }>()
const dialog = ref<HTMLDialogElement>()
const query = ref(''), byCount = ref(false)
const matches = computed(() => filterInventory(props.rows, query.value, byCount.value))
onMounted(() => dialog.value?.showModal())
</script>

<template>
  <dialog ref="dialog" aria-labelledby="inventory-title" @cancel.prevent="emit('close')">
    <header>
      <strong id="inventory-title">普通背包</strong>
      <button class="soft" :disabled="busy" @click="emit('refresh')">刷新</button>
      <button class="soft" @click="emit('close')">关闭</button>
    </header>
    <div class="filters">
      <input v-model="query" autofocus type="search" placeholder="搜索名称或编号" aria-label="搜索名称或编号" />
      <button class="soft" :aria-pressed="byCount" @click="byCount = !byCount">数量优先</button>
    </div>
    <p v-if="message" role="status">{{ message }}</p>
    <template v-else>
      <small role="status">{{ query.trim() ? '匹配 ' + matches.length + ' / ' : '共 ' }}{{ rows.length }} 种物品 · 仅本机查看</small>
      <div class="list" tabindex="0">
        <p v-if="!matches.length">没有匹配的物品</p>
        <div v-for="row of matches" :key="row.id" class="row">
          <span>{{ row.name || '未知物品' }} <small>#{{ row.id }}</small></span>
          <b>× {{ row.count }}</b>
        </div>
      </div>
    </template>
  </dialog>
</template>

<style scoped>
dialog { width:min(420px,92%); height:min(580px,90%); padding:12px 14px; color:var(--ink); font-size:13px; background:var(--paper-card); border:1px solid var(--line-strong); border-radius:16px; overflow-wrap:anywhere }
dialog[open] { display:flex; flex-direction:column; gap:9px }
dialog::backdrop { background:#17203370 }
header,.filters,.row { display:flex; align-items:center; gap:6px }
strong { flex:1; font-size:16px }
input { flex:1; min-width:0; min-height:32px; border:1px solid var(--line-strong); border-radius:9px; background:var(--paper-card); color:inherit; padding:4px 9px }
button[aria-pressed=true] { color:var(--blue-ink); background:var(--blue-soft); box-shadow:inset 0 0 0 1px var(--blue-book) }
.list { overflow:auto; font-variant-numeric:tabular-nums; border-top:1px solid var(--line-strong); user-select:text }
.row { justify-content:space-between; padding:8px 3px; border-bottom:1px solid var(--line-soft); line-height:1.45 }
small { color:var(--ink-2); font-size:12px; white-space:nowrap }
b { color:var(--green-dark); white-space:nowrap }
p { text-align:center; color:var(--ink-2); line-height:1.6 }
</style>
