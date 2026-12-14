import test from 'node:test'
import assert from 'node:assert/strict'
import { startHold } from '../src/components/radianceHold.ts'

function fixture(t) {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const icon = Object.assign(new EventTarget(), {
    isConnected: true,
    contains: node => node === icon,
    setPointerCapture(id) { this.pointer = id },
    hasPointerCapture(id) { return this.pointer === id },
    releasePointerCapture() { delete this.pointer },
  })
  globalThis.window = new EventTarget()
  globalThis.document = Object.assign(new EventTarget(), {
    activeElement: icon, hasFocus: () => true, elementFromPoint: x => x < 42 ? icon : null,
  })
  t.after(() => { delete globalThis.window; delete globalThis.document })
  const calls = []
  const start = (input = { pointerId: 7, clientX: 10 }) => startHold({ currentTarget: icon, ...input },
    () => calls.push('unlock'), () => calls.push('finish'))
  const fire = (target, type, fields) => target.dispatchEvent(Object.assign(new Event(type), fields))
  return { icon, calls, start, fire }
}

test('生物图标必须连续按满三秒，只触发一次并释放指针', t => {
  const { icon, calls, start, fire } = fixture(t)
  const stop = start()
  t.mock.timers.tick(2999)
  assert.deepEqual(calls, [])
  t.mock.timers.tick(1)
  fire(window, 'pointerup')
  stop()
  t.mock.timers.tick(3000)
  assert.deepEqual(calls, ['finish', 'unlock'])
  assert.equal(icon.pointer, undefined)
})

test('拖出再移回、松手、失焦、取消、切换条目和窗口隐藏均终止本次长按', t => {
  const { icon, calls, start, fire } = fixture(t)
  for (const interrupt of [
    () => { for (const clientX of [45, 10]) fire(window, 'pointermove', { pointerId: 7, buttons: 1, clientX }) },
    ...['pointerup', 'pointercancel', 'scroll', 'blur', 'keydown', 'pointerdown'].map(type => () => fire(window, type)),
    ...['lostpointercapture', 'pointerleave', 'blur'].map(type => () => fire(icon, type)),
    () => fire(document, 'visibilitychange'), stop => stop(),
  ]) {
    const stop = start()
    t.mock.timers.tick(2999)
    interrupt(stop)
    t.mock.timers.tick(3000)
    assert.deepEqual(calls.splice(0), ['finish'])
  }
})

test('按键重复不重启计时，提前松开和计时到期失去焦点不解锁', t => {
  const { calls, start, fire } = fixture(t)
  start({ key: ' ' })
  t.mock.timers.tick(2500)
  fire(window, 'keydown', { key: ' ', repeat: true })
  t.mock.timers.tick(500)
  start({ key: 'Enter' })
  fire(window, 'keyup')
  t.mock.timers.tick(3000)
  start({ key: 'Enter' })
  document.activeElement = null
  t.mock.timers.tick(3000)
  assert.deepEqual(calls, ['finish', 'unlock', 'finish', 'finish'])
})
