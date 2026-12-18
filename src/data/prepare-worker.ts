import { prepare } from './prepare.ts'

self.onmessage = ({ data: files }) => {
  try {
    self.postMessage(prepare(files))
  } catch (error) {
    self.postMessage({ error: error instanceof Error ? error.message : '游戏资料转换失败' })
  }
}
