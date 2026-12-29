import test from 'node:test'
import assert from 'node:assert/strict'
import { effectScope, nextTick, proxyRefs, shallowReactive } from 'vue'
import { decodeBackup } from '../offline/lib/journal-backup.ts'
import { useQqGroup } from '../src/qq-group.ts'
import { enhancedNotices } from '../src/enhanced-notice.ts'
import { saveProfile } from '../src/shop-publish.ts'

const profile = { uid: '001234567', nick: '测试名', starCode: 'TEST0001', reviewed: true, recognizedNick: '识别值' }
const prefs = 'xingjian.toolbox.enhanced.qq.v1'
const code = { code: '0042', expires_in: 1800 }
function setup(t, overrides = {}) {
  const db = new Map(), messages = [], events = [], requests = [], sends = []
  globalThis.window = Object.assign(new EventTarget(), {
    __TAURI_INTERNALS__: {
      async invoke(command, args) {
        assert.equal(command, 'journal_event')
        events.push(args)
      },
    },
  })
  globalThis.isTauri = true
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: {
    getItem: k => db.get(k) ?? null, setItem: (k, v) => db.set(k, v), removeItem: k => db.delete(k),
  } })
  saveProfile(profile)
  let now = 1800000000000
  t.mock.method(Date, 'now', () => now)
  const state = shallowReactive({
    session: 3, deadline: null, canShare: true, resetting: false, marks: { 'creatures:41001': 4 },
  })
  const scope = effectScope()
  const options = {
    session: () => state.session, deadline: () => state.deadline, marks: () => state.marks,
    gameRecord: () => state.gameRecord,
    canShare: () => state.canShare, resetting: () => state.resetting,
    show: enhancedNotices(async message => { messages.push(message); return 'accepted' }).show,
    bind: async args => { requests.push(args); return code },
    items: [{ key:'creatures:41001', kind:'creatures', name:'三色锦鲤', id:'41001', max:4 }],
    verify: async () => ({offline:false,expires_in:86400}),
    accounts: async () => [],
    cancelBind: async () => {},
    preview: async () => snapshot(),
    sync: async () => {},
    notify: async args => { sends.push(args) },
    ...overrides,
  }
  const create = () => scope.run(() => proxyRefs(useQqGroup(options)))
  const qq = create()
  async function bind() {
    qq.open()
    await qq.issue()
    await qq.verify()
  }
  function start() { state.deadline = now + 60000 }
  function elapse() { now += 60000; return now }
  t.after(() => {
    scope.stop()
    delete globalThis.isTauri
    delete globalThis.window
    delete globalThis.localStorage
  })
  return { qq, requests, sends, events, messages, state, db, create, bind, start, elapse, options }
}


function snapshot(marks={}, nickname=profile.nick) {
  return {ok:true, revision:'a'.repeat(64), profile:{uid:profile.uid, nickname, starCode:profile.starCode}, marks}
}

test('个人 B 使用已核实的 A，候选去重逐个验证，B 的资料不能预览或上传给 A',async t=>{
  const checks=[], requests=[]
  const other='001234568', revoked='001234569'
  const {qq,create,events}=setup(t,{
    accounts:async({exclude})=>{
      assert.deepEqual(exclude,[other])
      return [other,'000000000',revoked,revoked,profile.uid]
    },
    verify:async({uid})=>{
      checks.push(uid)
      if(uid===profile.uid)return {offline:true,expires_in:3600}
      throw uid===other?'unbound':'invalid_binding'
    },
    preview:async args=>requests.push(args),sync:async args=>requests.push(args),
  })
  saveProfile({...profile,uid:other})
  const app=create()
  await app.start()
  assert.equal(qq.binding,undefined)
  assert.deepEqual(checks,[other,revoked,profile.uid])
  assert.equal(app.verified(),profile.uid)
  assert.equal(app.binding.offline,true)
  await app.compare()
  await app.sync()
  assert.deepEqual(requests,[])
  assert.ok(events.some(x=>x.action==='enhanced_qq_fallback'))
  assert.doesNotMatch(JSON.stringify(events),/00123456|TEST0001/)
  await app.verify()
  assert.equal(checks.length,4)
  assert.equal(checks.at(-1),profile.uid)
})

test('当前绑定被撤销时改用另一份真实凭据，无可用候选后关闭，清空个人 UID 不能继续使用',async t=>{
  const other='001234568'
  const good=new Set([profile.uid,other])
  const {qq}=setup(t,{accounts:async()=>[profile.uid,other],verify:async({uid})=>{
    if(!good.has(uid))throw 'invalid_binding'
    return {offline:false,expires_in:3600}
  }})
  await qq.start()
  assert.equal(qq.verified(),profile.uid)
  good.delete(profile.uid)
  await qq.verify()
  assert.equal(qq.verified(),other)
  good.clear()
  await qq.verify()
  assert.equal(qq.verified(),'')
  good.add(other)
  await qq.verify()
  saveProfile({...profile,uid:''})
  window.dispatchEvent(new Event('shop-profile'))
  assert.equal(qq.binding,undefined)
})

test('重新申请失败恢复原有设备资格，不能把其他账号当成新认领成功',async t=>{
  const {qq,options,messages}=setup(t,{accounts:async()=>[profile.uid]})
  await qq.start()
  options.verify=async({uid})=>{
    if(uid!==profile.uid)throw 'unbound'
    return {offline:false,expires_in:300}
  }
  saveProfile({...profile,uid:'001234568'})
  window.dispatchEvent(new Event('shop-profile'))
  options.bind=async()=>{throw 'network'}
  qq.open()
  await qq.issue()
  assert.equal(qq.verified(),profile.uid)
  assert.match(qq.status,/无法连接/)
  assert.ok(!messages.some(x=>x.message?.includes('已核实 QQ 群绑定')))
})

test('实测分数单独变化也要确认，原始字段随同一份手账提交，不能跨 UID 或覆盖缺项', async t => {
  const sent = []
  const { qq, bind, state, options, events } = setup(t, { sync: async args => sent.push(args) })
  await bind()
  const record = { uid:profile.uid, extras:{score:0, outfitIds:['81','82'],groups:{titles:['25','90'],avatars:['5']}} }
  state.gameRecord = record
  options.preview = async () => ({ ...snapshot(state.marks), extras:{...record.extras,score:13579} })
  await qq.compare()
  assert.equal(qq.comparison.total,1)
  assert.equal(qq.comparison.extras.score,0)
  assert.equal(qq.comparison.extras.previousScore,13579)
  assert.equal(sent.length,0)
  qq.cancelComparison()
  await qq.sync()
  assert.equal(sent.length,0)
  await qq.compare()
  state.gameRecord = structuredClone(record)
  await qq.sync()
  assert.match(qq.status,/变化/)
  assert.equal(sent.length,0)
  await qq.compare()
  await qq.sync()
  assert.deepEqual(sent[0].extras,record.extras)
  assert.deepEqual((await decodeBackup(sent[0].token)).creatureStars,{'41001':4})
  options.preview = async () => ({ ...snapshot(state.marks), extras:record.extras })
  await qq.compare()
  assert.equal(qq.comparison,undefined)
  assert.match(qq.status,/一致/)
  state.gameRecord = { uid:'999999999',extras:record.extras }
  options.preview = async () => ({ ...snapshot({}), extras:record.extras })
  await qq.compare()
  assert.equal(qq.comparison.extras.count,0)
  await qq.sync()
  assert.equal(Object.hasOwn(sent[1],'extras'),false)
  assert.doesNotMatch(JSON.stringify(events),/13579|001234567|titles|avatars|41001/)
})

test('旧版 Bot 无法接收收藏记录时停止，分组变更和范围变化单独可见', async t => {
  const { qq, bind, state, options } = setup(t)
  await bind()
  state.gameRecord = {uid:profile.uid,extras:{outfitIds:['4','5'],groups:{suites:['1','2'],'design-cards':['111']}}}
  await qq.compare()
  assert.equal(qq.comparison,undefined)
  assert.match(qq.status,/重启 Bot/)
  options.preview = async () => ({...snapshot(state.marks), extras:{score:45, outfitIds:['4','7'],groups:{suites:['2','3']}}})
  await qq.compare()
  const {extras,added,total}=qq.comparison
  assert.equal(added,2)
  assert.equal(total,3)
  assert.equal(extras.outfitChanged,true)
  assert.deepEqual(extras.next.groups.suites,['1','2','3'])
  assert.equal(extras.next.score,45)
})

test('绑定仅提交 UID，不依赖增强会话与手账，不从旧偏好或手动确认解锁', async t => {
  const { qq, options, requests, state, db, messages, events, create } = setup(t)
  state.session = 0
  state.canShare = false
  db.set(prefs, JSON.stringify({uid:profile.uid, fertilizer:true}))
  assert.equal(create().binding, undefined)
  qq.open()
  assert.deepEqual(qq.draft, { uid: profile.uid })
  await Promise.all([qq.issue(), qq.issue()])
  assert.deepEqual(requests, [{ uid: profile.uid }])
  assert.equal(qq.command, '/xgbd 0042')
  let copied
  Object.defineProperty(navigator, 'clipboard', { configurable:true, value:{ writeText(text) { copied = text } } })
  t.after(() => { delete navigator.clipboard })
  await qq.copy()
  assert.equal(copied, qq.command)
  options.verify = async () => { throw 'pending' }
  await qq.verify()
  assert.equal(qq.binding, undefined)
  options.verify = async () => ({offline:false,expires_in:86400})
  await qq.verify()
  assert.equal(qq.command, '')
  assert.equal(qq.binding.uid, profile.uid)
  assert.equal(qq.binding.fertilizer, true)
  assert.equal(state.session, 0)
  assert.ok(messages.every(x => x.feature === 'qq'))
  assert.ok(messages.some(x => x.progress))
  assert.doesNotMatch(JSON.stringify([messages, events]), /001234567|测试名|识别值|TEST0001|0042|xgbd|41001|token/)
  const steps=events.filter(e=>e.action.startsWith('enhanced_qq_'))
  assert.ok(steps.some(x=>x.action==='enhanced_qq_verified'))
  assert.ok(steps.every(x=>x.runId===steps[0].runId))
})

test('绑定校验限制九位 UID，旧账号或取消后的回执失效，用户可重新申请',async t=>{
  const {qq, options, requests}=setup(t)
  for (const uid of ['', '000000000','01234567','0123456789','１２３４５６７８９']) {
    saveProfile({ ...profile, uid })
    qq.open()
    assert.equal(qq.draft, undefined)
    assert.match(qq.status, /9 位/)
  }
  assert.equal(requests.length,0)
  saveProfile(profile)
  qq.open()
  const late = Promise.withResolvers()
  let cancelled
  options.cancelBind=async args=>{ cancelled=args }
  options.verify=async ()=>{ throw 'unbound' }
  options.bind=()=>late.promise
  const request=qq.issue()
  await qq.cancel()
  assert.deepEqual(cancelled,{ uid:profile.uid })
  qq.open()
  late.resolve(code)
  await request
  assert.equal(qq.command,'')
  assert.equal(qq.binding,undefined)
  options.bind=async()=>{throw 'private-server-info'}
  await qq.issue()
  assert.match(qq.status,/有效回执/)
  assert.doesNotMatch(qq.status,/private-server-info/)
})

test('设备凭据最长离线24小时，超时即失效，明确拒绝时立即撤销',async t=>{
  const {qq,options,elapse}=setup(t,{verify:async()=>({offline:true,expires_in:60})})
  await qq.start()
  assert.equal(qq.binding.offline,true)
  assert.equal(qq.verified(),profile.uid)
  elapse()
  assert.equal(qq.verified(),'')
  options.verify=async()=>({offline:true,expires_in:86401})
  await qq.verify()
  assert.equal(qq.binding,undefined)
  options.verify=async()=>({offline:false,expires_in:86400})
  await qq.verify()
  assert.equal(qq.verified(),profile.uid)
  options.verify=async()=>{throw 'invalid_binding'}
  await qq.verify()
  assert.equal(qq.binding,undefined)
  assert.match(qq.status,/失效/)
})

test('认领轮询自动验证，过期、换号和撤销后不再处理旧状态',async t=>{
  t.mock.timers.enable({apis:['setTimeout']})
  const {qq,options,elapse}=setup(t)
  qq.open()
  await qq.issue()
  t.mock.timers.tick(2500)
  await nextTick()
  await nextTick()
  assert.equal(qq.binding.uid,profile.uid)
  let abandoned
  options.cancelBind=async args=>{ abandoned=args }
  qq.open()
  await qq.issue()
  options.verify=async()=>{ throw 'pending' }
  for(let i=0;i<30;i++)elapse()
  t.mock.timers.tick(1800000)
  await nextTick()
  assert.equal(qq.binding,undefined)
  assert.equal(qq.draft,undefined)
  assert.deepEqual(abandoned,{uid:profile.uid})
  const late=Promise.withResolvers()
  options.verify=()=>late.promise
  const request=qq.verify()
  saveProfile({...profile,uid:'001234568'})
  window.dispatchEvent(new Event('shop-profile'))
  late.resolve({offline:false,expires_in:86400})
  await request
  assert.equal(qq.binding,undefined)
})

test('同步到 Bot 先预览全部差异，确认后按已核实的修订及本机 v6 发出一次',async t=>{
  const sent=[]
  const {qq,bind,state,events,messages,options}=setup(t,{
    preview:async()=>snapshot({'creatures:41001':4,'furniture:501':1,'achievements:1':2},'旧昵称'),
    sync:async args=>sent.push(args),
  })
  await bind()
  state.marks={'creatures:41001':1}
  await qq.compare()
  assert.equal(sent.length,0)
  assert.equal(qq.comparison.lowered,1)
  assert.equal(qq.comparison.cleared,2)
  assert.equal(qq.comparison.identity[0].from,'旧昵称')
  assert.ok(qq.comparison.changes.some(x=>x.from==='焕彩' && x.to==='1 星' && x.loss))
  await Promise.all([qq.sync(),qq.sync()])
  assert.equal(sent.length,1)
  assert.equal(sent[0].revision,'a'.repeat(64))
  const decoded=await decodeBackup(sent[0].token)
  assert.equal(decoded.creatureStars['41001'],1)
  assert.equal(decoded.profile.uid,profile.uid)
  assert.match(qq.status,/确认同步/)
  state.marks={}
  await qq.compare()
  assert.equal(qq.comparison.cleared,3)
  qq.cancelComparison()
  assert.equal(qq.comparison,undefined)
  await qq.sync()
  assert.equal(sent.length,1)
  options.preview=async()=>snapshot({})
  await qq.compare()
  assert.match(qq.status,/一致/)
  assert.equal(qq.comparison,undefined)
  assert.doesNotMatch(JSON.stringify([messages,events]),/旧昵称|001234567|测试名|TEST0001|41001|token/)
})

test('手账、名片或账号变化即中止，Bot 冲突必须重新预览，异常结果不提交',async t=>{
  let sent=0
  const {qq,bind,state,options}=setup(t,{sync:async()=>{sent++;throw 'conflict'}})
  await bind()
  await qq.compare()
  state.marks={}
  await qq.sync()
  assert.match(qq.status,/变化/)
  state.marks={'creatures:41001':3}
  await qq.compare()
  saveProfile({...profile,nick:'改名'})
  await qq.sync()
  assert.match(qq.status,/变化/)
  assert.equal(sent,0)
  await qq.compare()
  await qq.sync()
  await qq.sync()
  assert.equal(sent,1)
  assert.match(qq.status,/重新对比/)
  options.preview=async()=>({...snapshot({}),revision:''})
  await qq.compare()
  assert.equal(qq.comparison,undefined)
  options.preview=async()=>snapshot({'furniture:1':'1'})
  await qq.compare()
  assert.equal(qq.comparison,undefined)
  options.preview=async()=>snapshot({})
  await qq.compare()
  state.session=0
  assert.equal(qq.comparison,undefined)
  await qq.sync()
  assert.equal(sent,1)
})
test('群肥料提醒首次默认开启，总开关关闭时不发送，手动关闭后重启保留', async t => {
  const { qq, state, bind, start, elapse, sends, create, db, events } = setup(t)
  state.session = 0
  await bind()
  assert.equal(qq.binding.fertilizer, true)
  start()
  await qq.due(elapse())
  assert.equal(sends.length, 0)
  state.session = 3
  start()
  await qq.due(elapse())
  assert.equal(sends.length, 1)
  qq.toggle()
  const next = create()
  await next.start()
  assert.equal(next.binding.fertilizer, false)
  start()
  await next.due(elapse())
  assert.equal(sends.length, 1)
  assert.equal(JSON.parse(db.get(prefs)).fertilizer, false)
  assert.ok(events.some(e => e.action === 'enhanced_qq_on'))
  assert.ok(events.some(e => e.action === 'enhanced_qq_off'))
})

test('群提醒偏好损坏时不自动发送，不覆盖旧记录', async t => {
  const { qq, bind, start, elapse, sends, db, events } = setup(t)
  db.set(prefs, '{')
  await bind()
  assert.equal(qq.binding.fertilizer, false)
  assert.match(qq.status, /已暂停/)
  start()
  await qq.due(elapse())
  assert.equal(sends.length, 0)
  assert.equal(db.get(prefs), '{')
  assert.ok(events.some(e => e.action === 'enhanced_qq_storage'))
})

test('提醒期间撤销权限，立即收起功能并用失效提示替换发送中', async t => {
  const { qq, bind, start, elapse, events } = setup(t, { notify: async () => { throw 'invalid_binding' } })
  await bind()
  start()
  await qq.due(elapse())
  assert.equal(qq.binding, undefined)
  assert.match(qq.status, /失效/)
  assert.equal(events.at(-1).action, 'enhanced_qq_invalid_binding')
})

test('肥料到期只发送一次，提前、过时、取消、停用和重新开启都不补发', async t => {
  const { qq, state, bind, start, elapse, sends } = setup(t)
  await bind()
  qq.toggle()
  start()
  await qq.due(elapse())
  qq.toggle()
  await qq.due(state.deadline)
  start()
  await qq.due(state.deadline)
  await qq.due(state.deadline - 1)
  state.deadline = null
  await qq.due(elapse())
  start()
  state.session = 0
  await qq.due(elapse())
  state.session = 5
  await qq.due(state.deadline)
  start()
  qq.toggle()
  await qq.due(elapse())
  assert.deepEqual(sends, [])
  start()
  qq.toggle()
  const end = elapse()
  await Promise.all([qq.due(end),qq.due(end)])
  await qq.due(end)
  assert.deepEqual(sends, [{ session:5, uid:'001234567', message:{title:'肥料提醒', lines:[{style:'text',text:'肥料发酵完成了'}]} }])
  assert.match(qq.status, /已发送/)
  assert.equal(state.deadline, end)
})

test('群通知未确认不重试，更换个人 UID 保留设备绑定，已撤销的倒计时不再投递', async t => {
  const { qq, db, options, bind, start, elapse, events, state } = setup(t)
  let calls = 0
  options.notify = async () => { calls++; throw calls === 1 ? 'send_timeout' : 'recipient_unavailable' }
  await bind()
  start()
  await qq.due(elapse())
  await qq.due(state.deadline)
  assert.match(qq.status, /未确认.*\n.*超时/)
  assert.equal(calls,1)
  start()
  await qq.due(elapse())
  assert.equal(calls,2)
  assert.match(qq.status, /重新绑定/)
  assert.ok(!events.some(e => e.action === 'enhanced_qq_sent'))
  start()
  state.deadline = null
  saveProfile({ ...profile, uid:'001234568' })
  window.dispatchEvent(new Event('shop-profile'))
  assert.equal(qq.verified(), profile.uid)
  assert.equal(db.has(prefs), false)
  await qq.due(elapse())
  assert.equal(calls,2)
})

test('异常回执不会生成指令，不会误记绑定成功', async t => {
  const { qq, options } = setup(t)
  for (const reply of [null, { ...code, code: 42 }, { ...code, code:'01 2' }, { ...code, expires_in:0 }]) {
    options.bind = async () => reply
    qq.open()
    await qq.issue()
    assert.equal(qq.command, '')
    assert.match(qq.status, /有效回执/)
    assert.equal(qq.binding, undefined)
  }
})

test('关闭偏好写入失败仍停止发送，更新本机记录中跳过，到期事件监听异常不发送', async t => {
  const { qq, state, bind, start, elapse, sends, events } = setup(t)
  await bind()
  start()
  state.resetting = true
  await qq.due(elapse())
  assert.match(qq.status, /跳过/)
  state.resetting = false
  start()
  const saved = localStorage.setItem
  localStorage.setItem = () => { throw Error() }
  qq.toggle()
  assert.equal(qq.binding.fertilizer, false)
  assert.match(qq.status, /未保存/)
  await qq.due(elapse())
  localStorage.setItem = saved
  qq.toggle()
  start()
  qq.listenerFailed()
  assert.equal(qq.listening, false)
  await qq.due(elapse())
  assert.equal(sends.length,0)
  assert.ok(events.some(e => e.action === 'enhanced_qq_listener_failed'))
})
