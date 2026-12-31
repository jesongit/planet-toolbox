import assert from 'node:assert/strict'
import test from 'node:test'
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { buildModule, checkModule, configurePaths } from '../scripts/portable-config.mjs'

function fixture(t) {
  const tmp = resolve('artifacts/tasks/portable-config')
  mkdirSync(tmp, { recursive:true })
  const expected = join(realpathSync.native('.'), 'artifacts/tasks/portable-config')
  assert.equal(realpathSync.native(tmp), expected)
  const base = mkdtempSync(join(expected, 'case-'))
  t.after(() => {
    assert.equal(realpathSync.native(base), base)
    rmSync(base, {recursive:true, force:true})
  })
  const project = join(base, 'project'), root = join(base, 'local module')
  mkdirSync(join(project, 'src-tauri'), { recursive:true })
  mkdirSync(root)
  writeFileSync(join(root, 'mod.rs'), '')
  return { project, root }
}

test('普通构建允许独立运行，正式构建必须使用项目外的有效配置', t => {
  const {project,root} = fixture(t)
  assert.equal(buildModule(false, {}, project), undefined)
  assert.throws(() => buildModule(true, {}, project))
  assert.throws(() => buildModule(true, {TOOLBOX_MODULE_DIR:'relative'}, project))
  assert.equal(buildModule(true, {TOOLBOX_MODULE_DIR:root}, project), root)
  writeFileSync(join(project, 'src-tauri/engine.local'), root + '\n')
  assert.equal(buildModule(true, {}, project), root)
  assert.equal(buildModule(false, {TOOLBOX_PUBLIC_ONLY:'1'}, project), undefined)
  assert.throws(() => buildModule(true, {TOOLBOX_PUBLIC_ONLY:'1'}, project))
  const nested = join(project, 'src-tauri')
  writeFileSync(join(nested, 'mod.rs'), '')
  assert.throws(() => buildModule(true, {TOOLBOX_MODULE_DIR:nested}, project))
})

test('路径映射支持空格，保留编译选项，普通独立构建不注入额外配置', t => {
  const {root} = fixture(t)
  const env = {CARGO_ENCODED_RUSTFLAGS:'-C\x1fdebuginfo=0'}
  configurePaths(undefined, env)
  assert.deepEqual(Object.keys(env), ['CARGO_ENCODED_RUSTFLAGS'])
  configurePaths(root, env)
  const args = env.CARGO_ENCODED_RUSTFLAGS.split('\x1f')
  assert.deepEqual(args.slice(0,2), ['-C','debuginfo=0'])
  assert.equal(args.at(-1), '--remap-path-prefix=' + join(root,'mod.rs') + '=module/0.rs')
  assert.equal(env.TOOLBOX_MODULE_DIR, root)
})

test('正式程序必须包含全部预期入口并且没有本机路径', () => {
  const commands = ['switch','read','inventory','watch','track','publish','qq_bind','qq_cancel','qq_status','qq_accounts',
    'qq_access','qq_preview','qq_sync','qq_bound_need','qq_need','qq_have','qq_notify'].map(name => 'enhanced_' + name)
  const root = 'X:\\Local Build\\Example'
  const image = Buffer.from(commands.join('\0'))
  checkModule(image,root)
  for (const omit of commands)
    assert.throws(() => checkModule(Buffer.from(commands.filter(c=>c!==omit).join('\0')),root))
  for (const path of [root,root.replaceAll('\\','/')])
    for (const enc of ['utf8','utf16le'])
      assert.throws(() => checkModule(Buffer.concat([image,Buffer.from(path,enc)]),root))
})
