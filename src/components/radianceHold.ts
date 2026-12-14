export const holdMs = 3000

// Only the focused icon owns the gesture. Capture keeps release events on it even
// when the pointer leaves, so hit-test moves and the final position ourselves.
export function startHold(event: PointerEvent | KeyboardEvent, unlock: () => void, finish: () => void) {
  const icon = event.currentTarget as HTMLButtonElement
  const controller = new AbortController()
  const options = { signal: controller.signal, capture: true }
  const pointer = 'pointerId' in event ? event.pointerId : undefined
  let point = 'pointerId' in event ? event : undefined
  function inside() {
    return !point || icon.contains(document.elementFromPoint(point.clientX, point.clientY))
  }
  function cancel() {
    if (controller.signal.aborted) return
    controller.abort()
    clearTimeout(timer)
    if (pointer !== undefined && icon.hasPointerCapture(pointer)) icon.releasePointerCapture(pointer)
    finish()
  }
  if (pointer !== undefined) icon.setPointerCapture(pointer)
  const timer = setTimeout(() => {
    const valid = icon.isConnected && document.hasFocus() && !document.hidden && document.activeElement === icon && inside()
    cancel()
    if (valid) unlock()
  }, holdMs)
  if (pointer !== undefined) {
    icon.addEventListener('lostpointercapture', cancel, options)
    // Capturing the pointer itself fires pointerleave on the nested image.
    icon.addEventListener('pointerleave', cancel, { signal: controller.signal })
    window.addEventListener('pointermove', move => {
      if (move.pointerId !== pointer) return
      point = move
      if (move.buttons !== 1 || !inside()) cancel()
    }, options)
    window.addEventListener('pointerup', cancel, options)
    window.addEventListener('pointercancel', cancel, options)
  } else {
    window.addEventListener('keyup', cancel, options)
  }
  window.addEventListener('keydown', key => {
    if (!('key' in event && key.repeat && event.key === key.key)) cancel()
  }, options)
  window.addEventListener('pointerdown', cancel, options)
  window.addEventListener('blur', cancel, { signal: controller.signal })
  window.addEventListener('scroll', cancel, options)
  document.addEventListener('visibilitychange', cancel, options)
  icon.addEventListener('blur', cancel, options)
  return cancel
}
