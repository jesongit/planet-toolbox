import { computed, ref, shallowRef } from 'vue'
import { addCreatures, creatureIsland, creatureNames, readToday, type TodayCreatures } from '../today-creatures.ts'
import { displayKey, journalKey, journalMax, normalizeFurnitureMarks, ratingBadge, type Item } from '../catalog-core.ts'
import { RecordCancelled, trackRecordTask, validAccount } from '../records.ts'
import { bindMessage, checkJournalOwner, journalAccounts, pendingMessage } from './journalAccounts.ts'
import { readDaily } from '../daily.ts'
import { readReminder } from '../fertilizer.ts'
import { journalTrace, type ResetRequest } from '../journal-actions.ts'
import type { SyncPreview } from '../enhanced-sync.ts'
import { readGameRecord, type GameRecord } from '../collection-extras.ts'
import { readLocalProfile, saveProfile, type LocalProfile } from '../shop-publish.ts'

export type Marks = Record<string, number>

interface Journal {
  marks: Marks
  fixed: string[]
  recent: string[]
  todayCreatures?: TodayCreatures
  gameRecord?: GameRecord
  accountProfile?: LocalProfile
}

function keys(value: unknown): string[] {
  if (!Array.isArray(value) || value.some(key => typeof key !== 'string')) throw Error()
  return [...new Set<string>(value.map(displayKey))]
}

export function readJournal(raw: string | null): Journal {
  if (raw === null) return { marks: {}, fixed: [], recent: [] }
  const { marks, fixed, recent, todayCreatures, gameRecord, accountProfile } = JSON.parse(raw)
  if (accountProfile !== undefined && (!validAccount(accountProfile?.uid) ||
      typeof accountProfile.nick !== 'string' || typeof accountProfile.starCode !== 'string' ||
      (accountProfile.recognizedNick !== undefined && typeof accountProfile.recognizedNick !== 'string') ||
      (accountProfile.reviewed !== undefined && typeof accountProfile.reviewed !== 'boolean'))) throw Error()
  if (!marks || typeof marks !== 'object' || Array.isArray(marks)) throw Error()
  for (const [key, value] of Object.entries(marks)) {
    const max = journalMax(journalKey(key)) ?? 4
    // Older creature catalogues cap the three visible stars at 3. Radiance is stored as 4.
    const limit = key.startsWith('creatures:') && max === 3 ? 4 : max
    if (typeof value !== 'number' || !Number.isInteger(value) || value < 0 || value > limit) throw Error()
  }
  const today = readToday(todayCreatures)
  return { marks: normalizeFurnitureMarks(marks), fixed: keys(fixed), recent: keys(recent),
    ...(accountProfile && { accountProfile }),
    ...(today && { todayCreatures: today }), ...(gameRecord !== undefined && { gameRecord: readGameRecord(gameRecord) }) }
}

export function useJournal(notify: (message: string) => void, waitForPlayer = false) {
  const warning = ref('')
  const marks = shallowRef<Marks>({})
  const gameRecord = shallowRef<GameRecord>()
  const fixed = shallowRef<string[]>([])
  const recent = shallowRef<string[]>([])
  const resetting = ref(false)
  const library = journalAccounts(readJournal)
  const account = shallowRef<Awaited<ReturnType<typeof library.open>>>()
  const boundUid = ref('')
  const loading = ref(false)
  const paused = ref(false)
  const waitMessage = ref(pendingMessage(undefined))
  function playerWait(reason: unknown) {
    if (!paused.value || account.value) return
    const next = pendingMessage(reason)
    if (waitMessage.value === next) return
    waitMessage.value = next
    journalTrace()(reason === 'missing' ? 'account_game_missing' : 'account_pending')
  }
  const accountWarning = computed(() => account.value ? '' : warning.value ||
    (loading.value ? '正在切换手账' : paused.value ? waitMessage.value : bindMessage))
  const publish = creatureIsland()
  let generation = 0
  let selectedPlayer: string | undefined
  let verifyPlayer: (() => Promise<boolean>) | undefined
  let selecting: Promise<boolean> = Promise.resolve(false)
  function show(data: Journal) {
    marks.value = data.marks
    gameRecord.value = data.gameRecord
    fixed.value = data.fixed
    recent.value = data.recent
    publish(data.todayCreatures)
  }
  function selectPlayer(player?: string, verify?: () => Promise<boolean>) {
    const profile = readLocalProfile()
    const saved = validAccount(profile?.uid) ? profile.uid : ''
    const uid = saved && (player === undefined ? saved : validAccount(player) ? player : '')
    const first = generation === 0
    const log = journalTrace()
    log('account_load')
    const id = ++generation
    const holding = first && waitForPlayer && !!saved
    selectedPlayer = holding ? '' : saved ? player : undefined
    verifyPlayer = selectedPlayer ? verify : undefined
    boundUid.value = saved
    paused.value = holding || (!!saved && !uid)
    waitMessage.value = pendingMessage(undefined)
    loading.value = !!uid
    warning.value = ''
    if (account.value) {
      account.value = undefined
      show(readJournal(null))
    }
    selecting = trackRecordTask((async () => {
      try {
        if (!uid) {
          if (first) show(readJournal(null))
          if (!profile) throw Error()
          log(saved ? 'account_pending' : 'account_unbound')
          if (!saved && !first) notify(bindMessage)
          return false
        }
        log(player ? 'account_player' : 'account_saved_uid')
        const next = await library.open(saved, uid, log)
        if (generation !== id || readLocalProfile()?.uid !== saved) {
          log('account_stale')
          return false
        }
        const data = next.store.read()
        checkJournalOwner(data, uid)
        // 启动握手只等待本机记录校验，核实登录玩家前不暴露可写手账。
        if (holding) { log('account_pending'); return false }
        show(data)
        account.value = { ...next, verifyPlayer }
        log('account_loaded')
        if (!first) notify('已切换手账 · UID ' + uid)
        return true
      } catch {
        if (generation !== id) { log('account_stale'); return false }
        log('account_read_failed')
        if (first) show(readJournal(null))
        warning.value = '手账读取失败，已暂停写入。请检查本机数据和权限后重新打开。'
        notify(warning.value)
        return false
      } finally { if (generation === id) loading.value = false }
    })())
    return selecting
  }
  const initialized = selectPlayer()
  // 没有设置 UID 不影响其他工具启动。原始文件仍需通过升级握手校验。
  const ready = Promise.all([library.ready, initialized]).then(([ok, loaded]) =>
    ok && (loaded || !warning.value))
  function profileChanged() {
    const value = readLocalProfile()?.uid
    if ((validAccount(value) ? value : '') !== boundUid.value) void selectPlayer(selectedPlayer, verifyPlayer)
  }
  async function currentPlayer() {
    if (selectedPlayer === undefined) return true
    const scope = account.value
    if (!scope || !selectedPlayer || scope.uid !== selectedPlayer) return false
    return (!verifyPlayer || await verifyPlayer()) && account.value === scope
  }
  function mayRecordProfile(uid: string) {
    return selectedPlayer === undefined || (!!selectedPlayer && uid === selectedPlayer && uid === boundUid.value)
  }
  // 个人设置只代表单账号模式的归属，其他玩家的名片与其手账一起读写。
  function journalProfile(): LocalProfile | undefined {
    const scope = account.value, personal = readLocalProfile()
    if (!scope || !personal || personal.uid !== boundUid.value) return
    if (scope.uid === personal.uid) return personal
    return scope.store.read().accountProfile ?? { uid: scope.uid, nick: '', starCode: '' }
  }
  function requireAccount() {
    if (account.value && readLocalProfile()?.uid === boundUid.value) return true
    journalTrace()('account_blocked')
    notify(accountWarning.value || '手账已变化，请重新确认')
    return false
  }

  async function persist(change: (current: Journal) => Partial<Journal>, canCommit?: () => boolean | Promise<boolean>) {
    const scope = account.value
    if (!scope || resetting.value) return false
    let changes: Partial<Journal> = {}
    try {
      const next = await scope.store.update(current => {
        if (scope !== account.value || readLocalProfile()?.uid !== boundUid.value) throw new RecordCancelled()
        changes = change(current)
        return { ...current, ...changes }
      }, async () => scope === account.value && (!canCommit || await canCommit()) && await currentPlayer())
      if (scope !== account.value) { journalTrace()('account_stale'); return false }
      if (changes.marks) marks.value = next.marks
      if (changes.fixed) fixed.value = next.fixed
      if (changes.recent) recent.value = next.recent
      if (changes.todayCreatures) publish(next.todayCreatures)
      warning.value = ''
      return true
    } catch (error) {
      if (error instanceof RecordCancelled) return false
      if (scope === account.value) {
        journalTrace()('account_write_failed')
        notify('')
        warning.value = '手账保存失败，请检查记录是否变化、存储空间和权限后重试。'
      }
      return false
    }
  }

  function withRecent(item: Item, previous: string[]) {
    return [item.key, ...previous.filter(key => key !== item.key)].slice(0, 50)
  }

  function remember(item: Item) {
    return persist(current => ({ recent: withRecent(item, current.recent) }))
  }

  async function toggleFixed(item: Item) {
    if (!requireAccount()) return
    const keys = (item.parts ?? [item]).map(part => part.key)
    let remove = false
    if (await persist(({ fixed }) => {
      remove = keys.some(key => fixed.includes(key))
      return { fixed: remove ? fixed.filter(key => !keys.includes(key)) : [...keys, ...fixed] }
    })) notify(remove ? '已取消固定' : '已加入固定清单')
  }

  async function record(item: Item, value: number, source?: 'badge') {
    if (!requireAccount()) return false
    const previous = marks.value[item.key]
    const log = source === 'badge' ? journalTrace() : undefined
    if (source === 'badge') {
      log?.(item.kind === 'creatures' ? 'badge_max' : 'badge_perfect')
      if (ratingBadge(item, previous)?.next !== value) {
        log?.('badge_stale')
        return false
      }
    } else if (value === 4 && (item.kind === 'creatures' || item.kind === 'cooking')) return false
    let stale = false
    const saved = await persist(({ marks, recent }) => {
      // 仅处理点击时看到的徽章状态，避免排队中的重复点击覆盖刚保存的进度。
      if ((source === 'badge' && marks[item.key] !== previous) ||
          ((item.kind === 'creatures' || item.kind === 'cooking') && marks[item.key] === 4 && previous !== 4 && value !== 4)) {
        stale = true
        throw new RecordCancelled()
      }
      if (value) marks[item.key] = value
      else delete marks[item.key]
      return { marks, recent: withRecent(item, recent) }
    })
    log?.(saved ? 'badge_saved' : stale ? 'badge_stale' : 'badge_unsaved')
    if (!saved) return false
    if (!item.targets) {
      const label = item.kind === 'creatures' && value === 4 ? '焕彩' : `${value} 星`
      notify(`${item.name} · ${value ? item.max === 1 ? '已标记' : label : '已清除'}`)
    }
    return true
  }

  async function restore(next: Marks, silent = false, canCommit?: () => boolean | Promise<boolean>, source?: 'manual-capture' | 'uid-sync' | 'auto-unlock' | { radiantKey: string }, cleared: readonly string[] = []): Promise<boolean> {
    if (!requireAccount()) return false
    const scope = account.value
    if (source === 'uid-sync' && scope?.uid !== boundUid.value) return false
    const base = marks.value
    const snapshot = { ...next }
    // 自动录入只允许双帧确认的「焕彩个体」对应键新增焕彩。
    const radiantKey = typeof source === 'object' ? source.radiantKey : undefined
    for (const [key, value] of Object.entries(base)) {
      // 只有手动图鉴明确识别为未解锁的条目允许清除，缺项和低星仍保护焕彩。
      if (source === 'manual-capture' && cleared.includes(key) && !(key in snapshot)) continue
      if (value === 4 && key.startsWith('creatures:')) snapshot[key] = 4
    }
    if (source !== 'manual-capture' && source !== 'uid-sync' && Object.entries(snapshot).some(([key, value]) =>
      value === 4 && key.startsWith('creatures:') && base[key] !== 4 && key !== radiantKey)) return false
    // Only a confirmed right-side popup contributes to the daily count.
    const popup = source === 'auto-unlock' || radiantKey !== undefined
    const names = popup && Object.keys(snapshot).some(key => key.startsWith('creatures:') && snapshot[key] > (base[key] ?? 0))
      ? await creatureNames() : undefined
    if (scope !== account.value) return false
    if (!await persist(({ marks: current, todayCreatures }) => {
      // A manual edit may have completed between recognition/preview and this queued write.
      if (base !== marks.value) throw new RecordCancelled()
      const gains = names ? addCreatures(todayCreatures, current, snapshot, names) : {}
      return { marks: snapshot, ...gains }
    }, canCommit)) return false
    if (!silent) notify('已合并手账')
    return true
  }

  function prepareReset(available: (all: boolean) => boolean, syncReminder: () => Promise<void>): ResetRequest {
    const log = journalTrace()
    log('preview')
    const previewMarks = marks.value
    const scope = account.value
    const journalRev = scope?.store.revision(), dailyRev = scope?.daily.revision() ?? 0, reminderRev = scope?.reminder.revision() ?? 0
    let closed = false
    async function commit(all: boolean) {
      if (closed || resetting.value || !available(all)) {
        log('busy')
        throw Error('正在处理其他操作，请稍后重试。')
      }
      closed = true
      resetting.value = true
      log(all ? 'all' : 'atlas')
      const undo: (() => Promise<void>)[] = []
      let stage: 'daily' | 'reminder' | 'schedule' | 'journal' = 'journal'
      try {
        if (!scope) {
          await selecting
          if (account.value) {
            log('changed')
            throw Error('手账已变化，请重新核对。')
          }
          log('unreadable')
          throw Error(accountWarning.value)
        }
        const { store, daily:dailyRecord, reminder:reminderRecord } = scope
        const currentAccount = () => scope === account.value && readLocalProfile()?.uid === boundUid.value
        await Promise.all([store.settled(), ...(all ? [dailyRecord.settled(), reminderRecord.settled()] : [])])
        if (!currentAccount() || !await currentPlayer() || !available(all) || marks.value !== previewMarks || store.revision() !== journalRev ||
            (all && (dailyRecord.revision() !== dailyRev || reminderRecord.revision() !== reminderRev))) {
          log('changed')
          throw Error('记录或窗口状态已变化，请重新核对。')
        }
        try {
          // Commit the journal last. Undo earlier writes only if still at our revision.
          if (all) {
            const daily = dailyRecord.read(), reminder = reminderRecord.read()
            stage = 'daily'
            await dailyRecord.update(() => readDaily(null), () => currentAccount() && dailyRecord.revision() === dailyRev)
            undo.push(async () => {
              await dailyRecord.update(() => daily, () => dailyRecord.revision() === dailyRev + 1)
            })
            log(stage)
            stage = 'reminder'
            await reminderRecord.update(() => readReminder(null), () => currentAccount() && reminderRecord.revision() === reminderRev)
            undo.push(async () => {
              await reminderRecord.update(() => reminder, () => reminderRecord.revision() === reminderRev + 1)
              if (currentAccount()) await syncReminder()
            })
            log(stage)
            stage = 'schedule'
            if (!currentAccount()) throw new RecordCancelled()
            await syncReminder()
            log(stage)
          }
          stage = 'journal'
          const next = await store.update(current => ({
            marks: {}, fixed: all ? [] : current.fixed, recent: all ? [] : current.recent,
            ...(current.accountProfile && { accountProfile: current.accountProfile }),
          }), () => currentAccount() && store.revision() === journalRev)
          if (!currentAccount()) { log('saved'); return }
          marks.value = next.marks
          gameRecord.value = next.gameRecord
          fixed.value = next.fixed
          recent.value = next.recent
          publish()
          warning.value = ''
          log(stage)
          log('saved')
        } catch {
          log(`${stage}_failed`)
          const rollback = await Promise.allSettled(undo.reverse().map(revert => revert()))
          if (rollback.some(result => result.status === 'rejected')) {
            log('rollback_failed')
            throw Error('重置未完成，部分记录未能恢复。请重启后核对每日任务和肥料提醒。')
          }
          if (undo.length) log('restored')
          throw Error('重置失败，已保留原记录。请检查存储空间和权限后重试。')
        }
      } finally { resetting.value = false }
    }
    return {
      count: Object.values(previewMarks).filter(value => value > 0).length +
        Object.values(gameRecord.value?.extras.groups ?? {}).reduce((sum, ids) => sum + ids.length, 0),
      cancel() { if (!closed) { closed = true; log('cancelled') } },
      confirm: all => trackRecordTask(commit(all)),
    }
  }

  // 只在确认过的预览上精确替换。与云备份合并、截图录入分开，保留今日统计。
  async function applyGame(preview: SyncPreview, allowed: () => boolean) {
    const scope = account.value
    if (!scope || resetting.value) throw Error('手账暂不可写')
    if (preview.profile.uid !== scope.uid || preview.previous.uid !== scope.uid)
      throw Error('手账账号不一致，请重新同步')
    const personal = scope.uid === boundUid.value
    const unchanged = () => JSON.stringify(journalProfile()) === JSON.stringify(preview.previous)
    const { nick, uid, starCode } = preview.profile
    const profile = { nick, starCode, uid, recognizedNick: nick, reviewed: true }
    let changed = false
    resetting.value = true
    try {
      const next = await scope.store.update(current => {
        if (scope !== account.value || !allowed() || marks.value !== preview.marks || gameRecord.value !== preview.record || !unchanged())
          throw new RecordCancelled()
        if (personal && preview.identity.length) {
          saveProfile(profile)
          changed = true
        }
        const extras = preview.extras.next
        return { ...current, marks: preview.next, accountProfile: profile,
          gameRecord: Object.keys(extras).length ? { uid, extras } : undefined }
      })
      if (scope !== account.value) return
      marks.value = next.marks
      gameRecord.value = next.gameRecord
      warning.value = ''
    } catch (error) {
      if (error instanceof RecordCancelled) throw Error('预览已失效，请重新同步')
      if (changed) {
        try {
          if (JSON.stringify(readLocalProfile()) !== JSON.stringify(profile)) throw Error()
          saveProfile(preview.previous)
        } catch { throw Error('同步失败，个人信息未能恢复，请核对设置') }
      }
      throw Error('同步保存失败，请核对本机记录')
    } finally {
      resetting.value = false
      if (changed) window.dispatchEvent(new Event('shop-profile'))
    }
  }
  return { ready, journalReady: initialized, account, boundUid, accountWarning, selectPlayer, playerWait, journalProfile, profileChanged, currentPlayer, mayRecordProfile,
    readable: () => selecting, marks, gameRecord, fixed, recent, warning, remember, toggleFixed, record, restore, resetting, prepareReset, applyGame }
}
