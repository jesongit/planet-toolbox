import { scan } from './capture-engine.ts'

self.onmessage = async ({ data: { id, frame, auto } }) => {
  try {
    const result = await scan(frame, auto)
    self.postMessage({ id, result })
  } catch (error) {
    self.postMessage({ id, error: error instanceof Error ? error.message : '截图识别失败' })
  }
}
// Only transfer a frame after the local script and its imports have loaded.
self.postMessage({ ready: true })
