type CaptureIO = {
  available: () => boolean
  run: (token: number, current: () => boolean) => Promise<string>
  finish: (token: number, message: string) => Promise<void>
  report: (message: string) => void
  fallback: (message: string) => void
}

// 每个原生请求只能结束一次。取消时不等取帧、模板或存盘，迟到结果不能释放下一次请求。
export function createManualCapture(io: CaptureIO) {
  let active: { token: number } | undefined
  async function finish(token: number, message = '') {
    try { await io.finish(token, message) }
    catch { if (message && !active && io.available()) io.fallback(message) }
  }
  function cancel() {
    if (!active) return
    const { token } = active
    active = undefined
    void finish(token)
  }
  async function receive(token: number) {
    if (!Number.isInteger(token) || token <= 0 || token > 0xffffffff || active?.token === token) return
    if (!io.available()) return finish(token)
    cancel()
    const task = active = { token }
    const current = () => active === task && io.available()
    let message = ''
    try {
      message = await io.run(token, current)
    } catch (error) {
      const reason = typeof error === 'string' ? error : error instanceof Error ? error.message : ''
      message = '图鉴未导入\n' + (reason.replace(/\s+/g, ' ').trim() || '请重试')
    } finally {
      if (active === task) {
        active = undefined
        if (!io.available()) message = ''
        if (message) io.report(message)
        await finish(token, message)
      }
    }
  }
  return { receive, cancel, busy: () => !!active }
}
