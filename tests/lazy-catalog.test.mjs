import assert from 'node:assert/strict'
import { test } from 'node:test'
import { nextTick, ref } from 'vue'
import { useOfflineData } from '../src/components/useOfflineData.ts'
import { journalEntries, journalMax, displayKey, journalKey } from '../src/catalog-core.ts'
import { items as recognition } from '../src/recognition-items.ts'
import { items, search } from '../src/model.ts'
import { marketItem } from '../src/market-directory.ts'
import { indexMarket, search as searchMarket } from '../src/catalog-search.ts'
import directory from '../.catalog/market.json' with { type: 'json' }

test('轻量手账与识别词表覆盖全部条目，识别保留顺序和重名候选', () => {
  const byKey = new Map(journalEntries().map(entry => [entry.key, entry]))
  assert.equal(byKey.size, items.length)
  assert.deepEqual(recognition, items.map(({ key, kind, max, name, section }) =>
    ({ key, kind, max, name, section: section === 'plants' ? section : undefined,
      ...(kind==='furniture' && !max && journalKey(key)!==key ? { aliasOf:journalKey(key) } : {}) })))
  assert.equal(recognition.filter(x => x.max === 1 && x.section === 'plants').length, 24)
  for (const { key, kind, max, id, info } of items) {
    assert.equal(journalMax(key), max)
    assert.deepEqual(byKey.get(key), { key, kind, max, id })
    const category = kind === 'furniture' && info.every(line => ['家具与装饰', '家具与装饰 · 家具', '家具'].includes(line))
    assert.equal(displayKey(key), category ? journalKey(key) : key)
  }
  for (const missing of ['__proto__:123', 'furniture:toString', 'unknown:1', '']) assert.equal(journalMax(missing), undefined)
})

test('生物三星已满星，焕彩按四星保留，菜肴仍须四星', async () => {
  const { isPartial } = await import('../src/components/useBrowse.ts')
  const creatures = items.filter(item => item.kind === 'creatures')
  assert.equal(creatures.length, 322)
  for (const item of creatures) {
    assert.equal(journalMax(item.key), 4)
    assert.deepEqual([0, 1, 2, 3, 4].map(value => isPartial(item, value)), [true, true, true, false, false])
  }
  const dish = items.find(item => item.kind === 'cooking')
  assert.ok(isPartial(dish, 3) && !isPartial(dish, 4))
  assert.ok(!isPartial(items.find(item => item.kind === 'crops' && item.max), 0))
})

test('独立市场目录保留每项图标和价格，报价参与全局搜索', () => {
  for (const [section, entries] of Object.entries(directory)) {
    for (const [id, product] of Object.entries(entries)) assert.deepEqual(marketItem(section, id), product)
    assert.equal(marketItem(section, '__proto__'), undefined)
  }
  const offers = indexMarket([{ kind: 'market', section: 'crops', name: '茄子', info: ['菜价 12'], extra: '77553', id: '1', key: 'market:crops:1:a' }])
  for (const term of ['茄子', 'qiezi', 'qz', '77553', '菜市 12']) {
    const hits = searchMarket(term, offers)
    assert.equal(hits.length, 1)
    assert.deepEqual(hits, search(term, offers).filter(row => row.kind === 'market'))
  }
})

test('离线数据等待首次使用，切页不重复加载，失败可重试且缓存成功结果', async () => {
  const needed = ref(false)
  let attempts = 0
  const first = Promise.withResolvers()
  const resource = useOfflineData(needed, () => ++attempts === 1 ? first.promise : Promise.resolve(['资料']))
  assert.equal(attempts, 0)
  needed.value = true
  await nextTick()
  assert.match(resource.status.value, /正在加载/)
  needed.value = false
  await nextTick()
  assert.equal(resource.status.value, '')
  needed.value = true
  await nextTick()
  assert.equal(attempts, 1)
  first.reject(Error('读失败'))
  await nextTick()
  assert.match(resource.status.value, /失败/)
  await resource.retry()
  assert.deepEqual(resource.data.value, ['资料'])
  assert.equal(resource.status.value, '')
  needed.value = false
  await nextTick()
  needed.value = true
  await nextTick()
  assert.equal(attempts, 2)
})
