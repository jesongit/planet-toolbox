import { computed, nextTick, onMounted, onUnmounted, reactive } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import pkg from '../package.json' with { type: 'json' }

interface Release { current: string; version: string; available: boolean; notes: string; size: number }
interface Progress { phase: 'downloading' | 'verifying' | 'restarting'; downloaded: number; total: number }
const preference = 'xingjian.toolbox.update.auto'
const state = reactive({
  version: pkg.version, checking: false, installing: false, automatic: true,
  release: null as Release | null, progress: null as Progress | null,
  status: '', recovery: '', checked: '',
})
export const update = state
export const available = computed(() => state.release?.available && !state.installing)

export function toggleAutomatic() {
  state.automatic = !state.automatic
  try { localStorage.setItem(preference, String(state.automatic)) }
  catch { state.status = '自动检查设置仅本次有效' }
  if (state.automatic) void checkUpdate(true)
}

export async function checkUpdate(background = false) {
  if (state.checking || state.installing) return
  state.checking = true
  if (!background) state.status = ''
  try {
    const release = await invoke<Release>('check_update')
    state.release = release
    state.version = release.current
    state.checked = new Date().toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })
    state.status = release.available ? `发现新版本 v${release.version}` : '当前已是最新版本'
  } catch (error) {
    if (background && (error === '更新连接失败' || error === '无法初始化更新连接')) return
    state.status = typeof error === 'string' ? error : '检查更新失败'
  } finally { state.checking = false }
}

export async function installUpdate() {
  if (state.checking || state.installing || !state.release?.available) return
  state.installing = true
  state.status = '正在核对版本…'
  state.progress = null
  try {
    const { flushRecords } = await import('./records.ts')
    await flushRecords()
    await invoke('install_update', { version: state.release.version })
    state.status = '正在备份，重启后请从托盘打开'
  } catch (error) {
    state.status = typeof error === 'string' ? error : '更新中断，请重试'
    state.progress = null
    state.installing = false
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
}

export function useUpdates(native: boolean, ready: Promise<boolean>) {
  if (!native) return
  let initial: number, repeat: number, stop: (() => void) | undefined, disposed = false
  function background() { if (state.automatic && !disposed) void checkUpdate(true) }
  onMounted(async () => {
    await nextTick()
    try { state.automatic = localStorage.getItem(preference) !== 'false' } catch { /* 默认检查 */ }
    await confirmStartup(ready, () => disposed)
    if (disposed) return
    try {
      stop = await listen<Progress>('update-progress', ({ payload }) => {
        state.progress = payload
        state.status = { downloading: '正在下载', verifying: '正在校验更新包', restarting: '正在备份并重启至托盘' }[payload.phase]
      })
    } catch { state.status = '暂时无法显示下载进度' }
    if (disposed) { stop?.(); return }
    initial = window.setTimeout(background, 12_000)
    repeat = window.setInterval(background, 6 * 60 * 60 * 1000)
  })
  onUnmounted(() => { disposed = true; stop?.(); clearTimeout(initial); clearInterval(repeat) })
}
