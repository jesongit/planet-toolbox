import { ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'

const key = 'xingjian.toolbox.pinned'
export const pinned = ref(false)
export const pinBusy = ref(true)
let ready: Promise<boolean> | undefined

// 资料页与主界面共用一次恢复，避免切换页面时覆盖刚点过的图钉。
export function restorePin() {
  return ready ??= (async () => {
    try {
      pinned.value = await invoke<boolean>('is_pinned')
      const saved = localStorage.getItem(key)
      if ((saved === 'true' || saved === 'false') && pinned.value !== (saved === 'true')) {
        await invoke('set_pinned', { pinned: saved === 'true' })
        pinned.value = saved === 'true'
      }
      return true
    } catch { return false }
    finally { pinBusy.value = false }
  })()
}

export async function togglePin(notify: (message:string) => unknown) {
  if (pinBusy.value) return
  pinBusy.value = true
  const next = !pinned.value
  try {
    await invoke('set_pinned', { pinned: next })
    pinned.value = next
    try { localStorage.setItem(key, String(next)) }
    catch { notify('置顶偏好只在本次运行生效'); return }
    notify(next ? '工具箱已置顶 · Alt+Q 收起' : '已取消置顶 · 切回游戏自动收起')
  } catch { notify('切换置顶失败，请重试') }
  finally { pinBusy.value = false }
}
