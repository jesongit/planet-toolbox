import { scan } from './capture-engine.ts'

self.onmessage = ({ data: { items } }) => {
  if (!Array.isArray(items) || !items.length) throw Error('缺少图鉴识别词表')
  self.onmessage = async ({ data: { id, frame, auto } }) => {
    try {
      const result = await scan(items, frame, auto)
      self.postMessage({ id, result })
    } catch (error) {
      self.postMessage({ id, error: error instanceof Error ? error.message : '截图识别失败' })
    }
  }
  self.postMessage({ ready: true })
}
