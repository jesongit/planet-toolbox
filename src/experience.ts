import { ref } from 'vue'

export const features = [
  ['reel', '自动收杆'],
  ['catching', '自动捕抓'],
  ['vault', '自动越障'],
  ['feeding', '自动喂食'],
  ['unlock', '自动录入图鉴'],
  ['dialogue', '自动对话'],
  ['shell', '自动赶海'],
  ['skip', '自动跳过'],
] as const

type Feature = typeof features[number][0]
type Options = Record<Feature, boolean> & { feedIntervalMs?: number }
type Status = Options & {
  message: string
  skipError?: string | null
  settingsReady?: boolean
  restored?: boolean
  persistenceError?: string | null
}
type NativeStatus = Omit<Status, 'shell' | 'skip'> & { shell?: boolean; skip?: boolean }
type Request = (command: 'experience_status' | 'experience_configure', options?: Options) => Promise<NativeStatus>

function normalize({ shell = false, skip = false, ...rest }: NativeStatus): Status {
  return { ...rest, shell, skip }
}

export function useExperience(request: Request) {
  const state = ref<Status>({ reel: false, catching: false, vault: false, feeding: false, unlock: false, dialogue: false, shell: false, skip: false, message: '' })
  const ready = ref(false)
  const saving = ref(false)
  const warning = ref('')
  let reading: number | undefined
  let revision = 0

  async function refresh() {
    if (reading === revision || saving.value) return
    const at = revision
    reading = at
    try {
      const result = await request('experience_status')
      if (at !== revision) return
      state.value = normalize(result)
      ready.value = result.settingsReady !== false
      warning.value = ''
    } catch {
      if (at !== revision) return
      ready.value = false
      warning.value = '无法读取开关状态，正在重试。'
    } finally { if (reading === at) reading = undefined }
  }

  function setFeedSeconds(seconds: number) {
    const ms = Math.round(seconds * 1000)
    if (!Number.isFinite(seconds) || seconds < .3 || seconds > 60) {
      warning.value = '喂食间隔须为 0.3 至 60 秒'
      return
    }
    if (ms !== (state.value.feedIntervalMs ?? 1000)) return save({ feedIntervalMs: ms })
  }
  function toggle(key: Feature) {
    return save({ [key]: !state.value[key] })
  }
  async function save(change: Partial<Options>) {
    if (!ready.value || saving.value) return
    // A status request started before this write must never overwrite its response.
    revision++
    saving.value = true
    const { reel, catching, vault, feeding, unlock, dialogue, shell, skip } = state.value
    const next: Options = { reel, catching, vault, feeding, unlock, dialogue, shell, skip }
    if (state.value.feedIntervalMs !== undefined) next.feedIntervalMs = state.value.feedIntervalMs
    Object.assign(next, change)
    try {
      state.value = normalize(await request('experience_configure', next))
      ready.value = state.value.settingsReady !== false
      warning.value = ''
    } catch (reason) {
      // A failed reply does not guarantee the native configuration was unchanged.
      ready.value = false
      saving.value = false
      await refresh()
      if (ready.value) warning.value = typeof reason === 'string' && reason || '设置失败，请重试。'
    } finally { saving.value = false }
  }
  return { state, ready, saving, warning, refresh, toggle, setFeedSeconds }
}
