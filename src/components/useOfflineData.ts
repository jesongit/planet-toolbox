import { computed, ref, shallowRef, watch, type Ref } from 'vue'

// 每份离线数据只发起一次并发加载。切页时保留结果，由当前页面决定是否使用。
export function useOfflineData<T>(needed: Ref<boolean>, load: () => Promise<T>) {
  const data = shallowRef<T>()
  const loading = ref(false)
  const failed = ref(false)
  async function retry() {
    if (!needed.value || data.value || loading.value) return
    loading.value = true
    failed.value = false
    try { data.value = await load() }
    catch { failed.value = true }
    finally { loading.value = false }
  }
  watch(needed, retry, { immediate: true })
  const status = computed(() => !needed.value || data.value ? '' : failed.value ? '离线资料加载失败' : '正在加载离线资料…')
  return { data, status, retry }
}
