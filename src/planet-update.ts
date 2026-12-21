import { reactive } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { confirmDataShell, update } from './updates.ts'
import type { Snapshot } from './runtime-data.ts'

type Prepare = (snapshot: Snapshot, activate: boolean) => Promise<unknown>
const prepare: Prepare = async (snapshot, activate) => {
  const { prepareData } = await import('./runtime-data.ts')
  await prepareData(snapshot, activate)
}

// Vue 只跟踪状态，避免给整份资料创建响应式代理。
const stages = {
  checking: '正在请求资料版本信息',
  indexing: '正在获取资料下载清单',
  downloading: '正在下载游戏资料',
  verifying: '正在校验游戏资料',
}
interface DataProgress { phase: keyof typeof stages; downloaded: number; total: number }
export const planet = reactive({ active: 0, pending: 0, busy: false, status: '', error: '', upgradeRequired: false, progress: null as DataProgress | null })

function problem(error: unknown) {
  return (typeof error === 'string' ? error : error instanceof Error ? error.message : '') || '暂时无法获取游戏资料，请稍后重试。'
}

function needsToolboxUpgrade(error: unknown) {
  return problem(error).startsWith('data_schema_incompatible:')
}

function saveProblem(error: unknown) {
  if (needsToolboxUpgrade(error)) {
    planet.upgradeRequired = true
    planet.error = ''
  } else {
    planet.error = problem(error)
  }
}

// 下载可跨设置页切换，监听器与本次请求共用生命周期。缓存命中时不会产生下载事件。
async function fetchSnapshot(knownSequence?: number) {
  let active = true
  const stop = await listen<DataProgress>('planet-data-progress', ({ payload }) => {
    if (!active) return
    planet.progress = payload.phase === 'downloading' || payload.phase === 'verifying' ? payload : null
    planet.status = stages[payload.phase]
  }).catch(() => undefined)
  try {
    const args = knownSequence ? { refresh: true, knownSequence } : { refresh: true }
    return await invoke<Snapshot | null>('planet_data', args)
  } finally {
    active = false
    planet.progress = null
    if (stop) await Promise.resolve(stop()).catch(() => {})
  }
}

async function download(activate: boolean, convert: Prepare) {
  planet.status = stages.checking
  // 只有运行中的完整资料才可复用同版响应。冷启动和本地修复必须请求完整快照。
  const current = planet.pending || planet.active
  const snapshot = await fetchSnapshot(activate ? undefined : current)
  if (!snapshot) throw Error('未能获取可用的游戏资料。')
  const { sequence } = snapshot
  if (sequence < current) throw Error('下载的资料版本低于本地版本。')
  if (!activate && sequence === current) return
  planet.status = `正在核对资料 data-${sequence}`
  await convert(snapshot, activate)
  await invoke('planet_accept', { sequence })
  if (activate) planet.active = sequence
  else planet.pending = sequence
}

// 返回值表示本次从缓存启动，应在主界面挂载后进行一次静默检查。
export async function loadPlanetData(convert: Prepare = prepare) {
  planet.busy = true
  planet.error = ''
  planet.upgradeRequired = false
  planet.status = '正在读取本地资料'
  try {
    const cached = await invoke<Snapshot | null>('planet_data', { refresh: false })
    if (cached) {
      try {
        planet.status = '正在整理本地资料'
        await convert(cached, true)
        planet.active = cached.sequence
        return true
      } catch (error) {
        console.warn('本地资料无法使用，尝试重新下载', error)
      }
    }
    // 加载页已挂载，先完成程序更新握手，不能让网络影响升级回执。
    await confirmDataShell()
    await download(true, convert)
    return false
  } catch (error) {
    await confirmDataShell()
    saveProblem(error)
    if (planet.upgradeRequired) planet.error = '游戏资料结构已更新，请升级工具箱后再重试。'
    throw error
  } finally {
    planet.status = ''
    planet.busy = false
  }
}

export async function checkPlanetData(convert: Prepare = prepare) {
  if (!planet.active || planet.busy || update.installing) return
  planet.busy = true
  planet.error = ''
  planet.upgradeRequired = false
  try {
    await download(false, convert)
    planet.status = planet.pending ? '' : '游戏资料已是最新版本'
  } catch (error) {
    planet.status = ''
    saveProblem(error)
    if (planet.upgradeRequired) planet.error = '游戏资料结构已更新，请升级工具箱后再重试。'
  } finally { planet.busy = false }
}
