import { computed, ref } from 'vue'

type Options = { rounds: number; confirmQuality: boolean; continueOnIngredientChange: boolean }
interface CookingState extends Options {
  ready: boolean
  phase: 'idle' | 'running' | 'finished'
  done: number
  message: string
  settingsReady?: boolean
  restored?: boolean
  persistenceError?: string | null
}
type NativeState = Omit<CookingState, 'continueOnIngredientChange'> & { continueOnIngredientChange?: boolean }
type Request = (command: 'cooking_status' | 'cooking_configure', options?: Options) => Promise<NativeState>

function normalize(state: NativeState): CookingState {
  return { ...state, continueOnIngredientChange: state.continueOnIngredientChange === true }
}

export function useCookingStatus(request: Request) {
  const state = ref<CookingState>()
  const warning = ref('')
  const saving = ref(false)
  const busy = computed(() => !state.value || state.value.settingsReady === false || saving.value || state.value.phase === 'running')
  let reading: number | undefined, revision = 0

  async function refresh() {
    if (saving.value || reading === revision) return
    const at = revision
    reading = at
    try {
      const result = await request('cooking_status')
      if (at !== revision) return
      state.value = normalize(result)
      warning.value = ''
    } catch {
      if (at !== revision) return
      state.value = undefined
      warning.value = '无法读取烹饪状态，正在重试。'
    } finally { if (reading === at) reading = undefined }
  }

  async function configure(change: Partial<Options>) {
    const current = state.value
    if (!current || busy.value) return
    const options = {
      rounds: change.rounds ?? current.rounds,
      confirmQuality: change.confirmQuality ?? current.confirmQuality,
      continueOnIngredientChange: change.continueOnIngredientChange ?? current.continueOnIngredientChange,
    }
    revision++
    saving.value = true
    try {
      state.value = normalize(await request('cooking_configure', options))
      warning.value = ''
    } catch (reason) {
      saving.value = false
      await refresh()
      if (state.value) warning.value = typeof reason === 'string' && reason || '无法同步烹饪设置，请重试。'
    } finally { saving.value = false }
  }
  return { state, warning, busy, refresh, configure }
}
