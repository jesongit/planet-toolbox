import type { Scan, UnlockResult } from './capture.ts'
import { items } from './recognition-items.ts'

import type { ShopListingScan } from './shop-listing.ts'

type Result = UnlockResult | ShopListingScan
type Job = { resolve: (value: Result) => void; reject: (reason: Error) => void }
let worker: Worker | undefined
let starting: Promise<Worker | undefined> | undefined
let generation = 0, serial = 0
const jobs = new Map<number, Job>()

export function stopCapture() {
  generation++
  worker?.terminate()
  worker = starting = undefined
  for (const job of jobs.values()) job.reject(Error('截图识别已停止'))
  jobs.clear()
}

function start() {
  return new Promise<Worker | undefined>(resolve => {
    let instance: Worker
    try {
      instance = new Worker(new URL('./capture-worker.ts', import.meta.url), { type: 'module' })
    } catch {
      // Older WebViews can reject worker creation. The same engine works locally.
      resolve(undefined)
      return
    }
    worker = instance
    const timeout = setTimeout(() => {
      if (instance === worker && jobs.has(0)) unavailable()
    }, 5000)
    jobs.set(0, {
      resolve: () => { clearTimeout(timeout); resolve(instance) },
      reject: () => { clearTimeout(timeout); resolve(undefined) },
    })
    instance.onmessage = ({ data }) => {
      if (instance !== worker) return
      const id = data.ready ? 0 : data.id
      const job = jobs.get(id)
      jobs.delete(id)
      if (data.error !== undefined) job?.reject(Error(data.error))
      else job?.resolve(data.result)
    }
    function unavailable() {
      if (instance !== worker) return
      if (jobs.has(0)) {
        clearTimeout(timeout)
        instance.terminate()
        worker = undefined
        jobs.delete(0)
        resolve(undefined)
      } else stopCapture() // A transferred frame cannot be retried on the main thread.
    }
    instance.onerror = instance.onmessageerror = unavailable
    // 只复制本次启动已校验的词表，收到就绪回执后才转移截图。
    try { instance.postMessage({ items }) } catch { unavailable() }
  })
}

async function run(frame?: ArrayBuffer, auto = true): Promise<Result> {
  const current = generation
  const instance = await (starting ??= start())
  if (current !== generation) throw Error('截图识别已停止')
  if (!instance) {
    const engine = await import('./capture-engine.ts')
    if (current !== generation) throw Error('截图识别已停止')
    const result = await engine.scan(items, frame, auto)
    if (current !== generation) throw Error('截图识别已停止')
    return result
  }
  return new Promise((resolve, reject) => {
    const id = ++serial
    instance.postMessage({ id, frame, auto }, frame ? [frame] : [])
    const timeout = setTimeout(stopCapture, 15000)
    jobs.set(id, {
      resolve: result => { clearTimeout(timeout); resolve(result) },
      reject: error => { clearTimeout(timeout); reject(error) },
    })
  })
}

export async function warmCapture(): Promise<void> { await run() }
export function scanFrame(frame: ArrayBuffer, auto: true): Promise<UnlockResult>
export function scanFrame(frame: ArrayBuffer, auto: false): Promise<Scan | ShopListingScan>
export function scanFrame(frame: ArrayBuffer, auto: boolean) { return run(frame, auto) }
