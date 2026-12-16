import { computed, nextTick, onMounted, onUnmounted, reactive, watch, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import pkg from '../package.json' with { type: 'json' }

interface Release { current: string; version: string; available: boolean; notes: string; size: number }
const phases = {
  downloading: '正在下载',
  verifying: '下载完成，正在校验更新包…',
  preparing: '校验通过，正在启动更新助手…',
  restarting: '正在备份并重启，完成后请从托盘打开工具箱。',
}
interface Progress { phase: keyof typeof phases; downloaded: number; total: number }
const preference = 'xingjian.toolbox.update.auto'
const skipKey = 'xingjian.toolbox.update.skipped'
const state = reactive({
  visible: false, skipped: '', promptVersion: '', skipError: '',
  version: pkg.version, checking: false, installing: false, automatic: true,
  release: null as Release | null, progress: null as Progress | null,
  status: '', installError: '', recovery: '', checked: '', startupFinished: false,
})
export const update = state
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
  if (state.installing) return
  if (background && prompt) promptRequested = true
  if (state.checking) return
  state.checking = true
  if (!background) {
    state.status = ''
    state.installError = ''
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

export async function installUpdate() {
  if (state.checking || state.installing || !state.release?.available) return
  const { version } = state.release
  state.installing = true
  state.installError = ''
  state.status = '正在等待本机记录保存…'
  state.progress = null
  // 每次安装独立监听，失败后晚到的进度不能覆盖错误或下一次尝试。
  let active = true, stop: (() => void) | undefined
  try {
    const { flushRecords } = await import('./records.ts')
    await flushRecords()
    stop = await listen<Progress>('update-progress', ({ payload }) => {
      if (!active) return
      state.progress = payload
      state.status = phases[payload.phase]
    }).catch(() => undefined)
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
    active = false
    if (stop) await Promise.resolve(stop()).catch(() => {})
  }
}

// 挂载失败和异步读回共享一次性确认，失败后不得再发送成功信号。
let confirmed = false
export async function confirmStartup(ready: Promise<boolean>, disposed: () => boolean = () => false) {
  const ok = await ready.catch(() => false)
  await nextTick()
  if (confirmed || disposed()) return
  confirmed = true
  try {
    state.recovery = await invoke<string | null>('update_ready', ok ? undefined : { failed: true }) || ''
    if (!ok && !state.recovery) state.recovery = '本机记录未能正常读取，启动验证未通过'
  } catch { state.recovery = '无法确认本次启动状态，请重新打开工具箱' }
  finally { state.startupFinished = true }
}

export function useUpdates(native: boolean, ready: Promise<boolean>, visible: Ref<boolean>) {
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
      state.automatic = localStorage.getItem(preference) !== 'false'
      const skipped = localStorage.getItem(skipKey)
      if (skipped && parts(skipped)) state.skipped = skipped
    } catch { /* 存储不可用时保留默认设置 */ }
    await confirmStartup(ready, () => disposed)
    if (disposed) return
    started = true
    background(true)
    repeat = window.setInterval(() => background(false), 6 * 60 * 60 * 1000)
  })
  onUnmounted(() => { disposed = true; state.visible = false; deferUpdate(); clearInterval(repeat) })
}
