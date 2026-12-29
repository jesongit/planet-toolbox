import { computed, onScopeDispose, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { Item } from './catalog-core.ts'
import type { Entry } from './catalog-search.ts'
import type { enhancedNotices } from './enhanced-notice.ts'
import { journalTrace } from './journal-actions.ts'

type Trace = ReturnType<typeof journalTrace>
type Preferences = { interval: number; pinned: boolean; opacity: number }
type WindowState = { open?: boolean; pinned?: boolean; reason?: string; session?: number }
type Options = {
  account(): string
  session(): number
  authorized(): boolean
  currentAccess(): boolean
  rejected(error: unknown): boolean
  invalid(error: unknown): boolean
  items: Item[]
  show: ReturnType<typeof enhancedNotices>['show']
  schedule(opening: boolean): void
}
const defaults: Preferences = { interval: 0.5, pinned: true, opacity: 100 }
const validInterval = (n: number) => Number.isFinite(n) && n >= .2 && n <= 60 && Number.isInteger(n * 10)
const validOpacity = (n: number) => Number.isInteger(n) && n >= 50 && n <= 100
const categories = new Set(['河鱼', '海鱼', '昆虫', '赶海生物'])

// 设置页与增强页共享本次运行的状态，不在通用快捷键列表或本机偏好中留下入口。
export const panelHotkey = ref<'hidden' | 'off' | 'pending' | 'ready' | 'conflict' | 'failed'>('hidden')
export const panelKeyIssue = computed(() => panelHotkey.value === 'conflict' ? '已占用' : panelHotkey.value === 'failed' ? '不可用' : '')
let keyQueue = Promise.resolve()

// 只发显示所需的生物资料。开发索引的图片路径与正式签名资料使用同一个内容哈希。
export function panelCatalog(items: Item[]) {
  return items.filter(row => row.kind === 'creatures').map((item: Item & Partial<Entry>) => {
    const image = /^http:\/\/planetimg\.localhost\/([a-f0-9]{64})$/.exec(item.icon)
      ?? /^\/icons\/([a-f0-9]{64})\.webp$/.exec(item.icon)
    const cat = item.info.map(line => line.split(' · ', 1)[0]).find(key => categories.has(key)) ?? ''
    const search = [item.initials, item.spelling, item.words?.match(/[a-z]+/gi)?.join(' ')].filter(Boolean).join(' ').slice(0,128)
    return { id: Number(item.id), name: item.name, cat, search, qualityRank: item.qualityRank ?? null,
      icon: image ? 'http://planetimg.localhost/' + image[1] : '' }
  })
}

export function useLocalPanel(options: Options) {
  const available = ref(false), open = ref(false), busy = ref(false)
  const settings = ref({ ...defaults }), status = ref('')
  let stopped = false, changing = 0, probe = 0
  let keySession = 0, keyRevision = 0
  let opening = false, waiting = false
  let windowId = 0, stale = false
  let expiry: ReturnType<typeof setTimeout> | undefined
  const deliveries = new Set<Promise<unknown>>()
  let closedDuringOpen: WindowState | undefined
  let stopListener: (() => void) | undefined
  const storageKey = () => 'xingjian.toolbox.enhanced.panel.v1.' + options.account()
  const current = () => !stopped && available.value && options.authorized() && options.session() && options.currentAccess()

  function report(log: Trace, message: string) {
    status.value = message
    options.show(log, 'panel', message)
  }
  // 旧窗口可以立即关闭。同一会话里再次打开时，先等上一扇窗口的原生投递结束。
  function deliver<T>(task: Promise<T>) {
    deliveries.add(task)
    const done = () => deliveries.delete(task)
    void task.then(done, done)
    return task
  }
  function save(log: Trace, next: Preferences, message: string) {
    settings.value = next
    try {
      localStorage.setItem(storageKey(), JSON.stringify(next))
      log('enhanced_panel_preferences')
      status.value = ''
      options.show(log, 'panel', message)
    } catch {
      log('enhanced_panel_storage')
      report(log, message + '，偏好未保存')
    }
  }
  function finish(log: Trace, feedback: boolean) {
    const wasOpen = open.value
    cancelHold()
    windowId++
    changing++
    open.value = busy.value = waiting = opening = false
    status.value = ''
    log(wasOpen ? 'enhanced_panel_closed' : 'enhanced_panel_cancelled')
    if (wasOpen && !stopped) options.schedule(false)
    if (feedback) options.show(log, 'panel', '已关闭')
  }
  function failed(log: Trace, error: unknown, message: string) {
    log('enhanced_panel_failed')
    if (options.rejected(error) || options.invalid(error)) return
    if (error === 'plugin') message = '插件未通过校验，请检查安装'
    report(log, message)
  }
  // 点击浮窗自身的关闭按钮也要恢复原来的时钟。窗口事件不能启动读取。
  function closed(log: Trace, event: WindowState) {
    const timeout = event.reason === 'timeout'
    finish(log, !timeout)
    if (timeout) {
      log('enhanced_panel_timeout')
      report(log, '插件窗口启动超时，窗口已关闭')
    }
  }
  function updateHotkey(installed: boolean, session: number) {
    const previous = keySession, id = ++keyRevision
    keySession = installed ? session : 0
    panelHotkey.value = !installed ? 'hidden' : !session ? 'off' : 'pending'
    if (!previous && !keySession) return
    const valid = () => id === keyRevision && keySession === session && current() && options.session() === session
    // 注册、释放和重绑串行，旧请求晚返回时不能覆盖新的授权或注销新会话的快捷键。
    keyQueue = keyQueue.then(async () => {
      const log = journalTrace()
      if (previous) {
        try {
          await invoke('local_panel_hotkey', { session:0 })
          log('enhanced_panel_hotkey_released')
        } catch { log('enhanced_panel_hotkey_failed') }
      }
      if (!session || !valid()) return
      try {
        const ok = await invoke<boolean>('local_panel_hotkey', { session })
        if (!valid()) return log('enhanced_panel_hotkey_ignored')
        panelHotkey.value = ok ? 'ready' : 'conflict'
        log(ok ? 'enhanced_panel_hotkey_ready' : 'enhanced_panel_hotkey_conflict')
        if (ok) return
      } catch (error) {
        log('enhanced_panel_hotkey_failed')
        if (!valid() || options.rejected(error) || options.invalid(error)) return
        panelHotkey.value = 'failed'
      }
      options.show(log, 'panel', 'Alt+M ' + panelKeyIssue.value + '，可手动开关')
    })
  }
  function windowChanged(event: WindowState) {
    if (event.reason === 'shortcut') {
      const log = journalTrace()
      if (panelHotkey.value !== 'ready' || !keySession || event.session !== keySession ||
        event.session !== options.session() || !current()) return log('enhanced_panel_hotkey_ignored')
      if (busy.value) return log('enhanced_panel_hotkey_busy')
      log('enhanced_panel_hotkey_pressed')
      return void toggle(log)
    }
    if (typeof event.open !== 'boolean' || (!open.value && !opening)) return
    // 创建失败也会产生关闭事件。等到打开命令返回，优先展示实际的错误原因。
    if (!event.open) {
      if (opening) closedDuringOpen = event
      else closed(journalTrace(), event)
      return
    }
    if (event.reason === 'creature_copied' || event.reason === 'creature_copy_failed') {
      if (current()) options.show(journalTrace(), 'panel', event.reason === 'creature_copied'
        ? '生物名称已复制' : '生物名称复制失败，请重试')
      return
    }
    if (event.reason === 'filters' || event.reason === 'saved') {
      const log = journalTrace()
      log('enhanced_panel_preferences')
      if (event.reason === 'filters') options.show(log, 'panel', '筛选已应用并保存')
      return
    }
    if (event.reason === 'storage' || event.reason === 'unreadable') {
      const log = journalTrace()
      log('enhanced_panel_storage')
      options.show(log, 'panel', event.reason === 'storage' ? '筛选本次生效，未能保存' : '无法读取筛选，已使用默认条件')
      return
    }
    const { pinned } = event
    if (!busy.value && current() && pinned !== settings.value.pinned && typeof pinned === 'boolean') {
      save(journalTrace(), { ...settings.value, pinned }, pinned ? '已置顶' : '已取消置顶')
    }
  }
  function revoke() {
    if (!open.value && !opening) return
    const log = journalTrace()
    finish(log, false)
    void invoke('local_panel_close').catch(() => log('enhanced_panel_failed'))
  }
  watch([options.account, options.authorized], async ([uid, allowed]) => {
    const id = ++probe
    available.value = false
    revoke()
    status.value = ''
    if (!uid || !allowed) return
    const log = journalTrace()
    try {
      const installed = await invoke<boolean>('local_panel_available')
      if (stopped || id !== probe) return log('enhanced_panel_cancelled')
      if (!installed) return log('enhanced_panel_absent')
      if (!stopListener) {
        const stop = await listen<WindowState>('local-panel-state', e => windowChanged(e.payload))
        if (stopped || id !== probe) { stop(); return log('enhanced_panel_cancelled') }
        stopListener = stop
      }
      available.value = true
      log('enhanced_panel_available')
    } catch { log('enhanced_panel_failed') }
  }, { immediate: true, flush: 'sync' })
  watch(options.account, uid => {
    settings.value = { ...defaults }
    if (!uid) return
    try {
      const saved = JSON.parse(localStorage.getItem(storageKey()) ?? '{}')
      settings.value = { interval: validInterval(saved.interval) ? saved.interval : defaults.interval,
        pinned: saved.pinned !== false, opacity: validOpacity(saved.opacity) ? saved.opacity : defaults.opacity }
    } catch { journalTrace()('enhanced_panel_storage') }
  }, { immediate: true, flush: 'sync' })
  watch(options.session, revoke, { flush: 'sync' })
  watch([available, options.session], ([installed, session]) => updateHotkey(installed, session), { flush: 'sync' })
  onScopeDispose(() => {
    stopped = true
    stopListener?.()
    updateHotkey(false, 0)
    revoke()
  })

  async function toggle(log = journalTrace()) {
    if (busy.value || !current()) return
    const id = ++changing
    busy.value = true
    status.value = ''
    opening = !open.value
    closedDuringOpen = undefined
    try {
      if (!opening) {
        await invoke('local_panel_close')
        if (id === changing) finish(log, true)
        return
      }
      log('enhanced_panel_opening')
      options.show(log, 'panel', '正在打开', true)
      if (deliveries.size) {
        await Promise.allSettled(deliveries)
        if (id !== changing || !current()) return log('enhanced_panel_cancelled')
      }
      const { pinned, opacity } = settings.value
      await invoke('local_panel_open', { session: options.session(), pinned, opacity, catalog: panelCatalog(options.items) })
      if (id !== changing || !current()) return log('enhanced_panel_cancelled')
      if (closedDuringOpen) return closed(log, closedDuringOpen)
      open.value = waiting = true
      log('enhanced_panel_opened')
      options.show(log, 'panel', '已打开，等待首帧')
      options.schedule(true)
    } catch (error) {
      if (id === changing) failed(log, error, opening ? '打开插件窗口失败' : '关闭插件窗口失败')
    } finally {
      if (id === changing) opening = busy.value = false
    }
  }
  async function set(change: Partial<Preferences>) {
    if (busy.value || !open.value || !current()) return
    const log = journalTrace(), id = ++changing
    const next = { ...settings.value, ...change }
    if (!validInterval(next.interval) || !validOpacity(next.opacity)) {
      log('enhanced_panel_invalid')
      return report(log, !validInterval(next.interval) ? '刷新间隔为 0.2 至 60 秒，保留一位小数' : '透明度为 50 至 100 的整数')
    }
    if ('interval' in change) {
      save(log, next, '刷新间隔 ' + next.interval + ' 秒')
      options.schedule(false)
      return
    }
    busy.value = true
    try {
      await invoke('local_panel_set', { session: options.session(), pinned: next.pinned, opacity: next.opacity })
      if (id !== changing || !current()) return log('enhanced_panel_cancelled')
      save(log, next, 'opacity' in change ? '透明度 ' + next.opacity + '%' : next.pinned ? '已置顶' : '已取消置顶')
    } catch (error) {
      if (id === changing) failed(log, error, '窗口设置未生效')
    } finally { if (id === changing) busy.value = false }
  }
  async function edit(event: Event, key: 'interval' | 'opacity') {
    const input = event.target as HTMLInputElement
    await set({ [key]:input.valueAsNumber })
    input.value = String(settings.value[key])
  }
  function cancelHold() {
    clearTimeout(expiry)
    expiry = undefined
    stale = false
  }
  // 同一张地图从第一次瞬时失败起最多保留三秒。后续失败不能反复推迟清空。
  function hold(log: Trace, reason: string) {
    if (!open.value || !current()) return false
    if (stale || expiry !== undefined) return true
    if (waiting) return false
    const id = windowId
    log('enhanced_panel_hold')
    expiry = setTimeout(() => {
      if (id !== windowId || !open.value || !current()) return
      log('enhanced_panel_stale')
      void wait(log, true)
      options.show(log, 'panel', '暂停显示 · ' + reason)
    }, 3000)
    return true
  }
  async function wait(log: Trace, expired = false) {
    cancelHold()
    stale = expired
    if (!open.value || waiting || !current()) return
    const id = windowId
    waiting = true
    log('enhanced_panel_waiting')
    try { await deliver(invoke('local_panel_wait', { session: options.session() })) }
    catch (error) {
      if (!open.value || id !== windowId) return
      revoke()
      failed(log, error, '刷新失败，窗口已停用')
    }
  }
  function ready(log: Trace) {
    if (!open.value) return
    if (expiry !== undefined || stale) log('enhanced_panel_recovered')
    cancelHold()
    if (!waiting) return
    waiting = false
    log('enhanced_panel_ready')
    options.show(log, 'panel', '窗口已更新')
  }
  return { available, open, busy, settings, status, toggle, set, edit, deliver, hold, wait, ready }
}
