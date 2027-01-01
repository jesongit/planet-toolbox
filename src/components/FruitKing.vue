<script setup lang="ts">
import { computed, onUnmounted, ref, shallowRef, watch } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { garden } from '../runtime-data'
import { readTargets, syncMissing, toggleTargets, type King } from '../fruit-book'
import { gardenSnapshot, readGardenLevels, sameBag, type GardenReading, type GardenSnapshot } from '../garden-cache'
import { manualFarm, strategies, type Farm, type Rules, type Strategy } from '../fruit-plan'
import { validLevel } from '../fruit-rules'
import { enhancedNotices } from '../enhanced-notice'
import { journalTrace } from '../journal-actions'
import FruitPlans from './FruitPlans.vue'

type Log = ReturnType<typeof journalTrace>
const props = defineProps<{
  uid:string; warning:string; marks:Record<string,number>; resetting:boolean; session:number; visible:boolean
  snapshot?:GardenSnapshot; pending?:boolean
  read?:(uid:string,field:boolean,log:Log,live:()=>boolean) => Promise<GardenReading>
}>()
const notices = enhancedNotices(args => invoke('enhanced_notice',args))
function show(log:Log, message:string, progress=false) {
  if (isTauri()) notices.show(log,'fruit',message,progress)
}
const {crops,land} = garden
const all = crops.flatMap(c => c.kings)
const account = props.uid
const key = 'xingjian.toolbox.fruit.v1.' + account
const manual = ref<Rules>({})
const detected = ref<Rules & {complete?:boolean}>({})
const previousLevels = shallowRef<ReturnType<typeof readGardenLevels>>({})
const levelIssue = ref('')
function restoreLevels() {
  try {
    previousLevels.value=readGardenLevels(props.uid,land.length)
    levelIssue.value=''
  } catch {
    levelIssue.value='上次等级读取失败，已保留原记录'
    journalTrace()('enhanced_fruit_storage')
  }
}
restoreLevels()
const planting = computed(()=>detected.value.level ? detected.value : previousLevels.value)
const rules = computed<Rules>(() => {
  // 面板显示的等级止于最后一级，完成该级后另有已完成进度。
  const level=manual.value.level??(planting.value.complete?13:planting.value.level)
  return {tree:manual.value.tree??detected.value.tree??previousLevels.value.tree,level,streak:level===13?manual.value.streak:undefined}
})
function levelLabel(name:'tree'|'level') {
  const current=detected.value[name], previous=previousLevels.value[name]
  return current ? '自动 Lv.'+current : previous ? '上次 Lv.'+previous : props.session ? '自动（未知）' : '请选择'
}
const rulesKey = key+'.rules'
const selected = shallowRef(readTargets(crops,null))
const dialog = ref<HTMLDialogElement>()
const bookOpen = ref(false)
const message = ref(''), issue = ref(''), busy = ref(false)
const farm = shallowRef<Farm>()
const missingLevels=computed(()=>{
  const {tree,level}=rules.value
  if(tree && level)return ''
  if(props.session && tree && !level)return '请在游戏中打开问田页后再呼出工具箱，或手动设置问田等级。'
  return '请设置'+(!tree && !level?'露卡树和问田':!tree?'露卡树':'问田')+'等级后查看种植图。'
})
const budget=computed(()=>rules.value.tree ? land[rules.value.tree-1] : undefined)
const activeFarm=computed(()=>{
  const total=budget.value
  if(total===undefined || missingLevels.value)return undefined
  if(props.session&&farm.value)return {...farm.value,total}
  return manualFarm(total,{marks:props.uid&&!props.warning?props.marks:{}})
})
const landLabel=computed(()=>{
  if(budget.value===undefined)return busy.value?'读取中…':'耕地待定'
  return budget.value===0?'种植未解锁':'耕地 '+budget.value+' 格'
})
const generation = ref(0)
let attempted = false, disposed = false
// 刷新背包时种植图会卸载。仅保存策略，重新按当前等级和库存排图。
const strategyKey = key+'.strategy'
const strategy = ref<Strategy>('balance')
const strategyIssue = ref('')
let strategyReadable = true
if (props.uid) {
  try {
    const saved = localStorage.getItem(strategyKey)
    if (saved !== null && Object.hasOwn(strategies,saved)) strategy.value = saved as Strategy
  } catch {
    strategyReadable = false
    strategyIssue.value = '培育方案读取失败，原设置已保留，本次选择仅在当前页面有效'
    journalTrace()('enhanced_fruit_storage')
  }
}
function chooseStrategy(next:Strategy) {
  if (disposed || busy.value || props.resetting || !Object.hasOwn(strategies,next)) return
  const log = journalTrace()
  log('enhanced_fruit_select')
  strategy.value = next
  if (!props.uid) return log('enhanced_fruit_handled')
  if (strategyReadable) {
    try {
      localStorage.setItem(strategyKey,next)
      strategyIssue.value = ''
      return log('enhanced_fruit_saved')
    } catch {
      strategyIssue.value = '培育方案保存失败，本次选择仅在当前页面有效'
    }
  }
  log('enhanced_fruit_storage')
  show(log,strategyIssue.value)
}
if (props.uid) {
  try { selected.value = readTargets(crops,localStorage.getItem(key)) }
  catch {
    issue.value = '目标读取失败，暂用格连可购范围，原记录已保留'
    journalTrace()('enhanced_fruit_storage')
  }
}
let rulesReadable=true
if(props.uid) {
  try {
    const saved=JSON.parse(localStorage.getItem(rulesKey)??'{}')
    manual.value.tree=validLevel(saved.tree,land.length)
    manual.value.level=validLevel(saved.level,13)
    if((manual.value.level===13||manual.value.level===undefined)&&Number.isInteger(saved.streak)&&saved.streak>=0&&saved.streak<=4)
      manual.value.streak=saved.streak
  } catch {
    rulesReadable=false
    message.value='手动设置读取失败，已保留原记录'
    journalTrace()('enhanced_fruit_storage')
  }
}
function changeRule(name:keyof Rules,event:Event) {
  if (busy.value || props.resetting) return
  const raw=(event.target as HTMLSelectElement).value
  const value=raw===''?undefined:Number(raw)
  if(value!==undefined && (name==='streak'
    ? rules.value.level!==13 || !Number.isInteger(value) || value<0 || value>4
    : !validLevel(value,name==='tree'?land.length:13)))return
  manual.value={...manual.value,[name]:value}
  if(name==='level' && rules.value.level!==13)manual.value.streak=undefined
  const log=journalTrace()
  log('enhanced_fruit_select')
  log(name==='tree'?'enhanced_fruit_tree':name==='level'?'enhanced_fruit_planting':'enhanced_fruit_rules')
  try {
    if(props.uid && !rulesReadable)throw Error()
    if(props.uid)localStorage.setItem(rulesKey,JSON.stringify(manual.value))
    log(props.uid?'enhanced_fruit_saved':'enhanced_fruit_handled')
    if (!props.uid) {
      message.value='未确认手账账号，培养条件仅本页有效'
      show(log,message.value)
      return
    }
    const text=name==='tree'?'露卡树':name==='level'?'问田':''
    show(log,'培育 · '+(text ? text+(value?' Lv.'+value:'已清除手动等级') : '已调整培养条件'))
  } catch {
    log('enhanced_fruit_storage')
    message.value='培养条件仅在本次有效'
    show(log,message.value)
  }
}
function save(next:Set<number>) {
  if (props.uid && !issue.value) {
    try { localStorage.setItem(key, JSON.stringify([...next])) }
    catch {
      issue.value = '目标保存失败，本次选择仅在当前页面有效'
    }
  }
  selected.value = next
}
const autoKey = key+'.autoSync'
const autoEnabled = ref(false)
const autoIssue = ref('')
if (account) {
  try {
    const stored = localStorage.getItem(autoKey)
    if (stored!==null && stored!=='1' && stored!=='0') throw Error()
    autoEnabled.value = stored==='1'
  } catch {
    autoIssue.value='自动同步设置读取失败，已保留原设置'
    journalTrace()('enhanced_fruit_storage')
  }
}
const autoAvailable = computed(()=>!!props.session && !!account && props.uid===account && !props.resetting && !autoIssue.value && !issue.value)
const autoActive = computed(()=>autoAvailable.value && autoEnabled.value)

function applyMissing(result:ReturnType<typeof syncMissing>,log:Log) {
  if (result.hasHarvest) log('enhanced_fruit_harvest')
  const changed = result.next.size!==selected.value.size || [...result.next].some(id=>!selected.value.has(id))
  if (changed) save(result.next)
  return changed
}

// 只跟随已核实的本人快照。没有完整背包时等待下一次读取，不改用手账。
function autoSync(next:GardenSnapshot|undefined, explicit=false) {
  if (!autoActive.value || disposed) return
  const log=journalTrace()
  log('enhanced_fruit_auto_sync')
  if (!next?.bag?.size || next.session!==props.session || next.uid!==account) {
    log('enhanced_fruit_skipped')
    if (explicit) {
      message.value='自动同步已开启，等待完整背包'
      show(log,message.value)
    }
    return
  }
  const result=syncMissing(crops,selected.value,{bag:next.bag})
  if (!result.checked) {
    log('enhanced_fruit_unreadable')
    message.value='没有可核对的记录，已保留选择'
    if (explicit) show(log,message.value)
    return
  }
  const changed=applyMissing(result,log)
  if (issue.value) {
    log('enhanced_fruit_storage')
    show(log,issue.value)
    return
  }
  log(changed?'enhanced_fruit_synced':'enhanced_fruit_unchanged')
  if (changed || explicit) {
    const text='自动同步 · 格连可购缺少 '+result.missing+' 项'
    if (bookOpen.value) message.value=text
    if (explicit || !busy.value) show(log,text)
  }
}
function toggleAuto() {
  if (!autoAvailable.value || disposed || busy.value) return
  const log=journalTrace()
  const enabled=!autoEnabled.value
  log('enhanced_fruit_select')
  log(enabled?'enhanced_fruit_auto_on':'enhanced_fruit_auto_off')
  try {
    localStorage.setItem(autoKey,enabled?'1':'0')
  } catch {
    log('enhanced_fruit_storage')
    message.value='自动同步设置保存失败，开关未更改'
    show(log,message.value)
    return
  }
  autoEnabled.value=enabled
  log('enhanced_fruit_saved')
  if (enabled) autoSync(displayed,true)
  else {
    message.value='已关闭自动同步，保留当前选择'
    show(log,message.value)
  }
}
function change(next:Set<number>) {
  if (busy.value || props.resetting) return
  const log = journalTrace()
  log('enhanced_fruit_select')
  message.value = ''
  save(next)
  if (issue.value) {
    log('enhanced_fruit_storage')
    show(log,issue.value)
  } else log(props.uid ? 'enhanced_fruit_saved' : 'enhanced_fruit_handled')
}
function toggle(kings:King[]) { change(toggleTargets(selected.value,kings)) }
function open() {
  message.value = ''
  bookOpen.value = true
  dialog.value?.showModal()
  journalTrace()('enhanced_fruit_open')
}
function close() {
  generation.value++
  bookOpen.value = false
  dialog.value?.close()
  message.value = ''
  if (!attempted && !props.pending && props.session && !busy.value && props.visible) void run(true)
}
let displayed:GardenSnapshot|undefined
function display(next:GardenSnapshot,log:Log) {
  if (!props.session || props.resetting || next.session!==props.session || next.uid!==props.uid) return
  attempted=true
  const bagChanged = !sameBag(displayed?.bag,next.bag)
  const snapshot=next.field
  restoreLevels()
  if(next.levelSaveFailed)levelIssue.value='自动等级保存失败，已保留上次记录'
  if (next!==displayed) {
    displayed=next
    detected.value=next.levels
    farm.value=next.farm
  }
  if(snapshot.plantingPage)log('enhanced_fruit_level_page')
  if(snapshot.visiting)log('enhanced_fruit_visit')
  log(detected.value.tree?'enhanced_fruit_tree_read':'enhanced_fruit_tree_missing')
  log(detected.value.level?'enhanced_fruit_level_read':'enhanced_fruit_level_missing')
  if(snapshot.fieldStock)log('enhanced_fruit_field_count')
  if(!next.bag) {
    log('enhanced_fruit_bag_missing')
    message.value='背包未读全，仅按手账备料。'
  } else if(snapshot.visiting || snapshot.plotsUnknown) {
    if(!snapshot.visiting)log('enhanced_fruit_plots_missing')
    message.value=snapshot.visiting?'拜访中，仅用本人背包。':'在田植株未读全，仅用背包。'
  } else message.value=''
  log(missingLevels.value?'enhanced_fruit_need_levels':'enhanced_fruit_loaded')
  if (bagChanged || busy.value) autoSync(next)
}
async function run(field:boolean) {
  if (busy.value || !props.uid || props.resetting) return
  const log = journalTrace()
  const {session,uid} = props
  const token = ++generation.value
  const live = () => !disposed && generation.value === token && props.session === session && props.uid === uid && !props.resetting
  busy.value = true
  if (field) attempted = true
  log(field ? 'enhanced_fruit_refresh' : 'enhanced_fruit_sync')
  message.value = field ? '正在读取等级与背包…' : session ? '正在核对背包…' : '正在核对手账…'
  show(log,message.value,true)
  try {
    let source
    if (session) {
      if (!props.read) throw 'cancelled'
      const result=await props.read(uid,field,log,live)
      if (!live()) throw 'cancelled'
      if (field) {
        const next=props.snapshot && props.snapshot===result ? props.snapshot : gardenSnapshot(displayed,session,uid,result,land.length)
        display(next,log)
        show(log,'培育 · '+(missingLevels.value||message.value||'已按等级和背包更新'))
        return
      }
      const bag=result.bag
      if(!bag)throw 'unreadable'
      source = {bag}
      const old = farm.value?.bag
      if (old && !sameBag(old,bag)) {
        displayed = undefined
        farm.value = undefined
        detected.value={}
        attempted = false
      }
    } else {
      log('enhanced_fruit_journal')
      if (props.warning) throw 'unreadable'
      source = {marks:props.marks}
    }
    const result = syncMissing(crops,selected.value,source)
    if (!result.checked) throw 'unreadable'
    applyMissing(result,log)
    message.value = (session ? '背包' : '手账') + '核对 ' + result.checked + ' 项，缺少 ' + result.missing + ' 项'
    if (issue.value) {
      log('enhanced_fruit_storage')
      show(log,issue.value)
    } else {
      log('enhanced_fruit_synced')
      show(log,message.value)
    }
  } catch (e) {
    const reason = !live() || e === 'cancelled' ? 'cancelled' : e === 'wait_timeout' || e === 'busy' || e === 'unreadable' ? e : 'failed'
    log(`enhanced_fruit_${reason}`)
    const detail = {cancelled:'已取消',wait_timeout:'等待后台检查超时，请重试',busy:'正在执行其他读取，请稍后重试',
      unreadable:'没有可核对的记录，已保留选择',failed:e instanceof Error ? e.message : '数据不完整，请重试'}[reason]
    const text = (field ? '果王刷新' : '同步缺少') + ' · ' + detail
    if (live()) {
      message.value = field && displayed ? text+'，已保留上次结果' : text
    }
    show(log,text)
  } finally { busy.value = false }
}
watch([() => props.session,() => props.resetting],() => {
  generation.value++
  attempted = false
  displayed = undefined
  farm.value = undefined
  detected.value={}
  message.value = ''
  bookOpen.value = false
  dialog.value?.close()
},{flush:'sync'})
// 有当前玩家的结果就立即展示。首次核实尚在进行时等它返回，避免再排一次完整读取。
watch([()=>props.snapshot,()=>props.session,()=>props.resetting,()=>busy.value],([next],[previous])=>{
  if (!next && previous && displayed===previous) {
    displayed=undefined
    farm.value=undefined
    detected.value={}
    attempted=false
    message.value=''
  }
  if (!next || next===displayed || busy.value || props.resetting || !props.session ||
      next.uid!==props.uid || next.session!==props.session) return
  const log=journalTrace()
  log('enhanced_fruit_cached')
  display(next,log)
},{immediate:true})
watch(() => props.visible && !props.pending && !!props.session && !!props.uid && !props.resetting && !!props.read && !busy.value,
  ready => { if (ready && !attempted && !dialog.value?.open) void run(true) }, {immediate:true})
// 游戏首次打开问田页后才有当前账号的面板数据。再次呼出工具箱时只补读缺项。
watch(() => props.visible, visible => {
  if (visible && !props.pending && attempted && props.session && props.uid && !props.resetting && props.read &&
      !busy.value && !bookOpen.value && !manual.value.level && !detected.value.level) void run(true)
},{flush:'sync'})
onUnmounted(() => { disposed = true; generation.value++ })
</script>

<template>
  <section class="fruit" aria-label="培育">
    <div class="bar">
      <button class="primary" :disabled="busy" @click="open">果王图鉴</button>
      <span>已选 <b>{{ selected.size }}</b></span>
      <span aria-label="耕地上限">{{ landLabel }}</span>
      <button v-if="session" class="soft" :disabled="busy || resetting || !uid" @click="run(true)">刷新</button>
    </div>
    <div class="conditions levels">
      <label>露卡树
        <select aria-label="露卡树等级" :disabled="busy || resetting" :value="manual.tree??''" @change="changeRule('tree',$event)">
          <option value="">{{levelLabel('tree')}}</option>
          <option v-for="(limit,i) in land" :key="i" :value="i+1">Lv.{{ i+1 }} · {{limit?limit+' 格':'未解锁'}}</option>
        </select>
      </label>
      <label>问田
        <select aria-label="问田（种植等级）" :disabled="busy || resetting" :value="manual.level??''" @change="changeRule('level',$event)">
          <option value="">{{levelLabel('level')}}</option>
          <option v-for="n in 13" :key="n" :value="n">Lv.{{ n }}</option>
        </select>
      </label>
    </div>
    <div class="scroll canvas">
      <p v-if="issue || warning" role="alert">{{ issue || warning }}</p>
      <p v-if="strategyIssue" role="alert">{{ strategyIssue }}</p>
      <p v-if="levelIssue" role="alert">{{ levelIssue }}</p>
      <p v-if="message && !bookOpen" role="status">{{ message }}</p>
      <p v-if="!crops.length">当前游戏资料中没有果王记录</p>
      <p v-else-if="missingLevels && !busy" role="status">{{ session && pending && !snapshot ? '正在核对培育数据…' : missingLevels }}</p>
      <p v-else-if="!selected.size">在果王图鉴中勾选想培养的果王</p>
      <div v-else-if="activeFarm" class="canvas">
        <FruitPlans :selected="selected" :farm="activeFarm" :example="!uid||!!warning" :rules="rules"
          :mode="strategy" @choose="chooseStrategy" :visible="visible && !bookOpen && !busy && !resetting"
          :quiet="!!strategyIssue || (!farm && (!!message||!!session||!uid||!!warning))" @notice="show" />
      </div>
    </div>
    <dialog ref="dialog" aria-labelledby="king-title" @cancel.prevent="close">
      <div class="bar">
        <strong id="king-title">果王图鉴</strong>
        <span>已选 {{ selected.size }} / {{ all.length }}</span>
        <button class="auto" role="switch" :aria-checked="autoActive" :disabled="busy || !autoAvailable"
          :title="session ? '背包更新时自动同步缺少的果王' : '开启增强后可用'" @click="toggleAuto">自动同步<span /></button>
        <button class="soft" @click="close">关闭</button>
      </div>
      <div v-if="rules.level===13" class="conditions">
        <select aria-label="连续普通果王" :disabled="busy || resetting" :value="rules.streak??''" @change="changeRule('streak',$event)">
          <option value="">连出普通王未知</option>
          <option v-for="(pct,i) in [10,20,50,60,100]" :key="i" :value="i">连普 {{ i }} · 焕彩 {{pct}}%</option>
        </select>
        <small>出焕彩后选 0</small>
      </div>
      <div class="actions">
        <button class="primary" :disabled="busy || !uid || resetting" @click="run(false)">同步缺少</button>
        <button class="soft" :disabled="busy || resetting" @click="change(readTargets(crops,null))">格连可购</button>
        <button class="soft" :disabled="busy || resetting" @click="change(new Set(all.map(k => k.id)))">全选</button>
        <button class="soft" :disabled="busy || resetting" @click="change(new Set())">清空</button>
      </div>
      <small>{{ !uid ? '未绑定手账，选择仅在本页有效' : session ? '按背包果王株或果实同步，仅限格连可购品种' : '手账仅同步格连可购项，自动同步需开启增强' }}</small>
      <p v-if="message || issue || autoIssue" role="status">{{ [message,issue,autoIssue].filter(Boolean).join(' · ') }}</p>
      <div class="scroll book">
        <section v-for="crop in crops" :key="crop.id">
          <div class="bar">
            <strong>{{ crop.name }}</strong>
            <small>{{ crop.days }} 日熟{{ crop.sold ? '' : ' · 非格连' }}</small>
            <button :aria-label="crop.name + '整组切换'" :disabled="busy || resetting" @click="toggle(crop.kings)">
              {{ crop.kings.every(k => selected.has(k.id)) ? '取消整组' : '整组选中' }}
            </button>
          </div>
          <div class="kings">
            <label v-for="k in crop.kings" :key="k.id" :class="{selected:selected.has(k.id)}" :title="k.name">
              <input type="checkbox" :aria-label="k.name" :checked="selected.has(k.id)" :disabled="busy || resetting" @change="toggle([k])" />
              <img v-if="k.icon" :src="k.icon" alt="" loading="lazy" draggable="false" />
              <span>{{ k.label }}</span>
            </label>
          </div>
        </section>
      </div>
    </dialog>
  </section>
</template>

<style scoped>
.browse .fruit { min-height:0; flex:1 1 0; display:flex; flex-direction:column; font-size:13px }
.bar,.actions { flex:none }
.bar,.actions { display:flex; gap:6px; align-items:center }
.bar { margin-bottom:6px }
.bar span { flex:1; color:var(--ink-2); font-variant-numeric:tabular-nums }
.bar b { color:var(--green-dark); font-size:16px }
.primary { background:var(--yellow); color:#493c2e }
.primary:hover:enabled { background:var(--yellow-hover); color:#493c2e }
.scroll { min-height:0; overflow:auto; padding:0 2px 5px; overflow-wrap:anywhere }
.canvas { flex:1 1 0; display:flex; flex-direction:column; min-height:0 }
p { color:var(--gold); margin:3px 0; user-select:text }
dialog { width:min(460px,94%); height:min(660px,92%); padding:12px; border:1px solid var(--line-strong); background:var(--paper-card); color:var(--ink); border-radius:16px; overflow-wrap:anywhere }
dialog[open] { display:flex; flex-direction:column; gap:5px }
dialog::backdrop { background:#17203370 }
#king-title { font-size:16px }
.auto { display:flex; align-items:center; gap:4px; padding:0 3px; font-size:12px }
.auto span { background:var(--line-strong); border-radius:16px; width:32px; padding:3px }
.auto span::after { content:''; display:block; border-radius:50%; background:white; width:12px; height:12px }
.auto[aria-checked=true] span { background:var(--blue-book) }
.auto[aria-checked=true] span::after { transform:translateX(14px) }
.conditions { display:flex; align-items:center; gap:6px; margin-bottom:6px }
.levels { flex:none; gap:10px }
.levels label { display:flex; align-items:center; gap:4px; flex:1; min-width:0; white-space:nowrap }
.levels label:first-child { flex:1.15 }
.conditions select { flex:1; width:0; padding:3px; background:var(--paper-card); color:var(--ink); font-size:12px; border-radius:6px; border:1px solid var(--line-strong) }
.actions button { flex:1 0 auto; padding:0 5px }
.book { border-top:1px solid var(--line-strong) }
.book section { padding:5px 0 }
.book .bar { margin:0 }
.book button { margin-left:auto; color:var(--blue-ink); font-size:12px; padding:0 4px }
.kings { display:grid; grid-template-columns:repeat(5,minmax(0,1fr)); gap:5px }
.kings label { position:relative; display:grid; justify-items:center; align-content:end; cursor:pointer; border-radius:10px; background:var(--paper-warm); padding:5px 0 3px; font-size:12px; border:1px solid transparent }
.kings label.selected { background:var(--green-soft); color:var(--green-dark); border-color:color-mix(in srgb,var(--green) 45%,transparent) }
.kings input { position:absolute; left:2px; top:2px; margin:0; accent-color:var(--green-dark); cursor:pointer }
.kings img { width:34px; height:34px; object-fit:contain }
</style>
