import { ref } from 'vue'

const lastCheckKey = 'xingjian.toolbox.httpCache.lastCheck'
const checkInterval = 24 * 60 * 60 * 1000

// 仅在启动握手完成后的空闲时段调用。原生端只扫描网页缓存，避免遍历图片和备份。
export async function checkIdleCache(
  invoke: (command: string, args: { automatic: boolean }) => Promise<unknown>,
  blocked: () => boolean,
  storage: Pick<Storage, 'getItem' | 'setItem'>,
  now = Date.now(),
) {
  try {
    if (blocked()) return
    const last = Number(storage.getItem(lastCheckKey))
    if (last > 0 && now >= last && now - last < checkInterval) return
    storage.setItem(lastCheckKey, String(now))
    await invoke('clear_disk_cache', { automatic: true })
  } catch { /* 统计、存储或 WebView2 不可用都不影响使用。 */ }
}

export function useStorage(invoke: <T>(command: string) => Promise<T>, installing: () => boolean) {
  const usage = ref<StorageUsage>()
  const busy = ref(false)
  const message = ref('')
  const error = ref('')
  async function load(clear = false) {
    if (busy.value || (clear && installing())) return
    busy.value = true
    message.value = ''
    error.value = ''
    try {
      if (clear) {
        await invoke('clear_disk_cache')
        message.value = '已清理网页磁盘缓存，代码缓存可能保留。'
      }
      usage.value = await invoke<StorageUsage>('storage_usage')
    } catch (e) {
      usage.value = undefined
      error.value = typeof e === 'string' ? e : '操作失败，请稍后重试。'
    } finally {
      busy.value = false
    }
  }
  return { usage, busy, message, error, load }
}

export const storageRows = [
  ['cache', '网页磁盘缓存（估算）'],
  ['codeCache', 'WebView2 代码缓存'],
  ['planetData', '游戏资料'],
  ['planetImages', '游戏图片'],
  ['records', '手账、每日与提醒'],
  ['logs', '诊断日志'],
  ['other', '偏好与其他应用数据'],
  ['backups', '更新备份'],
  ['screenshots', 'Alt+S 截图'],
] as const
export type StorageUsage = Record<typeof storageRows[number][0], number> & { partial: boolean }

export function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)} KiB`
  if (bytes < 1024 ** 3) return `${(bytes / 1024 ** 2).toFixed(1)} MiB`
  return `${(bytes / 1024 ** 3).toFixed(2)} GiB`
}
