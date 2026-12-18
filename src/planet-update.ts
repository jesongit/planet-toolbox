import { reactive } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { confirmDataShell, update } from './updates.ts'
import type { Snapshot } from './runtime-data.ts'

type Prepare = (snapshot: Snapshot, activate: boolean) => Promise<unknown>
const prepare: Prepare = async (snapshot, activate) => {
  const { prepareData } = await import('./runtime-data.ts')
  await prepareData(snapshot, activate)
}

// Vue 只跟踪状态，避免给整份资料创建响应式代理。
export const planet = reactive({ active: 0, pending: 0, busy: false, status: '', error: '' })

function problem(error: unknown) {
  return (typeof error === 'string' ? error : error instanceof Error ? error.message : '') || '暂时无法获取游戏资料，请稍后重试。'
}

async function download(activate: boolean, convert: Prepare) {
  planet.status = activate ? '正在下载游戏资料' : '正在检查资料更新'
  const snapshot = await invoke<Snapshot | null>('planet_data', { refresh: true })
  if (!snapshot) throw Error('未能获取可用的游戏资料。')
  const { sequence } = snapshot
  const current = planet.pending || planet.active
  if (sequence < current) throw Error('下载的资料版本低于本地版本。')
  if (sequence === current) return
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
  planet.status = '正在读取本地资料'
  try {
    const cached = await invoke<Snapshot | null>('planet_data', { refresh: false })
    if (cached) {
      try {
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
    planet.error = problem(error)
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
  try {
    await download(false, convert)
    planet.status = planet.pending ? '' : '游戏资料已是最新版本'
  } catch (error) {
    planet.status = ''
    planet.error = problem(error)
  } finally { planet.busy = false }
}
