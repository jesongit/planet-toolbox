import { invoke } from '@tauri-apps/api/core'
import { onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'
import { marketItem, type Item } from './model.ts'
import { startMarket } from './market-refresh.ts'

import type { Preferences } from './preferences'

export function useMarket(prefs: Preferences) {
  const rows = shallowRef<Item[]>([])
  const busy = ref(false)
  const status = ref('')
  let market: ReturnType<typeof startMarket> | undefined
  watch(() => prefs.minutes, minutes => market?.setMinutes(minutes))
  onMounted(() => {
    market = startMarket((section, fresh) => invoke('read_market', { section, fresh }), marketItem,
      (items, pending, message) => {
        rows.value = items
        busy.value = pending
        status.value = message
      }, prefs.minutes)
    window.addEventListener('focus', market.resume)
    document.addEventListener('visibilitychange', market.resume)
  })
  onUnmounted(() => {
    if (!market) return
    window.removeEventListener('focus', market.resume)
    document.removeEventListener('visibilitychange', market.resume)
    market.stop()
    market = undefined
  })
  return { rows, busy, status, refresh: () => market?.refresh() }
}
