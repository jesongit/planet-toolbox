import { computed, nextTick, onMounted, onUnmounted, reactive, watch, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import pkg from '../package.json' with { type: 'json' }

interface DownloadNode { id: string; github: boolean }
interface Release { current: string; version: string; available: boolean; notes: string; size: number; nodes: DownloadNode[] }
const phases = {
  downloading: '正在下载更新包',
  verifying: '正在校验更新包…',
  preparing: '校验通过，正在启动更新助手…',
  restarting: '正在备份、安装并重启，完成后请从托盘打开工具箱。',
}
interface Progress { phase: keyof typeof phases; downloaded: number; total: number }
export function mib(bytes: number) {
  return (bytes / 1048576).toFixed(2) + ' MiB'
}
export function downloadDetails(downloaded: number, total: number, images = false) {
  const known = Number.isSafeInteger(total) && total > 0 && downloaded <= total
  const amount = images ? `离线图片 ${downloaded}` : mib(downloaded)
  // 按实际字节数向下取整，最后一个字节到达前不显示 100%。
  if (!known) return { text: amount, percentage: null }
  return {
    text: `${amount} / ${images ? total : mib(total)}`,
    percentage: Math.floor(downloaded * 100 / total),
  }
}
const preference = 'xingjian.toolbox.update.auto'
const skipKey = 'xingjian.toolbox.update.skipped'
const state = reactive({
  visible: false, skipped: '', promptVersion: '', skipError: '',
  version: pkg.version, checking: false, installing: false, automatic: true,
  downloading: '', downloadMessage: '', downloadError: '',
  release: null as Release | null, progress: null as Progress | null,
  status: '', installError: '', recovery: '', checked: '', startupFinished: false,
})
export const update = state
// Only reorder the buttons. Automatic updates keep the signed catalog's priority.
export const downloadNodes = computed(() => {
  const nodes = state.release?.nodes ?? []
  const mirrors = nodes.filter(node => !node.github)
    .map(({ id }, i) => ({ id, name: `节点${i + 1}` }))
  const github = nodes.find(node => node.github)
  if (github) mirrors.unshift({ id: github.id, name: 'Github' })
  return mirrors
})
export const updateBusy = computed(() => state.checking || state.installing || !!state.downloading)
export const available = computed(() => state.release?.available && !state.installing)

// Signed manifests use stable three-part versions. Compare numerically (1.0.10 > 1.0.9).
function parts(version: string) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) return null
  const values = version.split('.').map(Number)
  return values.every(Number.isSafeInteger) ? values : null
}
function newer(version: string, previous: string) {
  const a = parts(version), b = parts(previous)
  if (!a || !b) return false
  const index = a.findIndex((value, i) => value !== b[i])
  return index >= 0 && a[index] > b[index]
}
export const promptedRelease = computed(() => {
  const r = state.release
  return state.visible && state.automatic && state.startupFinished && r?.available && r.version === state.promptVersion
    && newer(r.version, r.current) && (!state.skipped || newer(r.version, state.skipped)) ? r : null
})
export function deferUpdate() {
  if (state.installing) return
  state.promptVersion = ''
  state.skipError = ''
}
export function skipUpdate() {
  const release = promptedRelease.value
  if (!release || state.installing) return
  try { localStorage.setItem(skipKey, release.version) }
  catch { state.skipError = '无法保存跳过设置，请重试或关闭本次提示。'; return }
  state.skipped = release.version
  deferUpdate()
}

export function toggleAutomatic() {
  state.automatic = !state.automatic
  try { localStorage.setItem(preference, String(state.automatic)) }
  catch { state.status = '自动检查设置仅本次有效' }
  if (state.automatic) void checkUpdate(true, true)
  else deferUpdate()
}

let promptRequested = false
export async function checkUpdate(background = false, prompt = false) {
  if (state.installing || state.downloading) return
  if (background && prompt) promptRequested = true
  if (state.checking) return
  state.checking = true
  if (!background) {
    state.status = ''
    state.installError = ''
    state.downloadMessage = state.downloadError = ''
  }
  try {
    const release = await invoke<Release>('check_update')
    if (release.version !== state.promptVersion) deferUpdate()
    state.release = release
    if (promptRequested && state.visible && state.automatic && release.available) state.promptVersion = release.version
    state.version = release.current
    state.checked = new Date().toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })
    state.status = release.available ? `发现新版本 v${release.version}` : '当前已是最新版本'
  } catch (error) {
    if (background && (error === '更新连接失败' || error === '无法初始化更新连接')) return
    deferUpdate()
    state.release = null
    state.status = typeof error === 'string' ? error : '检查更新失败'
  } finally { promptRequested = false; state.checking = false }
}

// Ignore late events from a finished transfer, even if unlisten fails.
async function progressListener() {
  let active = true
  const stop = await listen<Progress>('update-progress', ({ payload }) => {
    if (!active) return
    state.progress = payload
    if (state.downloading) state.downloadMessage = phases[payload.phase]
    else state.status = phases[payload.phase]
  }).catch(() => undefined)
  if (!stop) return
  return async () => {
    active = false
    await Promise.resolve().then(stop).catch(() => {})
  }
}

export async function downloadUpdate(id: string) {
  const release = state.release
  const node = downloadNodes.value.find(n => n.id === id)
  if (updateBusy.value || !release || !node) return
  state.downloading = id
  state.downloadError = ''
  state.downloadMessage = '正在核对版本和下载节点…'
  state.progress = null
  let stop
  try {
    stop = await progressListener()
    if (!stop) state.downloadMessage = '正在下载，暂时无法显示进度…'
    const file = await invoke<string>('download_update', { version: release.version, node: id })
    state.downloadMessage = `已保存到「下载」文件夹 · ${file}`
  } catch (error) {
    state.downloadMessage = ''
    const reason = typeof error === 'string' ? error : error instanceof Error ? error.message : '请稍后重试'
    state.downloadError = `${node.name} 下载失败，${reason}`
  } finally {
    await stop?.()
    state.progress = null
    state.downloading = ''
  }
}

export async function installUpdate() {
  if (updateBusy.value || !state.release?.available) return
  const { version } = state.release
  state.installing = true
  state.installError = ''
  state.downloadMessage = state.downloadError = ''
  state.status = '正在等待本机记录保存…'
  state.progress = null
  let stop
  try {
    const { flushRecords } = await import('./records.ts')
    await flushRecords()
    stop = await progressListener()
    state.status = stop ? '正在核对版本…' : '正在更新，暂时无法显示进度…'
    await invoke('install_update', { version })
    // 原生端确认助手就绪后负责退出，前端不重复退出或解锁安装按钮。
    state.progress = null
    state.status = phases.restarting
  } catch (error) {
    state.installError = (typeof error === 'string' ? error : error instanceof Error ? error.message : '') || '请重新检查更新后再试。'
    state.status = ''
    state.progress = null
    state.installing = false
  } finally {
    await stop?.()
  }
}

// 首次下载时还没有条目和别名表。只读检查原生记录，不触发迁移或按空图鉴整理手账。
async function checkLocalRecords() {
  await Promise.all(['journal', 'daily', 'reminder'].map(async name => {
    const raw = await invoke<string | null>('read_record', { name })
    if (raw !== null) {
      const record = JSON.parse(raw)
      if (!record || typeof record !== 'object' || Array.isArray(record)) throw Error('本机记录格式异常')
    }
    if (await invoke<string | null>('read_record', { name }) !== raw) throw Error('本机记录读回不一致')
  }))
  return true
}

// 挂载失败和异步读回共享一次性确认，失败后不得再发送成功信号。
let confirmed = false, deferredTools = false
// 设置读取异常只禁止清理，不能让正常的程序升级回滚或停用辅助。
let keepBackups = false
export function preserveBackups() { keepBackups = true }

// 只在启动握手前等待已发出的读取。超时后固定保留备份，迟到的成功结果不再授权。
export async function waitForSettings(reads: Promise<boolean>[], timeout = 500): Promise<boolean> {
  if (!reads.length) return false
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    return await Promise.race([
      Promise.all(reads).then(results => results.every(Boolean)),
      new Promise<boolean>(resolve => { timer = setTimeout(() => resolve(false), timeout) }),
    ])
  } catch { return false }
  finally { clearTimeout(timer) }
}

export async function confirmDataShell() {
  if (!confirmed) await confirmStartup(checkLocalRecords(), undefined, true)
}
export async function confirmStartup(ready: Promise<boolean>, disposed: () => boolean = () => false, deferTools = false,
  settingsReady?: () => boolean) {
  const ok = await ready.catch(() => false)
  await nextTick()
  if (disposed()) return
  function cleanupOptions() {
    try {
      if (!keepBackups && !state.recovery && settingsReady?.() === true) return { allowCleanup: true }
    } catch { preserveBackups() }
  }
  if (confirmed) {
    // 资料页已签收升级。App 完成手账解析、挂载识别监听器后才允许恢复辅助。
    if (!deferredTools || deferTools) return
    deferredTools = false
    try {
      if (ok) await invoke('planet_tools_ready', cleanupOptions())
      else state.recovery ||= '本机记录未能正常读取，辅助功能未恢复'
    } catch { state.recovery ||= '无法恢复辅助功能，请重新打开工具箱' }
    finally { state.startupFinished = true }
    return
  }
  confirmed = true
  try {
    const options = !ok ? { failed: true } : deferTools ? { deferTools: true } : cleanupOptions()
    state.recovery = await invoke<string | null>('update_ready', options) || ''
    deferredTools = ok && deferTools
    if (!ok && !state.recovery) state.recovery = '本机记录未能正常读取，启动验证未通过'
  } catch { state.recovery = '无法确认本次启动状态，请重新打开工具箱' }
  finally { state.startupFinished = !deferredTools }
}

export function useUpdates(native: boolean, ready: Promise<boolean>, visible: Ref<boolean>, settingsReady?: () => boolean) {
  if (!native) return
  let repeat: number, disposed = false, started = false
  function background(prompt: boolean) {
    if (started && !disposed && state.automatic) void checkUpdate(true, prompt)
  }
  watch(visible, shown => {
    state.visible = shown
    if (!shown) deferUpdate()
    else background(true)
  }, { flush: 'sync', immediate: true })
  onMounted(async () => {
    await nextTick()
    if (disposed) return
    try {
      const automatic = localStorage.getItem(preference)
      if (automatic !== null && automatic !== 'true' && automatic !== 'false') preserveBackups()
      state.automatic = automatic !== 'false'
      const skipped = localStorage.getItem(skipKey)
      if (skipped && parts(skipped)) state.skipped = skipped
      else if (skipped !== null) preserveBackups()
    } catch { preserveBackups() }
    await confirmStartup(ready, () => disposed, false, settingsReady)
    if (disposed) return
    started = true
    background(true)
    repeat = window.setInterval(() => background(false), 6 * 60 * 60 * 1000)
  })
  onUnmounted(() => { disposed = true; state.visible = false; deferUpdate(); clearInterval(repeat) })
}
