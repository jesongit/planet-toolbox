<script setup lang="ts">
import { computed, watch } from 'vue'
import { garden } from '../runtime-data'
import { plan, strategies, type Farm, type Rules, type Strategy } from '../fruit-plan'
import PlantingMap from './PlantingMap.vue'
import { journalTrace } from '../journal-actions'

const props = defineProps<{ selected:Set<number>; mode:Strategy; farm?:Farm; rules:Rules; visible:boolean; quiet?:boolean; example?:boolean }>()
const emit=defineEmits<{choose:[mode:Strategy];notice:[log:ReturnType<typeof journalTrace>,message:string,progress?:boolean]}>()
const result = computed(() => plan(garden,props.selected,props.mode,props.farm,props.rules))
const empty=computed(()=>{
  const r=result.value
  if(props.rules.tree===1)return '露卡树 Lv.2 解锁种植。'
  if((props.rules.level??13)<2)return '种植 Lv.2 解锁丰硕和奇异。'
  if(props.farm && !r.spare)return '当前耕地上限为零，请核对露卡树等级。'
  if(r.needsPartner)return '缺少异种搭档，先补其他品种的种子。'
  if(r.locked)return '梦幻需 Lv.7，焕彩需 Lv.13。'
  return '种子或空地不足，暂不安排零散种植。'
})
let reported:typeof result.value|undefined
watch([result,()=>props.visible],([r,visible])=>{
  if(!visible||!props.farm||reported===r||!props.selected.size)return
  reported=r
  const log=journalTrace()
  log('enhanced_fruit_plan')
  log('enhanced_fruit_rules')
  if(props.farm.marks)log('enhanced_fruit_journal')
  if(r.hasFieldStock)log('enhanced_fruit_field_stock')
  if(r.hasHarvest)log('enhanced_fruit_harvest')
  if(r.blocks.some(b=>b.kind==='rotation'))log('enhanced_fruit_rotation')
  if(r.borderShort)log('enhanced_fruit_dye')
  if(r.needsShopSeeds)log('enhanced_fruit_shop_seeds')
  if(r.spare)log('enhanced_fruit_hold')
  if(!r.blocks.length) {
    log(r.locked?'enhanced_fruit_level':'enhanced_fruit_empty')
    if(!props.quiet)emit('notice',log,'培育 · '+empty.value)
    return
  }
  log(`enhanced_fruit_${props.mode}`)
  if(!props.quiet) {
    const extra=r.needsShopSeeds?'，需补格连种子':''
    emit('notice',log,'培育 · '+strategies[props.mode]+(props.farm.marks?'手账备料图':r.borderShort?'，需备围花':r.locked?'，先备亲本':'种植图已生成')+extra)
  }
},{immediate:true})
</script>

<template>
  <div class="modes" role="group" aria-label="种植策略">
    <button v-for="(label,id) in strategies" :key="id" :aria-pressed="mode === id" @click="emit('choose',id)">{{ label }}</button>
  </div>
  <template v-if="farm">
    <p v-if="!result.blocks.length">{{ empty }}</p>
    <PlantingMap v-else :blocks="result.blocks" :bag="farm.marks?undefined:farm.bag" :title="farm.marks?(example?'备料示例':'手账备料图'):strategies[mode]" :journal="!!farm.marks && !example" :rules="rules" :locked="result.locked" :partner="result.needsPartner" />
  </template>
</template>

<style scoped>
.modes { display:flex; flex:none; gap:3px; padding:3px; background:var(--paper-warm); border-radius:11px }
.modes button { flex:1; padding:0; font-size:12px; border-radius:8px }
.modes [aria-pressed=true] { background:var(--blue-book); color:white }
p { margin:10px 2px; color:var(--ink-2) }
</style>
