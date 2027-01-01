import { ref, shallowRef } from 'vue'
import { journalTrace } from './journal-actions.ts'
import { describeEnvironment, compareReports, type Environment } from './environment-diagnosis.ts'

type Status = { enabled: boolean; cpu: number | null; memory: number | null; error: string }
type Request = {
  (command: 'diagnostics_status' | 'diagnostics_set', args?: { enabled: boolean }): Promise<Status>
  (command: 'diagnostics_open'): Promise<void>
  (command: 'diagnostics_environment'): Promise<Environment>
  (command: 'enhanced_notice', args: { feature: 'diagnostics'; message: string; progress: boolean }): Promise<string>
}
export const refreshSeconds = 5

export function useDiagnostics(request: Request) {
  const status = ref<Status>({ enabled: false, cpu: null, memory: null, error: '' })
  const ready = ref(false), saving = ref(false), opening = ref(false)
  const readError = ref(''), actionError = ref('')
  const folderMessage = ref(''), folderFailed = ref(false)
  const diagnosing = ref(false), environmentError = ref('')
  const environment = shallowRef<ReturnType<typeof describeEnvironment>>()
  const comparing = ref(false), compareError = ref('')
  const comparison = shallowRef<ReturnType<typeof compareReports>>()
  function clearComparison() {
    comparison.value = undefined
    compareError.value = ''
  }
  let active = false, revision = 0
  let timer: ReturnType<typeof setTimeout> | undefined

  function invalidate() {
    clearTimeout(timer)
    return ++revision
  }

  function schedule() {
    if (active && (status.value.enabled || status.value.error || readError.value)) timer = setTimeout(refresh, refreshSeconds * 1000)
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
    folderMessage.value = ''
    clearComparison()
    environment.value = undefined
    environmentError.value = ''
    if (active) return refresh()
  }

  async function toggle() {
    if (!active || !ready.value || saving.value) return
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

  async function notice(message: string, progress: boolean) {
    try { await request('enhanced_notice', { feature:'diagnostics', message, progress }) }
    catch { /* 原生提示不可用时，设置页仍保留操作结果。 */ }
  }

  async function open(event?: MouseEvent) {
    // 资源管理器可能在双击的第二次点击前就接受请求。
    if (!active || opening.value || (event && event.detail > 1 && !folderFailed.value)) return
    opening.value = true
    folderFailed.value = false
    folderMessage.value = ''
    void notice('正在打开日志目录', true)
    try {
      await request('diagnostics_open')
      folderMessage.value = '已请求系统打开日志目录'
    } catch (reason) {
      folderFailed.value = true
      folderMessage.value = reason === '诊断服务不可用' ? '诊断服务不可用，无法打开日志目录' : '无法打开日志目录，请重试'
    } finally {
      opening.value = false
      void notice(folderMessage.value, false)
    }
  }

  async function diagnose(event?: MouseEvent) {
    if (!active || comparing.value || diagnosing.value || (event && event.detail > 1 && !environmentError.value)) return
    clearComparison()
    diagnosing.value = true
    environmentError.value = ''
    environment.value = undefined
    void notice('正在诊断运行环境', true)
    try {
      const result = describeEnvironment(await request('diagnostics_environment'))
      environment.value = result
      void notice(['环境诊断', result.title, result.code].filter(Boolean).join(' · '), false)
    } catch {
      environmentError.value = '环境诊断失败，请重试'
      void notice(environmentError.value, false)
    } finally { diagnosing.value = false }
  }
  async function compare(files: File[]) {
    const local = environment.value
    if (!active || !local || comparing.value || diagnosing.value) return
    const record = journalTrace()
    record('enhanced_compare_start')
    if (!files.length) {
      record('enhanced_compare_cancelled')
      void notice('已取消日志对照', false)
      return
    }
    clearComparison()
    comparing.value = true
    void notice('正在对照运行日志', true)
    let timer: ReturnType<typeof setTimeout> | undefined
    let timeout = false
    let message = '日志对照已取消'
    try {
      if (files.length > 2 || files.some(f => !f.size || f.size > 256 * 1024)) throw Error()
      const texts = await Promise.race([
        Promise.all(files.map(f => f.text())),
        new Promise<never>((_, reject) => {
          timer = setTimeout(() => { timeout = true; reject(Error()) }, 10000)
        }),
      ])
      if (environment.value !== local) { record('enhanced_compare_stale'); return }
      comparison.value = compareReports(local, texts)
      record('enhanced_compare_done')
      message = '日志对照完成 · ' + comparison.value.differences.length + ' 项差异'
    } catch {
      if (environment.value !== local) { record('enhanced_compare_stale'); return }
      record(timeout ? 'enhanced_compare_timeout' : 'enhanced_compare_invalid')
      message = timeout ? '读取对照日志超时' : '请先在对照电脑点环境诊断，再选择含结果的运行日志（最多两份，每份 256 KiB）'
      compareError.value = message
    } finally {
      clearTimeout(timer)
      comparing.value = false
      void notice(message, false)
    }
  }
  return { compare, comparing, comparison, compareError, status, ready, saving, opening, readError, actionError, folderMessage, folderFailed, setActive, refresh, toggle, open,
    diagnosing, environment, environmentError, diagnose }
}
