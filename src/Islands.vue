<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { mappedIslands, islands, unknownZone, zones } from './islands.ts'

const props = defineProps<{ explore: boolean; resultId?: string; showSeeds?: boolean }>()
const images = import.meta.glob<string>('../offline/islands/*.webp', { eager: true, query: '?url', import: 'default' })
const image = (hash: string) => images[`../offline/islands/${hash}.webp`]
const panel = ref<HTMLElement>()
const area = ref('')
const kind = ref('')
const selected = ref(0)
const details = ref<HTMLElement>()
async function showIsland(id: number) {
  selected.value = id
  await nextTick()
  if (details.value instanceof HTMLDialogElement) {
    details.value.showModal()
    details.value.scrollTop = 0
  }
}
// 沿用原星位，密集区把名称放在图标上方或两侧，避免小窗内互相遮挡。
const placement: Record<number, string> = {
  67: 'left', 31: 'above', 121: 'above', 51: 'above', 38: 'above', 41: 'right',
  88: 'above', 116: 'upper-right', 26: 'above', 86: 'above', 23: 'above', 104: 'right',
}
const kinds = [...new Set(islands.map(i => i.kind).filter(Boolean))]
const regions = [...new Set(islands.map(i => i.region))]
const matches = computed(() => {
  if (props.resultId) return islands.filter(i => String(i.id) === props.resultId)
  return props.explore ? mappedIslands : islands
})
const available = computed(() => zones.filter(z => matches.value.some(i => i.area === z.name)))
const zone = computed(() => available.value.find(z => z.name === area.value) ?? available.value[0])
const results = computed(() => matches.value.filter(i => props.explore
  ? i.area === zone.value?.name
  : (!area.value || i.area === area.value || i.region === area.value) && (!kind.value || i.kind === kind.value)))
const points = computed(() => zone.value?.pins.map(pin => ({ ...pin, island: results.value.find(i => i.id === pin.id) })) ?? [])
const current = computed(() => results.value.find(i => i.id === selected.value))
const localSpecialties = computed(() => {
  const entries = results.value.flatMap(i => {
    const item = i.groups.flatMap(g => g.items).find(item => item.specialty)
    return item ? [{ id: i.id, name: i.name, theme: i.theme.replace(/^覆雪\./, ''), icon: item.icon }] : []
  })
  return entries.map(i => ({ ...i, label: entries.some(other => other.id !== i.id && other.theme === i.theme)
    ? `${i.theme} · ${i.name}` : i.theme }))
})
const cards = computed(() => {
  const visible = props.explore ? (current.value ? [current.value] : []) : results.value
  return visible.map(i => {
    const specialty = i.groups.flatMap(g => g.items.filter(item => item.specialty))
    const groups = i.groups.map(g => ({ ...g, items: g.items.filter(item => !item.specialty) })).filter(g => g.items.length)
    const seeds = i.relatedSeeds.filter(seed => seed.specialty)
    if (seeds.length) groups.unshift({ key: 'relatedSeeds', label: '关联种子',
      items: seeds.map(seed => ({ ...seed, quantity: undefined })) })
    if (specialty.length) groups.unshift({ key: 'specialty', label: '岛屿特产', items: specialty })
    return { ...i, groups, otherSeeds: i.relatedSeeds.filter(seed => !seed.specialty) }
  })
})
watch(() => props.explore, () => { area.value = ''; kind.value = '' })
watch([area, kind, () => props.explore], () => {
  selected.value = 0
  if (panel.value) panel.value.scrollTop = 0
})
</script>

<template>
  <section ref="panel" class="islands" :class="{ results: !resultId, inline: resultId, exploring: explore }" :aria-label="explore ? '星海探索' : '星屿图鉴'">
    <template v-if="explore && zone">
      <div class="zones" role="group" aria-label="地图星域">
        <button v-for="z in zones" :key="z.name" :aria-pressed="zone.name === z.name" :disabled="!available.includes(z)" @click="area = z.name">{{ z.name }}</button>
      </div>
      <div class="chart" role="group" :aria-label="`${zone.name}星图`">
        <img class="sky" :src="image(zone.background)" alt="" draggable="false">
        <template v-for="p in points" :key="p.id">
          <button v-if="p.island" class="point" :class="[placement[p.id], { locked: p.unlockVisits }]" :style="{ left: `${p.x * 100}%`, top: `${p.y * 100}%` }"
            :aria-label="p.island.name" :aria-pressed="selected === p.id" aria-haspopup="dialog" @click="showIsland(p.id)">
            <img :src="image(p.icon)" alt="" draggable="false">
            <b v-if="p.unlockVisits">★</b><span>{{ p.island.name }}</span>
          </button>
        </template>
      </div>
      <p class="hint" :title="zone.source">星位为示意 · <b>★</b> 探索本星域初始 8 座岛后解锁</p>
      <div v-if="localSpecialties.length" class="local-specialties specialty" role="group" aria-label="本星域特产">
        <button v-for="entry in localSpecialties" :key="entry.id" :title="entry.name" aria-haspopup="dialog" @click="showIsland(entry.id)">
          <img v-if="entry.icon" :src="entry.icon" alt="" width="22" height="22">{{ entry.label }}
        </button>
      </div>
    </template>
    <div v-else-if="!explore && !resultId" class="tools">
      <select v-model="area" aria-label="区域或星域">
        <option value="">全部区域</option>
        <optgroup label="区域"><option v-for="r in regions" :key="r">{{ r }}</option></optgroup>
        <optgroup label="星域"><option v-for="z in zones" :key="z.name">{{ z.name }}</option><option>{{ unknownZone }}</option></optgroup>
      </select>
      <select v-model="kind" aria-label="星屿类型">
        <option value="">全部类型</option><option v-for="k in kinds" :key="k">{{ k }}</option>
      </select>
      <small>{{ results.length }} 座</small>
    </div>
    <p v-if="!results.length" class="hint">{{ explore ? '未找到星位，可查星屿图鉴' : '没有符合条件的星屿。' }}</p>
    <component :is="explore ? 'dialog' : 'div'" ref="details" class="island-cards" :aria-label="explore ? current?.name : undefined">
      <article v-for="i in cards" :key="i.id" :aria-label="i.name">
        <div class="heading">
          <img v-if="i.pin" :src="image(i.pin.icon)" width="39" height="39" alt="">
          <div>
            <strong>{{ i.name }}</strong>
            <small>{{ i.area }} · {{ i.region }}</small>
          </div>
          <slot v-if="resultId" />
          <form v-if="explore" method="dialog"><button autofocus aria-label="关闭">×</button></form>
        </div>
        <div class="meta">
          <span v-if="i.kind">{{ i.kind }}</span><span v-if="i.theme && i.theme !== i.kind">{{ i.theme }}</span>
          <small v-if="i.pin">{{ i.pin.unlockVisits ? `★ 探索初始 ${i.pin.unlockVisits} 座岛后解锁` : '初始开放' }}</small>
          <small v-if="i.encounter">初遇 {{ i.encounter.name }}{{ i.encounter.note && `（${i.encounter.note}）` }} · 暂无坐标</small>
        </div>
        <p v-if="!i.groups.length && !i.encounter" class="hint">暂无资源记录</p>
        <div v-for="g in i.groups" :key="g.key" class="group" :class="g.key">
          <div class="label"><strong>{{ g.label }}</strong><small v-if="g.key === 'abundanceChest'">每箱限开一次</small><small v-else-if="g.key === 'relatedSeeds'">园艺关联，未确认本岛掉落</small><small v-else>{{ g.items.length }} 种</small></div>
          <div class="resources">
            <span v-for="(item, index) in g.items" :key="index" :title="item.detail">
              <img v-if="item.icon" :src="item.icon" :alt="item.id === 200002 ? item.name : ''" width="21" height="21" loading="lazy">
              <template v-if="item.id === 200002 && item.icon">{{ item.quantity }}</template>
              <template v-else>{{ item.name }}{{ item.quantity != null ? ` ×${item.quantity}` : '' }}</template>
            </span>
          </div>
        </div>
        <details v-if="i.otherSeeds.length" class="group relatedSeeds" :open="showSeeds">
          <summary>花卉与灌木关联种子 · {{ i.otherSeeds.length }} 种</summary>
          <div class="label"><small>园艺关联，未确认本岛掉落</small></div>
          <div class="resources">
            <span v-for="seed in i.otherSeeds" :key="seed.id" :title="seed.detail">
              <img v-if="seed.icon" :src="seed.icon" alt="" width="21" height="21" loading="lazy">{{ seed.name }}
            </span>
          </div>
        </details>
      </article>
      <p v-if="cards.some(i => i.groups.some(g => g.key === 'abundanceChest'))" class="hint">丰饶宝箱资料来自阿城星图</p>
    </component>
  </section>
</template>

<style scoped>
.islands { font-size: 13px; }
.inline article { background: none; border: 0; margin: 0; }
.islands.exploring { display: block; }
.islands > :is(.tools, .hint), .island-cards > .hint { grid-column: 1 / -1; }
.tools select { flex: 1; width: 0; text-overflow: ellipsis; }
.tools small { white-space: nowrap; }
.zones { display: flex; gap: 6px; max-width: 640px; margin: 0 auto 7px; }
.zones button { flex: 1 0 auto; padding: 0 5px; font-size: 12px; background: var(--paper-card); color: var(--ink-2); border: 1px solid var(--line-strong); }
.zones button[aria-pressed=true] { color: #ffe7a0; background: #263b63; border-color: #263b63; }
.chart { position: relative; container-type: inline-size; width: min(100%, 640px); margin: auto; border-radius: 14px; background: #15233d; }
.sky { display: block; width: 100%; aspect-ratio: 6 / 5; border-radius: inherit; }
.point, .point:hover:enabled { position: absolute; translate: -50% -50%; padding: 0; width: min(8cqw, 46px); aspect-ratio: 1; min-height: 0; border-radius: 0; background: transparent; color: white; outline: none; }
.point img, .heading img { display: block; filter: sepia(1) saturate(4) drop-shadow(0 0 3px #ffd35e88); }
.point img { width: 100%; }
.point b { position: absolute; right: -8%; top: -7%; color: #ffd35e; font-size: clamp(10px, 3cqw, 14px); line-height: 1; text-shadow: 0 1px 2px #131c30; }
.point span { position: absolute; top: 100%; left: 50%; translate: -50%; background: #101a30ed; padding: 0 .2em; border-radius: 4px; font-size: clamp(11px, 3.3cqw, 14px); line-height: 1.4; }
.above span { top: auto; bottom: 100%; }
.left span, .right span, .upper-right span { top: 50%; translate: 0 -50%; left: 100%; }
.left span { right: 100%; left: auto; }
.upper-right span { top: 25%; }
.locked span { color: #ffd35e; }
.point:is(:hover, :focus-visible, [aria-pressed=true]) { z-index: 1; }
.point:is(:hover, :focus-visible, [aria-pressed=true]) span { color: #162747; background: #ffe297; }
.point:focus-visible span { outline: 2px solid white; }
.hint { color: var(--ink-2); font-size: 12px; text-align: center; margin: 6px 4px 9px; }
.hint b { color: var(--gold); }
div.island-cards { display: contents; }
dialog.island-cards { width: min(92%, 500px); max-height: 88%; padding: 0; color: var(--ink); background: var(--paper-bg); border: 1px solid var(--line-strong); border-radius: 16px; overscroll-behavior: contain; }
dialog::backdrop { background: #1023318c; }
article { min-width: 0; background: var(--paper-card); border: 1px solid var(--line-soft); border-radius: 14px; margin-bottom: 8px; padding-bottom: 5px; align-self: start; }
dialog article { border: 0; margin: 0; }
.heading { display: flex; gap: 6px; align-items: center; border-radius: 13px 13px 0 0; padding: 7px 10px; color: #fffae7; background: linear-gradient(115deg, #192a4c, #375483); }
.heading strong { font-size: 16px; }
.heading small { color: #dce9ff; margin-left: 8px; display: inline-block; }
dialog .heading { position: sticky; top: 0; z-index: 1; }
form { margin-left: auto; }
form button { min-width: 30px; padding: 0; color: #fff; background: #ffffff1c; font-size: 18px; }
.meta, .resources, .label { display: flex; flex-wrap: wrap; align-items: center; gap: 4px; font-size: 12px; }
.meta { margin: 7px 10px 4px; }
.meta span { background: var(--paper-warm); padding: 1px 6px; border-radius: 5px; }
.meta small { margin-left: auto; }
.group { margin: 6px 10px; padding-top: 5px; border-top: 1px solid var(--line-soft); }
.label { gap: 6px; margin-bottom: 4px; color: var(--ink); }
.label small { font-size: 11px; }
summary { cursor: pointer; font-size: 12px; color: var(--green-dark); line-height: 24px; }
.flowers { --tag: var(--coral-soft); --text-color: var(--coral-ink); }
.plants, .relatedSeeds { --tag: var(--green-soft); --text-color: var(--green-dark); }
.creatures { --tag: var(--blue-soft); --text-color: var(--blue-ink); }
.other { --tag: var(--purple-soft); --text-color: var(--purple-ink); }
.abundanceChest { --tag: var(--yellow-soft); --text-color: var(--ink); }
.specialty { --tag: #a63812; --text-color: #fff8ef; font-weight: 700; }
[data-theme="night"] .specialty { --tag: #ffad70; --text-color: #451c0d; }
.specialty strong { color: var(--tag); }
.local-specialties { display: flex; justify-content: center; flex-wrap: wrap; align-items: center; gap: 5px; max-width: 640px; margin: 9px auto; font-size: 12px; }
.local-specialties button { display: inline-flex; align-items: center; gap: 3px; min-height: 28px; padding: 1px 8px 1px 5px; font-size: 12px; background: var(--tag); color: var(--text-color); border-radius: 9px; }
.local-specialties button:hover:enabled { background: var(--tag); color: var(--text-color); text-decoration: underline; }
.local-specialties img { object-fit: contain; }
.resources span { display: inline-flex; align-items: center; gap: 3px; min-height: 25px; padding: 2px 6px; border-radius: 7px; background: var(--tag); color: var(--text-color); overflow-wrap: anywhere; }
.resources img { flex: none; object-fit: contain; }
</style>
