import test from 'node:test'
import assert from 'node:assert/strict'
import { adoptProfile, exportCode, importMarks, mergeMarks, readMarks, starChanges } from '../src/backup.ts'
import { applyJournalBackup, compactBackup, decodeBackup, encodeBackup, labels } from '../offline/lib/journal-backup.ts'
import { readLocalProfile, saveProfile } from '../src/shop-publish.ts'

const local = { 'creatures:41001': 3, 'cooking:2110024': 2, 'achievements:local': 2, 'other:local': 1, 'future:id': 1 }
const incoming = { 'creatures:41001': 1 }
const preview = async data => readMarks('ABC123', () => encodeBackup({ version: 6, creatureStars: {}, cookingStars: {}, ...data }))

test('导入仅替换范围内可分享的标记，预览清除和降星数量，不修改原数据', async () => {
  const data = await preview({ scope: ['creatures', 'cooking'], collected: { creatures: ['41001'] } })
  assert.deepEqual(importMarks(local, data.incoming, data), {
    next: { ...incoming, 'achievements:local': 2, 'other:local': 1, 'future:id': 1 }, removed: 1, lowered: 1,
  })
  assert.equal(local['creatures:41001'], 3)
  assert.deepEqual(mergeMarks(local, incoming), local)
  const old = await preview({ version: 5, collected: { creatures: ['41001'] } })
  assert.deepEqual(old.scope, ['creatures'])
  assert.deepEqual(importMarks(local, old.incoming, old).next, { ...local, ...incoming })
})
test('空手账和无匹配的手账不能清空本机图鉴', () => {
  assert.throws(() => importMarks(local, {}))
  assert.throws(() => importMarks(local, { 'unknown:id': 1 }))
})
test('19 组可读取，忽略不支持的记录和制作清单，未识别整组不能误清空', async () => {
  assert.equal(Object.keys(labels).length, 19)
  const collected = Object.fromEntries(Object.keys(labels).map(group => [group, ['unknown']]))
  collected.creatures = ['41001']
  const data = await preview({ collected, scope: Object.keys(labels), craftBag: { 1: 20 } })
  assert.equal(data.skipped, 18)
  assert.deepEqual(data.incoming, incoming)
  assert.deepEqual(importMarks(local, data.incoming, data).next, { ...local, ...incoming })
})
test('仅合并范围保护高星及缺项，成就档位取最高合法值，拾光收藏映射到本机键', async () => {
  const data = await preview({ collected: { creatures: ['41001'], cooking: [], 'achievement-tiers': ['100-3', '100-1', '100-6'], codex: ['30214', '50195', '30031'] }, mergeOnly: ['creatures', 'cooking'] })
  assert.deepEqual(data.incoming, { ...incoming, 'achievements:100': 3, 'crops:50156': 1, 'flowers:50194': 1, 'other:30031': 1 })
  assert.equal(data.skipped, 1)
  const marks = { ...local, 'crops:50157': 1, 'other:30050': 1 }
  assert.deepEqual(importMarks(marks, data.incoming, data), { next: { ...data.incoming, ...marks }, removed: 0, lowered: 0 })
})

test('两种预览按实际写入结果统计升降星和焕彩，区分解锁、清除、成就及菜肴四星', () => {
  const marks = { ...local, 'creatures:41002': 4, 'creatures:41003': 1, 'achievements:100': 5 }
  const data = { 'creatures:41001': 4, 'creatures:41002': 1, 'creatures:41004': 4, 'cooking:2110024': 1, 'achievements:100': 2 }
  const replacement = importMarks(marks, data)
  assert.equal(replacement.removed, 1)
  assert.equal(replacement.lowered, 2)
  assert.deepEqual(starChanges(marks, replacement.next), { raised: 1, lowered: 1, before: 1, after: 3 })
  assert.deepEqual(starChanges(marks, mergeMarks(marks, data)), { raised: 1, lowered: 0, before: 1, after: 3 })
  assert.deepEqual(starChanges(marks, mergeMarks(marks, { 'cooking:2110024': 4 })), { raised: 1, lowered: 0, before: 1, after: 1 })
})

test('网站 v6 固定向量保持九个槽位和 UID 前导零', async () => {
  const token = 'zeJxVjkEKwjAURO8y6y8kbRHMTqsbRTxACFLSKKUhgbTBRekh3HsNN55HPIekIMXlwMx7I5fkorUkJXQwVR-D6UDYlFAkob1vG3cFYT_li_U3E1LhAKVoAIcoCDlENtKAFUQx0j9pRvzGaeca3ULg_bp_Hk8Qur4Kpa8NBLa74-m8XnAQYlNDgDHGsxxJwBnjk2u-otQXPuA8Xg'
  assert.deepEqual(compactBackup(await decodeBackup(token)), [6, null,
    [['creatures', 'BC'], ['cooking', 'J'], ['flowers', 'K']], { 1: 4, 3: 2 }, { 9: 4 },
    ['creatures', 'cooking', 'flowers'], { nick: '云朵', starCode: 'DEMO_A-1', uid: '000123' }, { 1001: 2 }, ['flowers']])
})

test('网站全量覆盖与工具箱部分回传均只合并植物和采集，保留网页独有记录', async () => {
  const web = { scope: Object.keys(labels), collected: { creatures: ['41001'], 'crop-variants': ['50156'],
    flowers: [], gathering: ['30031'], titles: ['42'] }, creatureStars: { 41001: 4 }, cookingStars: {} }
  const data = await preview(web)
  const plants = { 'crops:50157': 1, 'flowers:50194': 1, 'other:30050': 1 }
  const { next } = importMarks({ ...plants, 'cooking:2110024': 3 }, data.incoming, data)
  assert.deepEqual(next, { ...plants, 'creatures:41001': 4, 'crops:50156': 1, 'other:30031': 1 })
  await exportCode(next, async (_, { token }) => {
    const current = { ...web, collected: { ...web.collected, flowers: ['future-id'] } }
    const result = applyJournalBackup(current, await decodeBackup(token), 'replace')
    assert.deepEqual(result.collected.flowers, ['future-id', '50194'])
    assert.deepEqual(result.collected.titles, ['42'])
    assert.deepEqual(result.creatureStars, web.creatureStars)
    return 'ABC123'
  })
})

const profile = { nick: '小星', starCode: 'A_123-zz', uid: '00123' }
test('默认不分享资料，明确传入后仅发三项，纯资料不得清空其他端，非法资料不上传', async () => {
  const uploads = []
  const send = async (_, { token }) => { uploads.push(await decodeBackup(token)); return 'ABC123' }
  await exportCode(local, send)
  assert.equal(uploads[0].profile, undefined)
  await exportCode({}, send, { ...profile, reviewed: true, recognizedNick: '仅限本机' })
  assert.deepEqual(uploads[1].profile, profile)
  assert.deepEqual(uploads[1].scope, [])
  await assert.rejects(exportCode(local, send, { ...profile, uid: '' }))
  assert.equal(uploads.length, 2)
  await assert.rejects(preview({ collected: {}, profile: { ...profile, reviewed: true } }))
})
test('资料预览不写入，跨 UID 采用清除识别资料，预览期间变动或读取失败拒绝覆盖', async () => {
  let stored, refreshed = 0
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: { getItem: () => stored, setItem: (_, value) => { stored = value } } })
  globalThis.window = { dispatchEvent: e => { if (e.type === 'shop-profile') refreshed++ } }
  saveProfile({ ...profile, uid: '999', reviewed: true, recognizedNick: '旧昵称' })
  const before = readLocalProfile()
  const data = await preview({ collected: {}, profile })
  assert.deepEqual(readLocalProfile(), before)
  adoptProfile(data.profile, before)
  assert.deepEqual(JSON.parse(stored), profile)
  assert.equal(refreshed, 1)
  assert.throws(() => adoptProfile(profile, before), /未覆盖/)
  const saved = stored
  localStorage.setItem = () => { throw Error('full') }
  assert.throws(() => adoptProfile({ ...profile, nick: '新昵称' }, readLocalProfile()), /保存失败/)
  assert.equal(stored, saved)
  assert.equal(refreshed, 1)
  stored = 'broken'
  assert.throws(() => adoptProfile(profile, before), /未覆盖/)
  assert.equal(stored, 'broken')
})
