import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { items, search } from '../src/model.ts'
import { deflateSync } from 'node:zlib'
import { uploadBackup, readMarks, decodeMarks, mergeMarks, shareCount } from '../src/backup.ts'
import { compactBackup, decodeBackup, JOURNAL_VERSION } from '../offline/lib/journal-backup.ts'

test('工具箱包含网站的页眉字标、图标及日夜纸张主题', () => {
  for (const file of ['brand-wordmark-v3-280.webp', 'hyg-favicon-48.webp', 'paper-texture-0.svg', 'paper-texture-1.svg', 'official-cursor-1.webp']) {
    assert.ok(readFileSync(`.catalog/public/brand/${file}`).length > 0)
  }
  const theme = readFileSync('.catalog/theme.css', 'utf8')
  assert.match(theme, /:root\s*\{[^}]*--paper-bg:/)
  assert.match(theme, /\[data-theme="night"\]\s*\{[^}]*--paper-bg:/)
})

test('索引主键不冲突，条目有摘要，图标使用已打包资源', () => {
  assert.equal(new Set(items.map(x => x.key)).size, items.length)
  assert.equal(new Set(items.map(x => x.kind)).size, 9)
  for (const x of items) {
    assert.ok(x.info.length && x.info.every(line => typeof line === 'string'))
    if (x.icon) assert.ok(existsSync(`.catalog/public${x.icon}`))
  }
})

test('名称优先、拼音、出没条件和材料反查', () => {
  for (const q of ['SSJL', '三色锦鲤', 'sansejinli', '41001']) assert.equal(search(q)[0].name, '三色锦鲤')
  assert.ok(search('夜晚  雨天').some(x => x.name === '红钻吸鳅'))
  assert.ok(search('碎木').some(x => x.name === '手工图桌'))
  assert.ok(search('独角仙')[0].name === '独角仙')
  assert.ok(search('独角仙').some(x => x.name === '伊佐奇'))
  assert.ok(search('苹果').some(x => x.name === '和煦花果茶'))
  assert.equal(search('锦鲤 不存在的条件').length, 0)
})

test('备选食材、成品 ID 和别名均能查到菜谱，礼物反查区分喜恶', () => {
  const dish = search('番茄').find(x => x.name === '炒鲜蔬')
  assert.ok(dish.options.some(line => line.includes('番茄')))
  assert.ok(search('2010024').some(x => x.name === '和煦花果茶'))
  assert.ok(search('梦幻甜莓甜梦汁').some(x => x.kind === 'cooking'))
  for (const query of ['果蔬沙拉', '喜欢 果蔬沙拉']) assert.ok(!search(query).some(x => x.name === '萨飞里'))
  assert.match(search('不喜欢 果蔬沙拉').find(x => x.name === '萨飞里').info[0], /^不喜欢/)
})

const profile = { nick: '', starCode: '', uid: '00012345678901234567' }

test('网页可识别的八类手账往返，菜谱键使用配方 ID', async () => {
  const marks = Object.fromEntries(items.filter(x => x.max).map(x => [x.key, x.max]))
  let uploaded
  const code = await uploadBackup(marks, profile, async (cmd, { token }) => {
    assert.equal(cmd, 'upload_journal_backup')
    uploaded = token
    return profile.uid
  })
  assert.equal(code, profile.uid)
  const web = await decodeBackup(uploaded)
  assert.equal(web.version, JOURNAL_VERSION)
  assert.equal(web.cookingStars['2110024'], 4)
  assert.equal(web.creatureStars['41001'], 4)
  const ref = '@' + 'abc0'.repeat(8)
  const calls = []
  const preview = await readMarks(` ${code} `, async (cmd, { value }) => {
    assert.equal(cmd, 'fetch_journal_backup')
    calls.push(value)
    return value === code ? ref : uploaded
  })
  assert.deepEqual(calls, [code, ref])
  assert.equal(web.collected.achievements, undefined)
  assert.equal(web.collected.other, undefined)
  assert.equal(web.collected.crops, undefined)
  assert.deepEqual(web.scope, ['creatures', 'cooking', 'furniture', 'appearance', 'achievement-tiers', 'crop-variants', 'flowers', 'gathering'])
  assert.deepEqual(web.mergeOnly, ['crop-variants', 'flowers', 'gathering'])
  assert.deepEqual(web.collected['achievement-tiers'].slice(0, 5), ['100-1', '100-2', '100-3', '100-4', '100-5'])
  assert.equal(shareCount(marks), Object.keys(marks).length)
  assert.equal(shareCount({ 'achievements:1': 1 }), 0)
  assert.equal(preview.skipped, 0)
  assert.deepEqual(preview.incoming, marks)
})

test('导入旧手账只合并支持的条目并保留较高星级', async () => {
  const old = { version: 3, collected: { creatures: ['41001', '99999999'], cooking: ['2110024'], titles: ['1'] } }
  const groups = compactBackup(old)[2]
  const legacy = data => 'z' + deflateSync(JSON.stringify(data)).toString('base64url')
  const v3 = legacy([3, null, groups, [], {}])
  const { incoming, skipped } = await decodeMarks(v3)
  assert.equal(skipped, 2)
  assert.deepEqual(incoming, {'creatures:41001': 1, 'cooking:2110024': 1})
  assert.deepEqual(mergeMarks({'creatures:41001': 3}, incoming), {'creatures:41001': 3, 'cooking:2110024': 1})
  const v4 = await decodeMarks(legacy([4, null, groups, [], {}, {'41001': 2}]))
  assert.equal(v4.incoming['creatures:41001'], 2)
  await assert.rejects(readMarks('123456', async () => v3), /缺少 UID/)
})

test('仅接受 1–20 位数字 UID，拒绝错误响应及循环引用', async () => {
  let calls = 0
  for (const invalid of [123456, 'https://xbgd.pid.im/?import=123456', '', '1'.repeat(21), 'ABC987', '１２３', '123/45', '{}', '{"version":5}', 'z01234567', '@' + 'a'.repeat(32)]) {
    await assert.rejects(readMarks(invalid, async () => { calls++ }), /UID/)
    await assert.rejects(uploadBackup({}, profile, async () => invalid), /UID/)
  }
  assert.equal(calls, 0)
  for (const invalid of [null, { token: 'abc' }, 'z' + '0'.repeat(16), '@bad']) await assert.rejects(readMarks('0', async () => invalid))
  await assert.rejects(readMarks('0', async () => { calls++; return '@' + 'a'.repeat(32) }))
  assert.equal(calls, 2)
})

test('上传请求失败不会自动重发，可手动重试', async () => {
  let attempts = 0
  const send = async () => {
    if (++attempts === 1) throw Error('请求超时')
    return profile.uid
  }
  await assert.rejects(uploadBackup({}, profile, send), /超时/)
  assert.equal(attempts, 1)
  assert.equal(await uploadBackup({}, profile, send), profile.uid)
  assert.equal(attempts, 2)
})
