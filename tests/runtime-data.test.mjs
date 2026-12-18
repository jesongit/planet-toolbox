import assert from 'node:assert/strict'
import test from 'node:test'
import { validateData } from '../src/data/validate.ts'
import * as runtime from '../src/runtime-data.ts'

const ids = ['1', 'a', 'b', 'c', 'd'].map(c => c.repeat(64))
const [item, product, seed, map, pin] = ids.map(id => `http://planetimg.localhost/${id}`)
const data = {
  items: { rows: [{ key: 'other:7', kind: 'other', id: '7', name: '树胶', max: 1, icon: item }] },
  journal: { limits: { other: { 7: 1 } } }, recognition: [['other:7', '树胶']],
  market: { crops: {}, consignments: { 7: { icon: item } }, shop: { 8: { icon: product } } },
  atlas: { icons: { 50367: seed }, maps: [{ background: map, pins: [{ icon: pin }] }] },
}
const images = Object.fromEntries(ids.map(id => [id, { hd: `${id[0]}/${'9'.repeat(64)}.webp` }]))
const files = { 'assets/images.json': { files: images } }

test('收集并去重图鉴、市场和星图原图 ID，拒绝跨分片、缺失或无效高清路径', () => {
  assert.deepEqual(validateData(data, files), ids)
  for (const hd of [undefined, `a/${ids[0]}.webp`, '1/../x.webp', `1/${ids[0]}.png`]) {
    const bad = structuredClone(files)
    bad['assets/images.json'].files[ids[0]].hd = hd
    assert.throws(() => validateData(data, bad), /高清图片/)
  }
  assert.throws(() => validateData({ ...data, recognition: [['other:7', '同名']] }, files), /词表/)
  assert.throws(() => validateData({ ...data, journal: { limits: {} } }, files), /手账/)
})

test('后台预检不切换运行数据，注册失败保留现有快照，重试成功才发布', async t => {
  const snapshot = { sequence: 6, schemaVersion: '1.2.0', files }
  const previous = runtime.items
  const calls = []
  let stopped = 0
  globalThis.Worker = class {
    postMessage(input) { this.onmessage({ data: { data, ids: validateData(data, input) } }) }
    terminate() { stopped++ }
  }
  globalThis.window = { __TAURI_INTERNALS__: { invoke(cmd, args) {
    calls.push([cmd, args])
    if (calls.length === 1) throw Error('注册失败')
  } } }
  t.after(() => { delete globalThis.Worker; delete globalThis.window })
  for (const schemaVersion of ['1.1.0', '1.2.0-rc', '2.0.0']) {
    await assert.rejects(runtime.prepareData({ ...snapshot, schemaVersion }, false), /版本/)
  }
  await runtime.prepareData(snapshot, false)
  assert.deepEqual(calls, [])
  assert.equal(runtime.items, previous)
  await assert.rejects(runtime.prepareData(snapshot, true), /注册失败/)
  assert.equal(runtime.items, previous)
  await runtime.prepareData(snapshot, true)
  assert.equal(stopped, 3)
  assert.deepEqual(calls[1], ['planet_images', { sequence: 6, ids }])
  for (const key of Object.keys(data)) assert.equal(runtime[key], data[key])
})
