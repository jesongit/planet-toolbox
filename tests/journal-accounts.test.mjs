import test from 'node:test'
import assert from 'node:assert/strict'

const saved = '000000123', visitor = '123'
const profileKey = 'xingjian.toolbox.shop.profile'
const setUid = uid => web.set(profileKey,JSON.stringify({uid,nick:'',starCode:''}))
const web = new Map()
const files = new Map()
const actions = []
const initial = {
  marks:{'creatures:41002':4,'cooking:2110024':3}, fixed:['creatures:41002'], recent:['cooking:2110024'],
  gameRecord:{uid:saved,extras:{score:321,groups:{titles:['9']}}},
}
const item = {key:'creatures:41003',kind:'creatures',name:'虹鳟',max:3}
let hook
Object.defineProperty(globalThis,'localStorage',{configurable:true,value:{
  getItem:key=>web.get(key)??null,setItem:(key,value)=>web.set(key,value),
}})
globalThis.isTauri = true
globalThis.window = {__TAURI_INTERNALS__:{
  async invoke(cmd,args) {
    if(cmd==='island_creatures') return
    if(cmd==='journal_event') {actions.push(args);return}
    await hook?.(cmd,args)
    if(cmd==='read_record') return files.get(args.name)??null
    assert.equal(cmd,'write_record')
    assert.equal(files.get(args.name)??null,args.expected)
    files.set(args.name,args.data)
  },
}}
const {useJournal}=await import('../src/components/useJournal.ts')
const {flushRecords}=await import('../src/records.ts')
const owner = () => JSON.parse(files.get('journal-owner')).uid

test.beforeEach(()=>{
  hook=undefined
  web.clear()
  actions.length=0
  files.clear()
  files.set('journal',JSON.stringify(initial))
  setUid(saved)
})
test.afterEach(async()=>{
  await flushRecords()
  assert.doesNotMatch(JSON.stringify(actions),/000000123|journal-owner|creatures:41003|虹鳟/)
})

test('启动等待身份期间校验本地记录但不开放设置账号，不能把新玩家的记录写入旧手账',async()=>{
  const state=useJournal(()=>{},true)
  assert.equal(await state.ready,true)
  assert.equal(await state.readable(),false)
  assert.equal(await state.currentPlayer(),false)
  assert.equal(state.account.value,undefined)
  assert.equal(await state.record(item,3),false)
  assert.equal(await state.selectPlayer(visitor),true)
  assert.deepEqual(state.marks.value,{})
  assert.equal(files.get('journal'),JSON.stringify(initial))
  const fallback=useJournal(()=>{},true)
  assert.equal(await fallback.ready,true)
  assert.equal(await fallback.selectPlayer(),true)
  assert.deepEqual(fallback.marks.value,initial.marks)
})

test('游戏未启动、进入游戏和玩家确认分开提示，重复探测不重载手账，关闭增强恢复设置账号',async()=>{
  const state=useJournal(()=>{},true)
  await state.ready
  const reads=actions.filter(a=>a.action==='account_load').length
  state.playerWait('missing')
  state.playerWait('missing')
  assert.match(state.accountWarning.value,/未检测到游戏.*关闭增强辅助/)
  assert.equal(actions.filter(a=>a.action==='account_game_missing').length,1)
  assert.equal(actions.filter(a=>a.action==='account_load').length,reads)
  assert.equal(await state.record(item,3),false)
  assert.equal(state.account.value,undefined)
  state.playerWait('world')
  assert.match(state.accountWarning.value,/等待进入游戏/)
  state.playerWait('access')
  assert.match(state.accountWarning.value,/无法读取游戏/)
  assert.ok(await state.selectPlayer(visitor))
  state.playerWait('missing')
  assert.equal(state.accountWarning.value,'')
  assert.equal(state.account.value.uid,visitor)
  await state.selectPlayer('')
  state.playerWait('missing')
  assert.ok(await state.selectPlayer())
  assert.equal(state.account.value.uid,saved)
  assert.equal(state.accountWarning.value,'')
  assert.deepEqual(state.marks.value,initial.marks)
})

test('未设置 UID 时旧记录留在原处，未绑定、非法 UID 和只检测到游戏玩家都不能领取',async()=>{
  web.delete(profileKey)
  const messages=[]
  const state=useJournal(s=>messages.push(s))
  assert.equal(await state.ready,true)
  assert.equal(await state.readable(),false)
  assert.deepEqual(state.marks.value,{})
  assert.equal(await state.record(item,3),false)
  assert.match(messages.at(-1),/填写 UID/)
  await state.toggleFixed(item)
  assert.equal(await state.restore({[item.key]:1},true,()=>true,'auto-unlock'),false)
  assert.equal(await state.selectPlayer(visitor),false)
  setUid('../journal')
  assert.equal(await state.selectPlayer(),false)
  assert.deepEqual([...files.keys()],['journal'])
  setUid(saved)
  state.profileChanged()
  assert.equal(await state.readable(),true)
  assert.equal(owner(),saved)
  assert.deepEqual(state.marks.value,initial.marks)
  assert.equal(files.get('journal'),JSON.stringify(initial))
})

test('旧版同步 A 后个人信息改为 B，初次迁移仍按游戏记录归属 A，B 独立保存',async()=>{
  setUid(visitor)
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  assert.equal(owner(),saved)
  assert.equal(state.account.value.uid,visitor)
  assert.deepEqual(state.marks.value,{})
  assert.equal(state.gameRecord.value,undefined)
  assert.deepEqual(state.fixed.value,[])
  assert.deepEqual(state.recent.value,[])
  assert.ok(await state.record(item,2))
  assert.equal(files.get('journal'),JSON.stringify(initial))
  assert.deepEqual(JSON.parse(files.get('journal-'+visitor)).marks,{[item.key]:2})
  assert.ok(await state.selectPlayer(saved))
  assert.deepEqual(state.marks.value,initial.marks)
  assert.deepEqual(state.gameRecord.value,initial.gameRecord)
  assert.deepEqual(state.fixed.value,initial.fixed)
  assert.deepEqual(state.recent.value,initial.recent)
  assert.equal(JSON.parse(web.get(profileKey)).uid,visitor)
  const reopened=useJournal(()=>{})
  assert.ok(await reopened.ready)
  assert.deepEqual(reopened.marks.value,{[item.key]:2})
  assert.equal(owner(),saved)
})

test('无游戏账号信息的旧手账仍归首次填写的个人 UID',async()=>{
  const raw=JSON.stringify({...initial,gameRecord:undefined})
  files.set('journal',raw)
  setUid(visitor)
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  assert.equal(owner(),visitor)
  assert.deepEqual(state.marks.value,initial.marks)
  assert.equal(files.get('journal'),raw)
})

test('已登记归属与旧游戏记录冲突时不能重写归属或另建空手账',async()=>{
  files.set('journal-owner',JSON.stringify({uid:visitor}))
  const before=new Map(files)
  for(const uid of [saved,visitor]){
    setUid(uid)
    const state=useJournal(()=>{})
    assert.equal(await state.ready,false)
    assert.equal(await state.readable(),false)
    assert.match(state.warning.value,/暂停写入/)
    assert.equal(await state.record(item,1),false)
    assert.deepEqual(files,before)
  }
})

test('分账号手账中的游戏 UID 与文件不符时，保留原件并阻止写入',async()=>{
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  files.set('journal-'+visitor,JSON.stringify(initial))
  const before=new Map(files)
  assert.equal(await state.selectPlayer(visitor),false)
  assert.equal(await state.record(item,1),false)
  assert.deepEqual(files,before)
  assert.ok(await state.selectPlayer(saved))
})

test('换号、回到绑定账号及重启后，图鉴、星级、额外收藏、固定和最近查看各自保留',async()=>{
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  assert.deepEqual(state.gameRecord.value,initial.gameRecord)
  assert.equal(await state.selectPlayer(''),false)
  assert.equal(await state.record(item,1),false)
  assert.equal(await state.selectPlayer(visitor),true)
  assert.deepEqual(state.marks.value,{})
  assert.equal(state.gameRecord.value,undefined)
  assert.deepEqual(state.fixed.value,[])
  assert.deepEqual(state.recent.value,[])
  assert.equal(await state.record(item,2),true)
  await state.toggleFixed(item)
  assert.equal(await state.restore(initial.marks,true,()=>true,'uid-sync'),false)
  await assert.rejects(state.applyGame({profile:{uid:saved},previous:{uid:saved}},()=>true),/账号不一致/)
  assert.equal(JSON.parse(web.get(profileKey)).uid,saved)
  assert.ok(await state.selectPlayer())
  assert.deepEqual(state.marks.value,initial.marks)
  assert.deepEqual(state.gameRecord.value,initial.gameRecord)
  assert.equal(files.get('journal'),JSON.stringify(initial))
  setUid(visitor)
  const reopened=useJournal(()=>{})
  assert.ok(await reopened.ready)
  assert.equal(owner(),saved)
  assert.deepEqual(reopened.marks.value,{[item.key]:2})
  assert.deepEqual(reopened.fixed.value,[item.key])
  assert.deepEqual(reopened.recent.value,[item.key])
  assert.equal(reopened.gameRecord.value,undefined)
  assert.equal(files.has('journal-'+saved),false)
})

test('增强等待时阻止覆盖设置，写入前识别换号停止手动及自动录入，关闭后恢复单账号',async()=>{
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  assert.ok(state.mayRecordProfile(visitor))
  await state.selectPlayer('')
  assert.equal(state.mayRecordProfile(visitor),false)
  let same=true
  assert.ok(await state.selectPlayer(visitor, async()=>same))
  assert.equal(state.mayRecordProfile(visitor),false)
  assert.ok(await state.record(item,1))
  same=false
  assert.equal(await state.record(item,2),false)
  assert.equal(await state.restore({[item.key]:2},true,()=>true,'manual-capture'),false)
  assert.equal(await state.restore({[item.key]:3},true,()=>true,'auto-unlock'),false)
  assert.equal(state.marks.value[item.key],1)
  setUid('999')
  state.profileChanged()
  assert.ok(await state.readable())
  assert.equal(state.account.value.uid,visitor)
  assert.equal(await state.currentPlayer(),false)
  assert.ok(await state.selectPlayer())
  assert.equal(state.account.value.uid,'999')
  assert.equal(await state.currentPlayer(),true)
})

test('B 从游戏同步名片和额外记录原子写入 B，A 的名片和手账原样保留',async()=>{
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  const original=web.get(profileKey)
  assert.ok(await state.selectPlayer(visitor))
  const profile={uid:visitor,nick:'旅行者',starCode:'TEST0002'}
  const draft={previous:state.journalProfile(),profile,marks:state.marks.value,identity:[{}],
    next:{[item.key]:3},extras:{next:{score:4321}}}
  assert.deepEqual(draft.previous,{uid:visitor,nick:'',starCode:''})
  hook=async(cmd,args)=>{if(cmd==='write_record'&&args.name==='journal-'+visitor)throw Error('disk')}
  await assert.rejects(state.applyGame(draft,()=>true),/同步保存失败/)
  assert.deepEqual(state.journalProfile(),draft.previous)
  hook=undefined
  await state.applyGame(draft,()=>true)
  assert.deepEqual(state.gameRecord.value,{uid:visitor,extras:{score:4321}})
  assert.equal(state.marks.value[item.key],3)
  assert.equal(web.get(profileKey),original)
  assert.equal(files.get('journal'),JSON.stringify(initial))
  await state.selectPlayer(saved)
  assert.equal(state.journalProfile().uid,saved)
  await state.selectPlayer(visitor)
  assert.equal(state.journalProfile().starCode,profile.starCode)
  await state.prepareReset(()=>true,async()=>{}).confirm(true)
  assert.equal(state.journalProfile().nick,profile.nick)
  assert.equal(web.get(profileKey),original)
})

test('独立名片归属错误或格式损坏时保护原件并暂停录入',async()=>{
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  for(const [uid,accountProfile] of [['123',{uid:saved,nick:'',starCode:''}],['321',{uid:'321',nick:3,starCode:''}]]){
    const raw=JSON.stringify({...initial,accountProfile})
    files.set('journal-'+uid,raw)
    assert.equal(await state.selectPlayer(uid),false)
    assert.equal(await state.record(item,1),false)
    assert.equal(files.get('journal-'+uid),raw)
  }
})

test('已经提交的写入只能完成在原账号，旧队列及 A→B→A 前的重置确认不得生效',async()=>{
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  const reset=state.prepareReset(()=>true,async()=>{})
  const gate=Promise.withResolvers(), entered=Promise.withResolvers()
  hook=async(cmd,args)=>{
    if(cmd==='write_record'&&args.name==='journal'){
      entered.resolve()
      await gate.promise
    }
  }
  const first=state.record(item,1)
  await entered.promise
  const later=state.record(item,3)
  assert.ok(await state.selectPlayer(visitor))
  gate.resolve()
  assert.equal(await first,false)
  assert.equal(await later,false)
  assert.deepEqual(state.marks.value,{})
  assert.ok(await state.selectPlayer())
  assert.equal(state.marks.value[item.key],1)
  await assert.rejects(reset.confirm(false),/变化/)
  assert.equal(files.has('journal-'+visitor),false)
})

test('迟到的账号读取不得改变当前手账，坏文件不能被清空或回退到原账号',async()=>{
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  const gate=Promise.withResolvers(), entered=Promise.withResolvers()
  hook=async(cmd,args)=>{
    if(cmd==='read_record'&&args.name==='journal-'+visitor){
      entered.resolve()
      await gate.promise
    }
  }
  const stale=state.selectPlayer(visitor)
  await entered.promise
  assert.ok(await state.selectPlayer())
  gate.resolve()
  assert.equal(await stale,false)
  assert.deepEqual(state.marks.value,initial.marks)
  files.set('journal-456','{bad')
  assert.equal(await state.selectPlayer('456'),false)
  assert.match(state.warning.value,/暂停写入/)
  assert.equal(await state.record(item,1),false)
  assert.equal(files.get('journal-456'),'{bad')
  assert.equal(files.get('journal'),JSON.stringify(initial))
  assert.ok(await state.selectPlayer())
})

test('迁移归属写入失败或归属记录丢失时保护原始文件，不能拿空进度覆盖',async()=>{
  hook=async(cmd,args)=>{if(cmd==='write_record'&&args.name==='journal-owner')throw Error('disk')}
  const blocked=useJournal(()=>{})
  assert.equal(await blocked.ready,false)
  assert.equal(await blocked.record(item,1),false)
  hook=undefined
  const retry=useJournal(()=>{})
  assert.ok(await retry.ready)
  assert.equal(owner(),saved)
  files.delete('journal-owner')
  setUid(visitor)
  const lost=useJournal(()=>{})
  assert.equal(await lost.ready,false)
  assert.equal(await lost.record(item,1),false)
  assert.equal(files.has('journal-owner'),false)
  assert.equal(files.get('journal'),JSON.stringify(initial))
})

test('重置当前账号全部内容时保留另外一个账号的所有原记录',async()=>{
  const state=useJournal(()=>{})
  assert.ok(await state.ready)
  assert.ok(await state.selectPlayer(visitor))
  const scope=state.account.value
  assert.ok(await state.record(item,1))
  await scope.daily.update(d=>({...d,done:d.visible.slice(0,1)}))
  await scope.reminder.update(()=>({deadline:Date.now()+60000,recent:[1]}))
  await state.prepareReset(()=>true,async()=>{}).confirm(true)
  assert.deepEqual(state.marks.value,{})
  assert.deepEqual(scope.daily.read().done,[])
  assert.equal(scope.reminder.read().deadline,null)
  assert.equal(files.get('journal'),JSON.stringify(initial))
  assert.equal(files.has('daily'),false)
  assert.equal(files.has('reminder'),false)
  assert.equal(owner(),saved)
})
