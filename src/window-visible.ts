import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

// WebView2 收起到托盘时不一定触发 visibilitychange。先订阅，再查询，迟到的查询不能覆盖事件。
export function useWindowVisible(native: boolean) {
  const visible = ref(!native && !document.hidden)
  let shown = !native
  let revision = 0
  let disposed = false
  let stop: (() => void) | undefined
  function sync() { visible.value = shown && !document.hidden }
  function changed(value: boolean) {
    revision++
    shown = value
    sync()
  }
  async function query() {
    const pending = ++revision
    try {
      const value = await invoke<boolean>('toolbox_visible')
      if (!disposed && pending === revision) changed(value)
    } catch { if (!disposed && pending === revision) changed(document.hasFocus()) }
  }
  onMounted(async () => {
    document.addEventListener('visibilitychange', sync)
    if (!native) return
    window.addEventListener('focus', query)
    try {
      stop = await listen<boolean>('toolbox-visibility', event => changed(event.payload))
    } catch { /* 保留焦点和文档显隐检测 */ }
    if (disposed) stop?.()
    else await query()
  })
  onUnmounted(() => {
    disposed = true
    document.removeEventListener('visibilitychange', sync)
    window.removeEventListener('focus', query)
    stop?.()
  })
  return visible
}
