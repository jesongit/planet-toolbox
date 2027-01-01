import { computed, ref, shallowRef } from 'vue'

type Action = 'status' | 'start' | 'finish' | 'cancel' | 'retry' | 'discard'
type Recording = {
  id: number
  phase: 'idle' | 'recording' | 'uploading' | 'success' | 'failed'
  remaining: number
  canFinish: boolean
  message: string
  reportId: string | null
  truncated: boolean
  retryIn: number | null
}
type Request = (command: 'diagnostics_recording', args: { action: Action; id?: number; minutes?: number }) => Promise<Recording>

export function useRecording(request: Request) {
  const recording = shallowRef<Recording>()
  const minutes = ref(3), pending = ref(false), error = ref(''), feedback = ref('')
  const running = computed(() => recording.value?.phase === 'recording')
  const uploading = computed(() => recording.value?.phase === 'uploading')
  const clock = computed(() => {
    const left = recording.value?.remaining ?? 0
    return [Math.floor(left / 60), left % 60].map(n => String(n).padStart(2, '0')).join(':')
  })
  const available = computed(() => !!recording.value && !pending.value && !running.value && !uploading.value && recording.value.retryIn == null)
  let active = false, revision = 0
  let timer: ReturnType<typeof setTimeout> | undefined

  async function act(action: Action) {
    if (!active || pending.value) return
    const state = recording.value
    if (action === 'start' && (!available.value || !Number.isInteger(minutes.value) || minutes.value < 1 || minutes.value > 10)) return
    if (action === 'cancel' && (!running.value || !state?.remaining)) return
    if (action === 'finish' && !state?.canFinish) return
    if (action === 'retry' && state?.retryIn !== 0) return
    if (action === 'discard' && state?.retryIn == null) return
    const current = ++revision
    clearTimeout(timer)
    if (action !== 'status') {
      pending.value = true
      feedback.value = ''
      error.value = ''
    }
    try {
      const result = await request('diagnostics_recording', { action, ...(action !== 'status' && { id: state?.id }), ...(action === 'start' && { minutes: minutes.value }) })
      if (current !== revision) return
      recording.value = result
      if (action === 'cancel') feedback.value = '已取消录制，未上传'
      if (action === 'discard') feedback.value = '已清除本机待重试报告'
      if (action === 'status') error.value = ''
      return true
    } catch {
      if (current === revision) error.value = action === 'status' ? '无法读取录制状态，正在重试' : '操作未确认，正在核对录制状态'
    } finally {
      if (current === revision) {
        pending.value = false
        if (active && (running.value || uploading.value || recording.value?.retryIn || error.value)) {
          timer = setTimeout(() => void act('status'), 1000)
        }
      }
    }
  }

  function setVisible(visible: boolean) {
    active = visible
    clearTimeout(timer)
    revision++
    pending.value = false
    recording.value = undefined
    feedback.value = ''
    error.value = ''
    if (visible) return act('status')
  }
  async function copyId(label?: HTMLElement) {
    const id = recording.value?.reportId
    if (!id) return
    try {
      await navigator.clipboard.writeText(id)
      if (recording.value?.reportId === id) feedback.value = '反馈编号已复制'
    } catch {
      if (recording.value?.reportId !== id) return
      if (label?.isConnected && label.textContent === id) {
        window.getSelection()?.selectAllChildren(label)
      }
      feedback.value = '复制失败，请手动复制编号'
    }
  }
  return { recording, minutes, pending, error, feedback, running, uploading, clock, available, act, setVisible, copyId }
}
