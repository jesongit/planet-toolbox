import { invoke } from '@tauri-apps/api/core'
import { onMounted, onUnmounted, ref, shallowRef, watch, type Ref } from 'vue'
import type { Item } from './catalog-core'
import type { Preferences } from './preferences'
import type { startMarket } from './market-refresh'

async function loadMarket() {
  const [{ marketItem }, { startMarket }] = await Promise.all([import('./market-directory.ts'), import('./market-refresh.ts')])
  return { marketItem, startMarket }
}

export function useMarket(prefs: Preferences, demand: Ref<boolean>, visible: Ref<boolean>, load = loadMarket) {
  const rows = shallowRef<Item[]>([])
  const busy = ref(false)
  const status = ref('')
  let market: ReturnType<typeof startMarket> | undefined
  let disposed = false
  let manual = false
  const active = () => visible.value && demand.value
  async function sync() {
    if (!visible.value) manual = false
    if (market) {
      if (active()) market.resume()
      else market.pause()
      return
    }
    if (busy.value || (!active() && !manual)) return
    busy.value = true
    status.value = '读取中'
    try {
      const { marketItem, startMarket } = await load()
      if (disposed || (!active() && !manual)) { status.value = ''; return }
      market = startMarket((section, fresh) => invoke('read_market', { section, fresh }), marketItem,
        (items, pending, message) => {
          rows.value = items
          busy.value = pending
          status.value = message
        }, prefs.minutes, active() && !manual)
      if (manual) {
        market.refresh()
        if (active()) market.resume()
      }
    } catch { status.value = '市场目录加载失败，请重试' }
    finally {
      manual = false
      if (!market) busy.value = false
    }
  }
  function refresh() {
    if (!visible.value || busy.value || disposed) return
    if (market) return market.refresh()
    manual = true
    void sync()
  }
  watch(() => prefs.minutes, minutes => market?.setMinutes(minutes))
  watch([demand, visible], sync)
  onMounted(() => {
    void sync()
    window.addEventListener('focus', sync)
  })
  onUnmounted(() => {
    disposed = true
    window.removeEventListener('focus', sync)
    market?.stop()
  })
  return { rows, busy, status, refresh }
}
