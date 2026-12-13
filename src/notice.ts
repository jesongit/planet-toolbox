type Channel = 'toolbox_notice' | 'codex_notice'
type Send = (channel: Channel, args: { message: string }) => Promise<boolean | void>

// Let only the newest failed request fall back to the WebView.
export function createNotice(send: Send | undefined, local: (text: string) => void) {
  let generation = 0
  return async (text: string, channel: Channel = 'toolbox_notice') => {
    const current = ++generation
    if (!text || !send) return local(text)
    local('')
    try {
      if (await send(channel, { message: text }) !== false) return
    } catch { /* Native notification unavailable. */ }
    if (current === generation) local(text)
  }
}
