// The signed view receives only panel data and local window operations.
(() => {
  'use strict'
  let receive, sequence = 0, world, pending, catalog
  const action = (action, value = null) => {
    if (action === 'copy') {
      value = typeof value === 'string' ? { field: value, world }
        : { field: 'creature', world, key: value?.key, id: value?.id }
    }
    return window.__TAURI_INTERNALS__.invoke('local_panel_action', { action, value })
  }
  window.__panelUpdate = (id, opacity, payload) => {
    if (!receive) return
    // The one-time catalog and a lookup result can arrive in reverse order.
    if (Array.isArray(payload.catalog)) catalog = payload.catalog
    if (id > sequence) {
      sequence = id
      pending = { opacity, payload }
    }
    if (!pending || (pending.payload.type === 'frame' && !catalog)) return
    const frame = pending.payload
    document.documentElement.style.opacity = pending.opacity / 100
    pending = undefined
    if (frame.type === 'frame' && catalog.length) {
      frame.catalog = catalog
      catalog = []
    }
    if (frame.type === 'frame' || frame.type === 'waiting') world = frame.world
    receive(frame)
  }
  window.toolbox = Object.freeze({
    action,
    subscribe(fn) {
      if (receive || typeof fn !== 'function') throw new Error('重复订阅')
      receive = fn
      queueMicrotask(() => action('ready').catch(() => action('close')))
    }
  })
  window.addEventListener('contextmenu', e => e.preventDefault())
})()
