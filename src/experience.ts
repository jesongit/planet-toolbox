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

type Feature = typeof features[number][0] | 'gather'
type Options = Record<Feature, boolean>
export type GatherWhitelist = { enabled: boolean; names: string[] }
type Status = Options & {
  whitelist?: GatherWhitelist | null
  message: string
  skipError?: string | null
  settingsReady?: boolean
  restored?: boolean
  persistenceError?: string | null
}
type NativeStatus = Omit<Status, 'shell' | 'skip' | 'gather'> & { shell?: boolean; skip?: boolean; gather?: boolean }
type Request = (command: 'experience_status' | 'experience_configure' | 'gather_whitelist_configure', options?: Options | { whitelist: GatherWhitelist }) => Promise<NativeStatus>

export function parseNames(text: string): string[] {
  const names = [...new Set(text.split(/\r?\n/).map(line => line.trim()).filter(Boolean))]
  if (names.length > 256) throw Error('白名单最多可保存 256 个昵称。')
  if (names.some(name => /[\s\p{Cc}]/u.test(name) || [...name].length > 24)) throw Error('每行填写一个完整昵称，最多 24 个字，不能含空格。')
  return names
}

function normalize({ shell = false, skip = false, gather = false, ...rest }: NativeStatus): Status {
  return { ...rest, shell, skip, gather }
}

export function useExperience(request: Request) {
  const state = ref<Status>({ reel: false, catching: false, vault: false, feeding: false, unlock: false, dialogue: false, shell: false, skip: false, gather: false, message: '' })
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

  async function configure(change: Feature | GatherWhitelist) {
    if (!ready.value || saving.value) return false
    // A status request started before this write must never overwrite its response.
    revision++
    saving.value = true
    const { reel, catching, vault, feeding, unlock, dialogue, shell, skip, gather } = state.value
    const next: Options = { reel, catching, vault, feeding, unlock, dialogue, shell, skip, gather }
    try {
      if (typeof change === 'string') {
        next[change] = !next[change]
        state.value = normalize(await request('experience_configure', next))
      } else {
        state.value = normalize(await request('gather_whitelist_configure', { whitelist: change }))
      }
      ready.value = state.value.settingsReady !== false
      warning.value = ''
      return true
    } catch (reason) {
      // A failed reply does not guarantee the native configuration was unchanged.
      ready.value = false
      saving.value = false
      await refresh()
      if (ready.value) warning.value = typeof reason === 'string' && reason || '设置失败，请重试。'
      return false
    } finally { saving.value = false }
  }
  return { state, ready, saving, warning, refresh, toggle: (key: Feature) => configure(key), saveWhitelist: (value: GatherWhitelist) => configure(value) }
}
