import test from 'node:test'
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
import {createRequire} from 'node:module'
import ts from 'typescript'

test('资料页与主窗口共用置顶偏好，快速连点只切换一次，失败不改原状态',async t=>{
  const file=new URL('../src/window-pin.ts',import.meta.url)
  const code=ts.transpile(readFileSync(file,'utf8'),{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022})
  const exports={},require=createRequire(file),calls=[],messages=[]
  let fail=false, saved='true'
  const invoke=async (name,args)=>{
    calls.push([name,args?.pinned])
    if(fail)throw Error('unavailable')
    if(name==='is_pinned')return false
  }
  globalThis.localStorage={getItem:()=>saved,setItem:(_,value)=>{saved=value}}
  t.after(()=>{delete globalThis.localStorage})
  new Function('require','exports',code)(n=>n==='@tauri-apps/api/core'?{invoke}:require(n),exports)
  const {restorePin,togglePin,pinned,pinBusy}=exports
  const notify=m=>messages.push(m)
  assert.deepEqual(await Promise.all([restorePin(),restorePin()]),[true,true])
  assert.equal(pinned.value,true)
  assert.deepEqual(calls,[['is_pinned',undefined],['set_pinned',true]])
  await Promise.all([togglePin(notify),togglePin(notify)])
  assert.equal(calls.length,3)
  assert.equal(saved,'false')
  assert.equal(pinned.value,false)
  fail=true
  await togglePin(notify)
  assert.equal(saved,'false')
  assert.equal(pinBusy.value,false)
  assert.match(messages.at(-1),/失败/)
  fail=false
  await togglePin(notify)
  assert.equal(saved,'true')
  assert.equal(pinned.value,true)
  assert.match(messages.at(-1),/Alt\+Q/)
})
