import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { createRenderer } from 'vue'
import { compileScript, parse } from 'vue/compiler-sfc'
import ts from 'typescript'
import { readDaily } from '../src/daily.ts'
import { createRecord } from '../src/records.ts'

test('每日未绑定时提示且不可写，换手账不继承任务、完成状态或待删除确认', async t => {
  const file = new URL('../src/components/Daily.vue', import.meta.url)
  const { descriptor } = parse(readFileSync(file,'utf8'),{ filename:'Daily.vue' })
  const { content } = compileScript(descriptor,{ id:'daily' })
  const code = ts.transpile(content,{ module:ts.ModuleKind.CommonJS, target:ts.ScriptTarget.ES2022 })
  const exports = {}, require = createRequire(file)
  new Function('require','exports',code)(name => require(name.startsWith('.') ? name+'.ts' : name),exports)
  const db = new Map(), messages = []
  const backend = () => ({ getItem:k=>db.get(k) ?? null, setItem:(k,v)=>db.set(k,v) })
  const account = uid => ({ uid,daily:createRecord('daily-'+uid,readDaily,undefined,backend) })
  const a = account('001'), b = account('002')
  globalThis.window = Object.assign(new EventTarget(),{setTimeout})
  globalThis.document = new EventTarget()
  globalThis.cancelAnimationFrame = () => {}
  const renderer = createRenderer({ createComment:()=>({}), insert(){}, remove(){} })
  let app, panel
  t.after(()=>{
    app?.unmount()
    delete globalThis.window
    delete globalThis.document
    delete globalThis.cancelAnimationFrame
  })
  async function mount(account) {
    app?.unmount()
    app = renderer.createApp({setup(){
      panel = exports.default.setup({account},{expose(){},emit:(_,message)=>messages.push(message)})
      return ()=>null
    }})
    app.mount({})
    await new Promise(resolve=>setImmediate(resolve))
  }
  await mount()
  await panel.toggle('提升厨艺')
  assert.match(messages[0],/填写 UID/)
  assert.equal(db.size,0)
  await mount(a)
  panel.draft.value = '散步'
  await panel.add()
  await panel.toggle('散步')
  panel.editing.value = true
  await panel.requestRemoval('散步',{ detail:1 })
  assert.equal(panel.pending.value,'散步')
  const stale = panel
  await mount(b)
  assert.equal(panel.pending.value,'')
  assert.deepEqual(panel.state.value.custom,[])
  await stale.toggle('提升厨艺')
  await panel.toggle('星锚购买')
  await mount(a)
  assert.deepEqual(panel.state.value.custom,['散步'])
  assert.deepEqual(panel.state.value.done,['散步'])
  assert.deepEqual(b.daily.read().done,['星锚购买'])
  a.verifyPlayer=async()=>false
  await panel.toggle('提升厨艺')
  assert.deepEqual(a.daily.read().done,['散步'])
})
