import { ref } from 'vue'

type Status = { enabled: boolean; cpu: number | null; memory: number | null; error: string }
type Request = {
  (command: 'diagnostics_status' | 'diagnostics_set', args?: { enabled: boolean }): Promise<Status>
  (command: 'diagnostics_open'): Promise<void>
}
export const refreshSeconds = 5

export function useDiagnostics(request: Request) {
  const status = ref<Status>({ enabled: false, cpu: null, memory: null, error: '' })
  const ready = ref(false), saving = ref(false), opening = ref(false)
  const readError = ref(''), actionError = ref('')
  let active = false, revision = 0
  let timer: ReturnType<typeof setTimeout> | undefined

  function invalidate() {
    clearTimeout(timer)
    return ++revision
  }

  function schedule() {
    if (active && (status.value.enabled || readError.value)) timer = setTimeout(refresh, refreshSeconds * 1000)
  }

  async function refresh() {
    if (!active || saving.value) return
    const at = invalidate()
    try {
      const result = await request('diagnostics_status')
      if (at !== revision) return
      status.value = result
      ready.value = true
      readError.value = ''
    } catch {
      if (at !== revision) return
      readError.value = '无法读取调试状态，稍后自动重试。'
    }
    if (at === revision) schedule()
  }

  function setActive(value: boolean) {
    active = value
    invalidate()
    ready.value = false
    if (active) return refresh()
  }

  async function toggle() {
    if (!active || !ready.value || saving.value || opening.value) return
    const at = invalidate()
    saving.value = true
    actionError.value = ''
    try {
      const result = await request('diagnostics_set', { enabled: !status.value.enabled })
      if (at === revision) {
        status.value = result
        readError.value = ''
      }
    } catch (reason) {
      actionError.value = typeof reason === 'string' && reason || '设置调试日志失败，请重试。'
    } finally {
      saving.value = false
    }
    // 重新进入设置时，等上一次写入结束再读取原生状态。
    if (at !== revision || actionError.value) return refresh()
    schedule()
  }

  async function open() {
    if (!active || !ready.value || saving.value || opening.value) return
    opening.value = true
    actionError.value = ''
    try {
      await request('diagnostics_open')
    } catch (reason) {
      actionError.value = typeof reason === 'string' && reason || '无法打开日志目录，请重试。'
    } finally {
      opening.value = false
    }
  }
  return { status, ready, saving, opening, readError, actionError, setActive, refresh, toggle, open }
}
