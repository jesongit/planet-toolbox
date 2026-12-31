import type { Request, World } from './enhanced-market.ts'
import type { journalTrace } from './journal-actions.ts'

type Trace = ReturnType<typeof journalTrace>
type Feature = 'enhanced' | 'sync' | 'inventory' | 'fruit' | 'needs' | 'help' | 'market' | 'qq' | 'tracking' | 'panel'
type Notice = { feature: Feature; message: string; progress: boolean }
type MarketResult = {
  world: World
  manual: boolean
  confirmed: Request[]
  failures: string[]
  missing: string[]
  historyIssue?: string
  onlyCommon?: boolean
}

// The page retains the full preview and account details. Only send short status text to the island.
export function enhancedNotices(send: (notice: Notice) => Promise<'accepted' | 'deferred' | 'failed'>) {
  let previousWorld = '', previousIssue = ''
  function show(log: Trace, feature: Feature, message: string, progress = false) {
    log(progress ? 'enhanced_notice_progress' : 'enhanced_notice_result')
    void send({ feature, message, progress }).then(result => {
      if (result === 'deferred') log('enhanced_notice_deferred')
      else if (result !== 'accepted') log('enhanced_notice_failed')
    }).catch(() => log('enhanced_notice_failed'))
  }
  function reset() {
    previousWorld = previousIssue = ''
  }
  function failed(log: Trace, message: string, manual: boolean) {
    if (!manual && previousIssue === message) return log('enhanced_notice_unchanged')
    previousIssue = message
    show(log, 'market', '行情检查未完成\n' + message)
  }
  function startUpload(log: Trace, world: World, manual: boolean) {
    if (manual || !previousIssue || previousWorld !== world.profile.uid)
      show(log, 'market', location(world) + ' · 正在通过 Bot 上传', true)
  }
  function finish(log: Trace, result: MarketResult) {
    const { world, manual, confirmed, failures, missing } = result
    const here = world.profile.uid
    const changed = previousWorld !== here
    const issue = [...new Set([...failures, ...missing])].join('\n')
    // 下一轮无新增时没有尝试写明细，不能据此提示上次的存储故障已经恢复。
    const recovered = previousIssue && !issue
    const quiet = !manual && !changed && !confirmed.length && issue === previousIssue
    previousWorld = here
    previousIssue = issue
    if (quiet) return log('enhanced_notice_unchanged')
    if (changed) log('enhanced_notice_world')
    const counts = { crops: 0, shop: 0, consignments: 0, sold: 0 }
    for (const { channel, body } of confirmed) {
      counts[channel] += channel === 'sold' ? 1 : channel === 'shop' ? body.items.length : body.entries.length
    }
    const receipt = [
      counts.crops && '菜价 ' + counts.crops,
      counts.shop && '商品 ' + counts.shop,
      counts.consignments && '寄售 ' + counts.consignments,
      counts.sold && '已售 ' + counts.sold,
    ].filter(Boolean).join(' · ')
    const summary = confirmed.length ? (issue ? '部分已确认' : '上传已确认')
      : issue ? '行情未完整确认' : recovered ? '已恢复检查' : '无新增上传'
    const detail = [receipt, result.onlyCommon && '格连商店仅有常驻商品，已跳过', issue, result.historyIssue].filter(Boolean).join('\n')
    show(log, 'market', [location(world) + ' · ' + summary, detail].filter(Boolean).join('\n'))
  }
  return { show, reset, failed, startUpload, finish }
}

function location(world: World) {
  return world.visiting ? '拜访 ' + world.profile.nick : '本岛'
}
