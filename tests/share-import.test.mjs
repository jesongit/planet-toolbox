import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { createRenderer, nextTick, reactive } from 'vue'
import { compileScript, parse } from 'vue/compiler-sfc'
import ts from 'typescript'
import * as backup from '../src/backup.ts'
import { applyJournalBackup, compactBackup, decodeBackup, encodeBackup, labels } from '../offline/lib/journal-backup.ts'
import { readLocalProfile, saveProfile } from '../src/shop-publish.ts'

const { adoptProfile, decodeMarks, uploadBackup, importMarks, mergeMarks, readMarks, starChanges } = backup
const local = { 'creatures:41001': 3, 'cooking:2110024': 2, 'achievements:local': 2, 'other:local': 1, 'future:id': 1 }
const incoming = { 'creatures:41001': 1 }
const profile = { nick: '小星', starCode: 'A_123-zz', uid: '00123' }
const encode = data => encodeBackup({ version: 6, creatureStars: {}, cookingStars: {}, ...data })
const preview = async data => readMarks(profile.uid, () => encode({ profile, ...data }))

test('导入仅替换范围内可分享的标记，预览清除和降星数量，不修改原数据', async () => {
  const data = await preview({ scope: ['creatures', 'cooking'], collected: { creatures: ['41001'] } })
  assert.deepEqual(importMarks(local, data.incoming, data), {
    next: { ...incoming, 'achievements:local': 2, 'other:local': 1, 'future:id': 1 }, removed: 1, lowered: 1,
  })
  assert.equal(local['creatures:41001'], 3)
  assert.deepEqual(mergeMarks(local, incoming), local)
  const old = await decodeMarks(await encode({ version: 5, collected: { creatures: ['41001'] } }))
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
  await uploadBackup(next, profile, async (_, { token }) => {
    const current = { ...web, collected: { ...web.collected, flowers: ['future-id'] } }
    const result = applyJournalBackup(current, await decodeBackup(token), 'replace')
    assert.deepEqual(result.collected.flowers, ['future-id', '50194'])
    assert.deepEqual(result.collected.titles, ['42'])
    assert.deepEqual(result.creatureStars, web.creatureStars)
    return '00123'
  })
})

test('数字 UID 和引用查询均要求名片 UID 完全一致，拒绝旧档且不回退到分享码', async () => {
  const collected = { creatures: ['41001'] }
  const ref = '@' + 'f'.repeat(32)
  for (const data of [{ version: 5 }, {}, { profile: { ...profile, uid: '123' } }]) {
    const token = await encode({ collected, ...data })
    assert.deepEqual((await decodeMarks(token)).incoming, incoming)
    for (const viaRef of [false, true]) {
      const calls = []
      await assert.rejects(readMarks(profile.uid, async (cmd, { value }) => {
        assert.equal(cmd, 'fetch_journal_backup')
        calls.push(value)
        return viaRef && calls.length === 1 ? ref : token
      }), /UID/)
      assert.deepEqual(calls, viaRef ? [profile.uid, ref] : [profile.uid])
    }
  }
  let attempts = 0
  await assert.rejects(readMarks(profile.uid, async () => { attempts++; throw Error('未找到备份') }), /未找到备份/)
  assert.equal(attempts, 1)
})

test('压缩期间账号切换会取消上传，不发送旧 UID 的数据', async () => {
  let calls = 0, current = profile.uid
  const pending = uploadBackup(local, profile, async () => { calls++; return profile.uid }, () => current === profile.uid)
  current = '123'
  await assert.rejects(pending, /重新确认/)
  assert.equal(calls, 0)
})

test('上传必须带 UID，昵称和星空码可空，仅发三项，纯资料不得清空其他端，非法资料不上传', async () => {
  const uploads = []
  const send = async (_, { token }) => { uploads.push(await decodeBackup(token)); return '00123' }
  const minimal = { nick: '', starCode: '', uid: profile.uid }
  await uploadBackup(local, minimal, send)
  assert.deepEqual(uploads[0].profile, minimal)
  assert.equal(uploads[0].craftBag, undefined)
  await uploadBackup({}, { ...profile, reviewed: true, recognizedNick: '仅限本机' }, send)
  assert.deepEqual(uploads[1].profile, profile)
  assert.deepEqual(uploads[1].scope, [])
  await assert.rejects(uploadBackup(local, { ...profile, uid: '' }, send))
  await assert.rejects(uploadBackup(local, profile, async () => '123'), /UID/)
  await assert.rejects(uploadBackup(local, { ...profile, uid: '123' }, async () => 123), /UID/)
  await assert.rejects(preview({ collected: {}, profile: { ...profile, uid: '123' } }), /UID/)
  assert.equal(uploads.length, 2)
  await assert.rejects(preview({ collected: {}, profile: { ...profile, reviewed: true } }))
})
test('资料预览不写入，跨 UID 采用清除识别资料，预览期间变动或读取失败拒绝覆盖', async t => {
  let stored, refreshed = 0
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: { getItem: () => stored, setItem: (_, value) => { stored = value } } })
  globalThis.window = { dispatchEvent: e => { if (e.type === 'shop-profile') refreshed++ } }
  t.after(() => { delete globalThis.window; delete globalThis.localStorage })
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

test('面板只在确认后写入，换 UID 关闭预览并丢弃上个账号的延迟响应', async t => {
  const file = new URL('../src/BackupPanel.vue', import.meta.url)
  const { descriptor } = parse(readFileSync(file, 'utf8'), { filename: 'BackupPanel.vue' })
  const { content } = compileScript(descriptor, { id: 'backup-panel' })
  const code = ts.transpile(content, { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 })
  const exports = {}, require = createRequire(file)
  const fetched = Promise.withResolvers(), uploaded = Promise.withResolvers()
  let uploads = 0, writes = 0
  const api = { ...backup, readMarks: () => fetched.promise, uploadBackup: () => { uploads++; return uploaded.promise } }
  new Function('require', 'exports', code)(name => name === './backup.ts' ? api : require(name), exports)
  const props = reactive({ personal: profile, marks: local, visible: true, blocked: false, warning: '',
    restore: async (next, silent, canCommit, source) => {
      assert.deepEqual(next, local)
      assert.equal(silent && canCommit(), true)
      assert.equal(source, 'uid-sync')
      writes++
      return true
    },
  })
  Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: { getItem: () => JSON.stringify(props.personal) } })
  let panel
  const renderer = createRenderer({ createComment: () => ({}), insert() {}, remove() {} })
  const app = renderer.createApp({ setup() { panel = exports.default.setup(props, { expose() {} }); return () => null } })
  app.mount({})
  t.after(() => { app.unmount(); delete globalThis.localStorage })
  panel.dialog.value = { open: false, parentElement: { getClientRects: () => [1] },
    close() { this.open = false }, showModal() { this.open = true } }
  const other = { uid: '123', nick: '', starCode: '' }
  const pending = panel.prepare(false)
  props.personal = other
  await nextTick()
  fetched.resolve({ incoming, profile })
  await pending
  assert.equal(panel.dialog.value.open, false)
  assert.equal(panel.preview.value, undefined)
  props.personal = profile
  await nextTick()
  await panel.prepare(false)
  assert.equal(panel.dialog.value.open, true)
  assert.equal(panel.useProfile.value, false)
  assert.equal(writes, 0)
  props.personal = other
  await nextTick()
  await panel.apply()
  assert.equal(writes + uploads, 0)
  props.personal = profile
  await nextTick()
  await panel.prepare(false)
  await panel.apply()
  assert.equal(writes, 1)
  await panel.prepare(true)
  assert.equal(uploads, 0)
  const sending = panel.apply()
  assert.equal(uploads, 1)
  props.personal = other
  await nextTick()
  uploaded.resolve(profile.uid)
  await sending
  assert.equal(panel.message.value, '')
})
