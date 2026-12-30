import assert from 'node:assert/strict'
import test from 'node:test'
import { editProfileField, publishListing, readLocalProfile, readProfile, recordIdentity, saveProfile } from '../src/shop-publish.ts'
import { scanProfile } from '../src/profile-scan.ts'
import templates from '../src/shop-listing-templates.json' with { type: 'json' }

const profile = { nick: '测试', uid: '123456789', starCode: 'ABCD9876' }
const socks = { itemId: 60796, price: 140, name: '红白波点短袜' }
const shop = { tab: '杂货小物', items: [socks, socks] }
test('常驻商品按编号过滤，全部过滤时不发请求，混合页进度、格数与回执只包含上架商品', async () => {
  const common = [30212,30213,75000,87000,120006,120025,120038,120052,120066,120094,120108,
    120122,120136,120150,2000050,2000051,2000052].map(itemId => ({itemId, name:'常驻', slots:2}))
  const calls = []
  const submit = (...args) => calls.push(args)
  assert.match(await publishListing({...shop,items:common},profile,submit), /常驻商品.*跳过/)
  assert.equal(calls.length,0)
  const message = await publishListing({...shop,items:[socks,...common,socks]},profile,submit)
  assert.deepEqual(calls, [[profile,[socks.itemId],'红白波点短袜（2格）']])
  assert.equal(message,'已上架 1 种商品（2 格去重后）\n红白波点短袜（2格）')
})
test('缤纷园艺识别表的三色矮牵牛种子保留原名并按原编号提交', async () => {
  const ids = [52074, 52077, 52080]
  const items = templates.items.filter(([id]) => ids.includes(id)).map(([itemId, name, price]) => ({ itemId, name, price }))
  const calls = []
  await publishListing({ tab: '缤纷园艺', items }, profile, (...args) => calls.push(args))
  assert.deepEqual(calls, [[profile, ids, '白矮牵牛种子、红矮牵牛种子、紫矮牵牛种子']])
})

test('备忘所需、无商品和个人信息不全均不向网站提交', async () => {
  let calls = 0
  const post = () => { calls++ }
  assert.match(await publishListing({ ...shop, tab: '备忘所需' }, profile, post), /无法上架/)
  assert.match(await publishListing({ ...shop, items: [] }, profile, post), /未识别/)
  for (const key of Object.keys(profile)) {
    assert.match(await publishListing(shop, { ...profile, [key]: '' }, post), /无法上架/)
  }
  assert.equal(calls, 0)
})
test('上架前提供去重后的本地提示，未收到确认时不报成功', async () => {
  const calls = []
  const receipt = Promise.withResolvers()
  const pending = publishListing(shop, profile, (...args) => {
    calls.push(args)
    return receipt.promise
  })
  assert.deepEqual(calls, [[profile, [socks.itemId], '红白波点短袜（2格）']])
  assert.equal(await Promise.race([pending, Promise.resolve('等待回执')]), '等待回执')
  receipt.resolve()
  assert.match(await pending, /已上架 1 种/)
  assert.match(await publishListing(shop, profile, async () => { throw Error() }), /未确认/)
})
test('上架清单逐一列出所有名称和重复格数，每种只提交一次', async () => {
  const names = ['杉树种子', '白雏菊种子', '黄雏菊种子', '蓝月季种子', '粉月季种子', '白百合种子', '黄百合种子', '李树种子', '青百合种子']
  const items = names.map((name, i) => ({ name, itemId: i + 1, slots: i < 3 ? 2 : 1 }))
  let sent, progress
  const message = await publishListing({ tab: '缤纷园艺', items }, profile, (_, ids, names) => { sent = ids; progress = names })
  assert.deepEqual(sent, items.map(item => item.itemId))
  const [title, ...lines] = message.split('\n')
  assert.equal(progress, lines.join('\n'))
  assert.match(title, /已上架 9 种商品.*12 格/)
  assert.ok(lines.length >= 3 && lines.every(line => [...line].length <= 20))
  assert.deepEqual(lines.join('、').split('、'), names.map((name, i) => i < 3 ? `${name}（2格）` : name))
})
function mockStorage() {
  let raw = null
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: { getItem: () => raw, setItem: (_, text) => { raw = text } } })
  globalThis.window = new EventTarget()
}
test('核对前照常发布，重扫保留手填昵称，候选和核对状态不上传', async () => {
  mockStorage()
  const { uid, nick, starCode } = profile
  recordIdentity({ uid, starCode })
  assert.match(recordIdentity({ uid, nick }), /设置.*核对/)
  assert.equal(readLocalProfile().reviewed, false)
  const sent = []
  await publishListing(shop, readProfile(), p => sent.push(p))
  saveProfile({ ...readLocalProfile(), reviewed: true })
  recordIdentity({ uid, nick })
  assert.equal(readLocalProfile().reviewed, true)
  saveProfile(editProfileField(readLocalProfile(), 'nick', '手填'))
  assert.equal(readLocalProfile().reviewed, false)
  assert.match(recordIdentity({ uid, nick: '候选' }), /保留发布昵称「手填」/)
  recordIdentity({ uid, starCode })
  assert.equal(readLocalProfile().recognizedNick, '候选')
  await publishListing(shop, readProfile(), p => sent.push(p))
  assert.deepEqual(sent, [profile, { ...profile, nick: '手填' }])
  saveProfile({ ...readLocalProfile(), reviewed: true })
  let refreshed
  window.addEventListener('shop-profile', () => { refreshed = readLocalProfile() })
  recordIdentity({ uid, nick: '另一候选' })
  assert.deepEqual(refreshed, { ...profile, nick: '手填', recognizedNick: '另一候选', reviewed: false })
  refreshed = undefined
  localStorage.setItem = () => { throw Error() }
  assert.match(recordIdentity({ uid, nick }), /保存失败/)
  assert.equal(refreshed, undefined)
  assert.equal(readLocalProfile().recognizedNick, '另一候选')
})
test('旧版昵称不覆盖，手改 UID 或换号识别失败时清空旧关联，延迟结果不回写', () => {
  mockStorage()
  const uid = '987654321'
  saveProfile(profile)
  recordIdentity({ uid: profile.uid, nick: '新候选' })
  assert.deepEqual(readProfile(), profile)
  const empty = { uid, nick: '', starCode: '' }
  assert.deepEqual(editProfileField(readLocalProfile(), 'uid', uid), empty)
  assert.deepEqual(editProfileField({ ...profile, uid: '' }, 'uid', profile.uid), profile)
  assert.match(recordIdentity({ uid, nick: '', failure: 'OCR 失败' }), /仅录入 UID/)
  assert.equal(readLocalProfile().recognizedNick, undefined)
  assert.match(recordIdentity({ uid: profile.uid, nick: '过期' }, profile.uid), /已修改/)
  assert.deepEqual(readProfile(), empty)
})
test('个人信息按 UID 合并，换号不沿用旧星空码，存储异常不覆盖', () => {
  mockStorage()
  const { uid, starCode, nick } = profile
  recordIdentity({ uid, starCode })
  recordIdentity({ uid, nick })
  assert.deepEqual(readProfile(), profile)
  recordIdentity({ uid: '987654321', starCode })
  recordIdentity({ error: '无法确认' })
  assert.deepEqual(readProfile(), profile)
  recordIdentity({ uid: '987654321', nick })
  assert.equal(readProfile().starCode, '')
  localStorage.setItem('', '{')
  recordIdentity({ uid, nick })
  assert.equal(localStorage.getItem(''), '{')
})
test('无标题及选中效果不录入个人资料', () => {
  const buf = new ArrayBuffer(8 + 1920*1080*4)
  new Uint32Array(buf,0,2).set([1920,1080])
  assert.equal(scanProfile(buf), undefined)
})
