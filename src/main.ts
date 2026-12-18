import { createApp } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { confirmStartup } from './updates'
import { checkPlanetData, loadPlanetData, planet } from './planet-update'
import PlanetLoading from './components/PlanetLoading.vue'
import { contentScale } from './scale'
import './style.css'

window.addEventListener('contextmenu', event => event.preventDefault(), true)
const root = document.getElementById('app')!
const resize = () => {
  const scale = contentScale(innerWidth, innerHeight)
  root.style.zoom = String(scale)
  root.style.height = `${innerHeight / scale}px`
}
resize()
window.addEventListener('resize', resize)
async function startupError(error: unknown) {
  console.error('工具箱界面异常', error)
  if (isTauri()) await confirmStartup(Promise.resolve(false))
}
async function openToolbox() {
  let cached = false
  if (isTauri()) {
    if (planet.busy) return
    try { cached = await loadPlanetData() }
    catch { return } // 保留资料页供重试，禁止在空资料上初始化手账。
  } else if (!import.meta.env.DEV) {
    planet.error = '请使用星笺工具箱 EXE 打开并下载游戏资料。'
    return
  }
  const { default: App } = await import('./App.vue')
  const app = createApp(App)
  app.config.errorHandler = startupError
  loading.unmount()
  app.mount(root)
  if (cached) void checkPlanetData()
}
const start = () => openToolbox().catch(error => {
  planet.error = '无法打开工具箱，请退出后重新启动。'
  return startupError(error)
})
const loading = createApp(PlanetLoading, { onRetry: start })
loading.config.errorHandler = startupError
loading.mount(root)
void start()
