<script setup lang="ts">
import {computed,ref,watch} from 'vue'
import {garden} from '../runtime-data'
import {borderGuide,parentColors,type Block,type Farm,type Rules} from '../fruit-plan'
import {fertilizedCells,inspectTile,plantingMap,type Role,type Tile} from '../fruit-layout'

import {crystalRate,pityChance,unlock} from '../fruit-rules'
const props=defineProps<{blocks:Block[]; bag?:Farm['bag']; title:string; rules?:Rules; locked?:boolean; partner?:boolean; journal?:boolean}>()
const board=computed(()=>plantingMap(props.blocks))
const active=ref<number>()
const zoom=ref(false)
const failed=ref(new Set<string>())
const selected=computed(()=>active.value === undefined ? undefined : board.value.cells[active.value])
const roles:Record<Role,string>={苗:'播种',丰:'丰硕株',奇:'奇异株',次:'次日播种',花:'围花',备:'待备活株',砖:'留空或铺真砖'}
const forms:Partial<Record<Role,string>>={丰:'giant',奇:'alien'}
const colors:Record<string,string>={红:'#eb5b66',黄:'#ffce47',蓝:'#579aff',紫:'#b988f6',绿:'#86c946',青:'#4accc3'}
const names={direct:'独立 2+1',rotation:'隔日轮作',same:'A3 同种攒丰硕',mix:'A2 隔行攒奇异',quad:'A1 四种攒奇异'}
const fertilized=computed(()=>fertilizedCells(board.value.cells,props.bag?.get(garden.fertilizer ?? 0) ?? 0))
const pending=computed(()=>props.blocks.find(b=>b.pending))
const following=computed(()=>props.blocks.find(b=>b.king))
const status=computed(()=>{
  const first=following.value
  if(props.locked)return '先备亲本'
  if(!first)return props.partner?'缺混种搭档':'备亲本'
  if(pending.value)return pending.value.king?.name.replace('果王','')+'·待备'
  return first.second?'隔日轮作':first.king?.name.replace('果王','')
})
const activeKing=computed(()=>{
  const t=selected.value, b=t?.block
  return b?.second&&t?.crop===b.b?.crop ? b.second : b?.king
})
const growthInfo=computed(()=>active.value===undefined?undefined:inspectTile(board.value,active.value,fertilized.value.has(active.value)))
const chance=computed(()=>props.rules?.level===13?pityChance(props.rules.streak):undefined)
const rolesUsed=computed(()=>new Set(board.value.cells.map(t=>t?.role)))
const summary=computed(()=>{
  const b=selected.value?.block
  if(!b) return ''
  const group=[b.a,b.b,b.c,b.d].filter(Boolean).map(s=>s!.crop.name).join('、')
  const usage = b.kind === 'mix' || b.kind === 'quad'
    ? '各 '+(b.size*b.units/(b.kind==='quad'?4:2))+' 粒' : b.size+' 格 × '+b.units+' 组'
  return (b.b ? group+' · ' : '')+names[b.kind]+' · '+usage
})
function icon(t:Tile){
  return t.crop?.icons.get(forms[t.role] ?? 'normal') || t.crop?.icons.get('normal') || ''
}
function flower(t:Tile){
  if(t.block.color)return t.block.color
  const {king,second}=t.block
  const options=king?.colors.filter(c=>!second || second.colors.includes(c)) ?? []
  return options.join('或')
}
function describe(t:Tile){
  if(t.supply)return t.supply.name+' · '+flower(t)+'系'
  return (t.crop?.name ?? (t.role==='花'||t.role==='备' ? flower(t)+'系' : '')) + roles[t.role]
}
function pick(i:number){
  active.value=active.value===i ? undefined : i
}
watch(board,()=>{active.value=undefined;zoom.value=false})
</script>

<template>
  <div v-if="board.width" class="map">
    <div class="head">
      <strong>{{ title }}</strong>
      <small>{{status}} · {{board.width}}×{{board.height}}</small>
      <button v-if="board.width>4 || board.height>4" class="soft" :aria-pressed="zoom" @click="active=undefined; zoom=!zoom">{{ zoom?'全图':'放大' }}</button>
    </div>
    <div class="pan" :class="{zoom}">
      <div class="plots" role="group" :aria-label="title" :style="{'--cols':board.width,'--rows':board.height}">
        <template v-for="(t,i) in board.cells" :key="i">
          <span v-if="!t" class="space" aria-hidden="true" />
          <button v-else class="tile" :data-role="t.role" :title="describe(t)"
            :aria-label="`第${Math.floor(i/board.width)+1}行第${i%board.width+1}列，${describe(t)}`"
            :class="{lit:selected?.unit===t.unit}" :aria-pressed="active===i" @click="pick(i)">
            <span v-if="t.role==='备'" :style="{color:colors[flower(t)[0]]}">备</span>
            <span v-else-if="t.supply && /树|竹子|丛/.test(t.supply.name)" :style="{color:colors[flower(t)[0]]}">{{t.supply.name.includes('丛')?'灌':'树'}}</span>
            <span v-else-if="t.supply?.cropId">株</span>
            <svg v-else-if="t.role==='花'" class="flower" viewBox="0 0 32 32" :style="{color:colors[flower(t)[0]]}" aria-hidden="true">
              <g v-for="n in 6" :key="n" :transform="'rotate('+n*60+' 16 16)'"><ellipse cx="16" cy="8" rx="5.4" ry="6.5" fill="currentColor" stroke="#ffffff98"/></g>
              <circle cx="16" cy="16" r="5" fill="#fff4b2" stroke="#915c2852"/>
            </svg>
            <span v-else-if="t.role==='砖'">砖</span>
            <template v-else>
              <img v-if="icon(t) && !failed.has(icon(t))" :src="icon(t)" alt="" draggable="false" @error="failed.add(icon(t))" />
              <span v-else>{{ t.crop?.name.slice(0,1) }}</span>
              <b v-if="t.role!=='苗'">{{ t.role }}</b>
            </template>
          </button>
        </template>
      </div>
    </div>
    <div class="key">
      <span>{{journal?'按图备种':'图标为种子'}}</span>
      <span v-for="r in (['丰','奇','次'] as const)" v-show="rolesUsed.has(r)" :key="r"><b :data-role="r">{{ r }}</b>{{ roles[r] }}</span>
      <span v-if="rolesUsed.has('砖')">砖可留空</span>
      <span v-if="rolesUsed.has('花')">同色活株</span>
      <span v-if="pending">备＝需补活株</span>

    </div>
    <div v-if="selected" class="detail" aria-live="polite">
        <button class="clear" aria-label="取消选中" @click="active=undefined">×</button>
        <strong>{{ describe(selected) }}</strong> · {{ summary }}
        <div v-if="journal">按手账目标规划，种子、亲本和围花需自行备齐。</div>
        <template v-if="activeKing">
          <div>{{ selected.block.king?.name }}{{ selected.block.second ? '、'+selected.block.second.name : '' }} · 需 Lv.{{unlock(activeKing)}}</div>
          <div>{{ borderGuide(garden,activeKing,bag) }}</div>
          <div v-if="selected.block.pending">先备齐标「备」的活株再播种，当前仅有基础机会。</div>
          <div v-if="selected.block.king?.threshold">亲本自带{{parentColors(activeKing===selected.block.second?selected.block.b!:selected.block.a).join('、')}}色。围花保持干燥，只浇作物，及时除虫。</div>
          <div v-else>只浇作物，及时除虫。出王后补亲本。</div>
          <div v-if="selected.block.second && selected.block.second!==activeKing">{{selected.block.second.name}} · {{borderGuide(garden,selected.block.second,bag)}}</div>
          <div v-if="activeKing.crystal && !selected.block.pending">定向围花达标后，焕彩中约 {{crystalRate(activeKing===selected.block.second?selected.block.b!.crop:selected.block.a.crop)}}% 为水晶。避免杂色。</div>
          <div v-if="chance">下一个果王转焕彩 {{chance}}%，不保证指定颜色。</div>
          <div v-if="selected.role==='砖'">第四格可留空或铺不可种植砖，禁种花。庭院碎石路、公园石板路、简易花坛路、花野栖居花径路不能封格。</div>
          <div v-if="selected.block.kind==='rotation'">「次」隔日播种，06:00 错峰结算。每对亲本一天只供一苗，失败也锁定。禁用速生肥。</div>
          <div v-if="selected.block.a.crop.days===2">每茬两天。前两茬未出王留茬补提质肥，第三茬清枯苗再播。出王后及时补回亲本。</div>
          <div v-if="selected.role==='苗'||selected.role==='次'">亲本从播种到成熟须一直在位。{{!bag||active!==undefined && fertilized.has(active)?'本茬施 1 份精品提质肥。':'本茬缺提质肥，无虫时果王率约从 8% 降至 4%。'}}</div>
        </template>
        <template v-else>
          <div>攒亲本不施肥，每天请好友浇水。</div>
          <div v-if="selected.block.helper">辅助品种仅参与混种，不新增果王目标。</div>
          <div v-if="selected.block.b && selected.block.a.crop.days!==selected.block.b.crop.days || selected.block.c && selected.block.a.crop.days!==selected.block.c.crop.days || selected.block.d && selected.block.a.crop.days!==selected.block.d.crop.days">混合熟期，收走一日熟后按原位补种才能维持邻株。</div>
        </template>
        <div v-if="growthInfo">各阶段邻株 {{growthInfo.stages.map(d=>d.same+'同'+d.other+'异').join(' → ')}} · 虫害值 {{growthInfo.pest}} · 生虫 {{growthInfo.risk}}%</div>
        <div v-if="growthInfo && !activeKing">按自然收获且未补种估算，出紫后{{growthInfo.alien?'奇异约 '+growthInfo.alienPercent.toFixed(1)+'%':'为丰硕'}}。</div>
    </div>
  </div>
</template>

<style scoped>
.map { display:flex; flex-direction:column; min-height:130px; flex:1; position:relative; margin:5px 0 0; border-radius:14px; background:var(--paper-card); border:1px solid var(--line-soft); padding:6px 7px 7px }
.head,.key,.key span { display:flex; align-items:center; gap:5px }
.head { margin:0 2px 6px; min-height:24px }
.head small { margin-left:auto }
.head button { min-height:24px; padding:0 7px; font-size:12px; color:var(--blue-ink) }
.pan { flex:1; min-height:0; container-type:size; display:grid; place-items:center; overflow:hidden; border-radius:10px; background:color-mix(in srgb,var(--green-soft) 72%,var(--paper-warm)); padding:6px }
.pan.zoom { display:block; overflow:auto; overscroll-behavior:contain }
.plots { display:grid; grid-template-columns:repeat(var(--cols),minmax(0,1fr)); gap:1px;
  width:min(100cqw,calc((100cqh + 1px) / var(--rows) * var(--cols) - 1px),calc(var(--cols)*50px)) }
.zoom .plots { width:calc(var(--cols)*42px) }
.tile,.space { aspect-ratio:1; min-height:0; padding:0; position:relative; border-radius:20%; display:grid; place-items:center; container-type:inline-size }
.space::after { content:''; width:12%; aspect-ratio:1; background:color-mix(in srgb,var(--green-dark) 26%,transparent); border-radius:50% }
.tile { background:linear-gradient(#ffdb9b,#eab974); box-shadow:inset 0 -2px #80571d29; color:#653c17 }
.tile:hover:enabled { background:#ffe4a8; color:#653c17 }
.tile[data-role=砖] { color:#354463; background:repeating-linear-gradient(0deg,#bdc9cf 0 43%,#92a4ad 43% 50%) }
.tile[data-role=花] { background:color-mix(in srgb,var(--green) 22%,transparent); box-shadow:none }
.tile[data-role=备] { background:var(--paper-card); border:1px dashed var(--ink-2); box-shadow:none }
.tile[data-role=备] span,.tile[data-role=花] span { font-weight:bold; font-size:clamp(10px,53cqi,18px) }
.tile.lit { outline:2px solid var(--blue-book); z-index:1 }
.tile[aria-pressed=true] { outline:2px solid var(--blue-ink); z-index:2 }
.tile span { font-size:clamp(10px,52cqi,15px) }
.tile img,.flower { width:93%; height:93%; position:absolute; object-fit:contain; filter:drop-shadow(0 1px 1px #54240042) }
.tile b,.key b { font-size:10px; color:white; background:#8e558d; line-height:1.22; padding:0 1px; border-radius:3px; font-weight:700 }
.tile b { position:absolute; right:-1px; bottom:-1px; font-size:clamp(9px,44cqi,13px) }
.tile[data-role=丰] b,.key b[data-role=丰] { background:#176440 }
.tile[data-role=次] b,.key b[data-role=次] { background:#2254a2 }
.key { gap:3px 8px; flex-wrap:wrap; color:var(--ink-2); font-size:11px; margin:6px 1px 0 }
.key span { gap:2px }
.detail { max-height:87%; overflow:auto; position:absolute; left:2px; right:2px; bottom:2px; z-index:3; background:var(--paper-card); padding:5px 8px; border-radius:8px; box-shadow:0 -2px 7px #0002 }
.clear { float:right; padding:0 5px; min-height:20px; font-size:16px }
.detail { font-size:12px; margin:4px 1px 0; color:var(--blue-ink); overflow-wrap:anywhere }
</style>
