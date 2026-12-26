import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { parse, compileScript } from 'vue/compiler-sfc'
import ts from 'typescript'

const links = [
  ['星笺工具箱官网', 'toolbox', 'https://xjtools.pid.im/'],
  ['星布谷星笺', 'xingjian', 'https://xbgd.pid.im/'],
  ['加入 QQ 群', 'qqGroup', 'https://qm.qq.com/q/daa2LltuqQ'],
]

function header(native, invoke, open, emit) {
  const file = new URL('../src/components/HeaderLinks.vue', import.meta.url)
  const { descriptor } = parse(readFileSync(file, 'utf8'), { filename: 'HeaderLinks.vue' })
  const { content } = compileScript(descriptor, { id: 'links', inlineTemplate: true })
  const code = ts.transpile(content, { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 })
  const exports = {}
  const load = id => id === '@tauri-apps/api/core' ? { invoke } : createRequire(file)(id)
  new Function('require', 'exports', 'window', code)(load, exports, { open })
  const render = exports.default.setup({ native }, { expose() {}, emit })
  return render({ native }, []).children
}

test('顶栏按顺序显示三个具名图标按钮，桌面端只向系统传递站点标识', async () => {
  const calls = []
  const buttons = header(true, (...args) => calls.push(args), assert.fail, assert.fail)
  assert.equal(buttons.length, 3)
  for (const [i, { type, props, children }] of buttons.entries()) {
    assert.equal(type, 'button')
    assert.equal(props.title, links[i][0])
    assert.equal(props['aria-label'], links[i][0])
    assert.equal(children[0].type, 'svg')
    await props.onClick()
  }
  assert.deepEqual(calls, links.map(([, site]) => ['open_website', { site }]))
})

test('预览页隔离打开对应地址，系统拒绝时提示当前按钮的完整链接', async () => {
  const calls = [], notices = []
  const preview = header(false, assert.fail, (...args) => calls.push(args), assert.fail)
  const desktop = header(true, async () => { throw Error('failed') }, assert.fail, (...args) => notices.push(args))
  for (const i of links.keys()) {
    await preview[i].props.onClick()
    await desktop[i].props.onClick()
  }
  assert.deepEqual(calls, links.map(([, , url]) => [url, '_blank', 'noopener,noreferrer']))
  assert.deepEqual(notices, links.map(([, , url]) => ['notify', `无法打开浏览器，请访问 ${url}`]))
})
