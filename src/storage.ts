import { ref } from 'vue'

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
        message.value = '已清理，使用中可能重新生成缓存。'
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
