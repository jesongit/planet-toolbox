import test from 'node:test'
import assert from 'node:assert/strict'
import { inventoryNames, inventoryRows, filterInventory } from '../src/enhanced-inventory.ts'
import { enhancedNotices } from '../src/enhanced-notice.ts'

const player = '001234567'
test('背包按物品编号查名，种子、植株、果实、配方和成品分开，冲突留空', () => {
  const names = inventoryNames({
    'plants/crops.json': [{ id:1, name:'作物种子' }],
    'plants/variants.json': [{ id:2, name:'作物株', seedId:1, fruitId:3, fruitName:'作物' }],
    'cooking/recipes.json': [{ id:4, itemName:'菜谱', productId:5, name:'菜肴' }],
    'items/furniture.json': [{ id:6, name:'桌子', cardId:7, cardName:'创想卡' }],
    'items/materials.json': [{ id:8, name:'材料' }, { id:8, name:'其他' }, { id:900001, name:'新名称' }],
  })
  assert.deepEqual([1,2,3,4,5,6,7,8].map(id=>names.get(id)), ['作物种子','作物株','作物','菜谱','菜肴','桌子','创想卡',''])
  assert.equal(names.get(900001),'新名称')
  assert.equal(names.get(900004),'漂流星')
  assert.equal(inventoryNames({}).get(900001),'飞流星')
})
test('名称相近或相同的物品不混计，缺名保留编号，排序不改原数据', () => {
  const names = new Map([[1,'飞流星'],[2,'漂流星'],[3,'漂流星']])
  const rows = inventoryRows({player,items:[[1,2],[2,6],[3,3],[45,1]]},player,names)
  assert.deepEqual(filterInventory(rows,' 飞流星 ',false).map(x=>x.count),[2])
  assert.deepEqual(filterInventory(rows,'流星',true).map(x=>x.id),[2,3,1])
  assert.deepEqual(filterInventory(rows,'45',true),[{id:45,name:'',count:1}])
  assert.deepEqual(rows.map(x=>x.id),[1,2,3,45])
})
test('换号、重复编号、空白或残缺响应均不展示部分结果', () => {
  assert.throws(()=>inventoryRows({player:'1234567',items:[[1,2]]},player,new Map()),e=>e==='account_changed')
  for (const items of [null,[],[[1,1],[1,2]],[[2,1],null],[[1,0]],[[1,1.2]],[[0,1]],[[2,2**32]],[[2]],[[2,'1']]])
    assert.throws(()=>inventoryRows({player,items},player,new Map()),e=>e==='incomplete')
})
test('背包浮窗只发送状态，排队与失败使用固定诊断事件', async () => {
  const events=[], sent=[]
  const {show}=enhancedNotices(async n=>{sent.push(n);return n.progress?'deferred':'failed'})
  show(e=>events.push(e),'inventory','正在读取背包',true)
  show(e=>events.push(e),'inventory','读取未完成')
  await Promise.resolve()
  assert.deepEqual(sent.map(n=>[n.feature,n.progress]),[['inventory',true],['inventory',false]])
  assert.deepEqual(events,['enhanced_notice_progress','enhanced_notice_result','enhanced_notice_deferred','enhanced_notice_failed'])
})
