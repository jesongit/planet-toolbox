<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { routes, hybridSpecies as species } from '../model'
import { journalTrace } from '../journal-actions'
import { flowerRecipeNote } from '../../offline/lib/flower-recipes.ts'

const props = defineProps<{ initialSpecies: string }>()
const emit = defineEmits<{ notify: [text: string] }>()
const selected = ref(props.initialSpecies)
const list = ref<HTMLElement>()
const visible = computed(() => routes.filter(route => !selected.value || selected.value === route.species))
const trace = journalTrace()
onMounted(() => {
  if (selected.value) trace('hybrids_search')
  trace(visible.value.length ? 'hybrids_open' : 'hybrids_empty')
  if (selected.value) emit('notify', `${selected.value}杂交路线 · ${visible.value.length ? '已打开' : '暂无完整路线'}`)
})
watch(selected, () => {
  list.value?.scrollTo(0, 0)
  trace(selected.value ? 'hybrids_filter' : 'hybrids_all')
})
</script>

<template>
  <div class="tools">
    <span>{{ selected ? 1 : species.length }} 种花卉 · {{ visible.length }} 条杂交路线</span>
    <select v-model="selected" aria-label="按花种筛选杂交路线" :class="{ active: selected }">
      <option value="">全部花种</option>
      <option v-for="name in species" :key="name">{{ name }}</option>
    </select>
  </div>
  <section ref="list" class="routes" aria-label="杂交路线">
    <p v-if="!visible.length" role="status">当前资料没有完整的杂交路线。</p>
    <article v-for="route in visible" :key="route.goal">
      <h2><img v-if="route.result.icon" :src="route.result.icon" alt="" loading="lazy" />{{ route.result.name }}</h2>
      <small v-if="route.species === '矮牵牛'">{{ flowerRecipeNote(route.species) }}</small>
      <div class="viewport">
        <div class="tree" :style="{ '--columns': route.columns, '--levels': route.levels }" role="img" :aria-label="route.label">
          <span class="join" v-for="(join, i) in route.joins" :key="'j'+i"
            :style="{ '--column': join.left, '--span': join.right - join.left, '--row': route.levels - join.depth }"><i /></span>
          <span class="flower" v-for="(node, i) in route.nodes" :key="i" :title="node.name"
            :class="{ goal: !node.depth }" :style="{ '--column': node.column, '--row': route.levels - node.depth }">
            <img v-if="node.icon" :src="node.icon" alt="" loading="lazy" />
            {{ node.color }}
          </span>
        </div>
      </div>
    </article>
  </section>
</template>

<style scoped>
.browse .routes { flex: 1 1 0; min-height: 0; overflow: auto; padding-right: 3px; display: grid; gap: 8px; align-content: start; grid-template-columns: repeat(auto-fill, minmax(min(100%, 282px), 1fr)); }
article { margin: 0; padding: 7px 9px 10px; min-width: 0; }
h2 { display: flex; align-items: center; gap: 6px; margin: 0 0 6px; font-size: 14px; }
img { width: 27px; height: 27px; object-fit: contain; }
.viewport { container-type: inline-size; overflow-x: auto; }
.tree { --slot: clamp(32px, calc(100cqi / var(--columns)), 52px); --node: 48px; --row-height: 68px; --branch: color-mix(in srgb, var(--green-dark) 67%, var(--line-strong)); position: relative; margin: auto; width: calc(var(--columns) * var(--slot)); height: calc(var(--levels) * var(--row-height) + var(--node)); }
.join, .flower { position: absolute; left: calc(var(--column) * var(--slot)); top: calc(var(--row) * var(--row-height)); }
.join { margin-top: var(--node); width: calc(var(--span) * var(--slot)); height: 9px; border: 1px solid var(--branch); border-top: none; border-radius: 0 0 5px 5px; }
.join i { position: absolute; left: 50%; top: 100%; width: 1px; height: 9px; background: var(--branch); }
.join i::after { content: ''; position: absolute; left: -2px; bottom: 0; width: 4px; height: 4px; transform: rotate(45deg); border-right: 1px solid var(--branch); border-bottom: 1px solid var(--branch); }
.flower { display: grid; justify-items: center; align-content: center; height: var(--node); width: calc(var(--slot) - 2px); transform: translateX(-50%); font-size: 12px; font-weight: 700; line-height: 16px; border-radius: 10px; }
.goal { background: var(--green-soft); color: var(--green-dark); }
</style>
