import test from 'node:test'
import assert from 'node:assert/strict'
import { missingCreatures, selectedNeedNames, needIssue, needReceipt } from '../src/creature-needs.ts'
import { encodeWebsiteJournal } from '../src/backup.ts'
import { journalEntries } from '../src/catalog-core.ts'
import { items } from '../src/runtime-data.ts'
import { decodeBackup, importLink, importValue, mergeJournalBackup } from '../offline/lib/journal-backup.ts'

const row=(id,name,qualityRank,extra={})=>({kind:'creatures',key:'creatures:'+id,id,name,max:4,qualityRank,...extra})

test('图鉴登记只收录指定品质的未解锁生物，名称去重，同名已有记录不能补登',()=>{
  const index=[row(1,'白',0),row(2,'金甲',3),row(3,'紫鱼',2),row(4,'金甲',3),
    row(5,'金乙',3),row(6,'紫鱼',undefined),row(7,'其他',3,{kind:'other'}),
    row(8,'无图鉴',2,{max:0}),row(9,'额外',3,{outsideCodex:true}),row(10,'未知',undefined)]
  assert.deepEqual(missingCreatures(index,{},3),[index[1],index[4]])
  assert.deepEqual(missingCreatures(index,{},2),[index[2]])
  for(const level of [1,2,3,4]){
    const marks={'creatures:4':level,'creatures:5':0,'creatures:6':level}
    assert.deepEqual(missingCreatures(index,marks,3),[index[4]])
    assert.deepEqual(missingCreatures(index,marks,2),[])
  }
  for(const rank of [2,3]) {
    const names=missingCreatures(items.rows,{},rank).map(item=>item.name)
    assert.ok(names.length>0&&names.length<=256)
    assert.equal(names.length,new Set(names).size)
  }
})

test('勾选仅取本轮卡片，搜索和勾选顺序不会丢掉已选或混入其他条目',()=>{
  const list=[row(1,'甲',3),row(2,'乙',3),row(3,'丙',3),row(4,'丁',3),row(5,'戊',2)]
  const cards=missingCreatures(list,{'creatures:4':1},3)
  assert.deepEqual(selectedNeedNames(cards,new Set()),[])
  assert.deepEqual(selectedNeedNames(cards,new Set(['丙','丁','甲','戊'])),['甲','丙'])
  assert.deepEqual(selectedNeedNames(cards,new Set(['乙'])),['乙'])
  assert.deepEqual(selectedNeedNames(cards,new Set(list.map(item=>item.name))),['甲','乙','丙'])
})

test('已登记不续期，群通知失败与登记结果分开显示，拒绝旧版回执',()=>{
  const ok={ok:true,added:1,skipped:2,invalid:3,confirmation:'sent'}
  assert.equal(needReceipt(ok,6),'新增 1 · 已登记 2（未续期） · 未识别 3\n已在群内确认')
  assert.match(needReceipt({...ok,confirmation:'failed'},6),/登记已保存，群通知发送失败/)
  assert.match(needReceipt({...ok,confirmation:'unknown'},6),/登记已保存，群通知结果未确认/)
  const none={...ok,added:0,confirmation:'none'}
  assert.equal(needReceipt({...none,skipped:0},3),'未识别 3')
  assert.equal(needReceipt({...none,invalid:0},2),'已登记 2（未续期）')
  for(const bad of [undefined,null,{ok:true,added:2,renewed:4,invalid:0},{...ok,ok:false},
    {...ok,confirmation:'none'},{...ok,confirmation:'other'},{...ok,added:0,skipped:3},
    {...ok,added:2},{...ok,added:-1,skipped:4},{...ok,added:1.5,skipped:1.5}])
    assert.throws(()=>needReceipt(bad,6),e=>e==='unknown')
  assert.match(needIssue('unbound').message,/无需开启增强/)
  assert.match(needIssue('timeout').message,/xgtj list/)
  assert.doesNotMatch(needIssue('PRIVATE').message,/PRIVATE/)
})

test('网站链接在片段里传递 v6 手账，不包含本机个人资料或工具设置，原有高星不降级',async()=>{
  assert.equal(await encodeWebsiteJournal({}),undefined)
  assert.equal(await encodeWebsiteJournal({'not-a-key':1}),undefined)
  const marks={'creatures:41001':1,'creatures:41002':4,'cooking:2110024':3,'private:abc':4}
  const token=await encodeWebsiteJournal(marks)
  const url=new URL(importLink(token,true))
  assert.equal(url.origin+url.pathname+url.search,'https://xbgd.pid.im/?import=z')
  assert.equal(importValue(url),token)
  const incoming=await decodeBackup(token)
  assert.equal(incoming.version,6)
  assert.equal(incoming.profile,undefined)
  assert.equal(incoming.craftBag,undefined)
  assert.deepEqual(incoming.creatureStars,{'41001':1,'41002':4})
  assert.deepEqual(incoming.cookingStars,{'2110024':3})
  const result=mergeJournalBackup({collected:{creatures:['41001']},creatureStars:{'41001':3},cookingStars:{}},incoming)
  assert.equal(result.creatureStars['41001'],3)
  assert.equal(result.creatureStars['41002'],4)
  assert.ok(!JSON.stringify(incoming).includes('private'))
  const full=Object.fromEntries(journalEntries().map(x=>[x.key,x.max]))
  const all=await encodeWebsiteJournal(full)
  assert.ok(all.length<30000)
  assert.ok(Object.keys((await decodeBackup(all)).collected).length>=8)
})
