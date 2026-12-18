import { invoke } from '@tauri-apps/api/core'
import development from './data/development.ts'
import type { prepare } from './data/prepare.ts'

export type Snapshot = { sequence: number; schemaVersion: string; files: Record<string, unknown> }
export let { items, journal, recognition, market, atlas } = development

async function convert(files: Snapshot['files']) {
  let worker: Worker
  try {
    worker = new Worker(new URL('./data/prepare-worker.ts', import.meta.url), { type: 'module' })
  } catch {
    // 部分 WebView 不支持模块 Worker，使用同一套转换与校验逻辑。
    return (await import('./data/prepare.ts')).prepare(files)
  }
  let timeout: ReturnType<typeof setTimeout> | undefined
  try {
    return await new Promise<ReturnType<typeof prepare>>((resolve, reject) => {
      timeout = setTimeout(() => reject(Error('游戏资料处理超时')), 60000)
      worker.onerror = worker.onmessageerror = () => reject(Error('无法加载游戏资料转换器'))
      worker.onmessage = ({ data }) => data.error ? reject(Error(data.error)) : resolve(data)
      worker.postMessage(files)
    })
  } finally {
    clearTimeout(timeout)
    worker.terminate()
  }
}

// 仅在动态导入 App 前激活，签收失败可重试。后台检查新版不改变当前会话。
let activating = false
export async function prepareData(snapshot: Snapshot, activate: boolean): Promise<void> {
  const { sequence, schemaVersion, files } = snapshot
  const version = /^1\.(0|[1-9]\d*)\.(?:0|[1-9]\d*)$/.exec(schemaVersion)
  if (!Number.isSafeInteger(sequence) || sequence < 1 || !version || Number(version[1]) < 2 || !files || typeof files !== 'object') {
    throw Error('游戏资料版本或结构无效')
  }
  if (activate && activating) throw Error('正在准备游戏资料')
  if (activate) activating = true
  try {
    const { data, ids } = await convert(files)
    if (!activate) return
    await invoke('planet_images', { sequence, ids })
    ;({ items, journal, recognition, market, atlas } = data)
  } finally {
    if (activate) activating = false
  }
}
