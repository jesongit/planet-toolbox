import { createApp } from 'vue'
import { isTauri } from '@tauri-apps/api/core'
import { confirmStartup } from './updates'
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
import('./App.vue').then(({ default: App }) => {
  const app = createApp(App)
  app.config.errorHandler = startupError
  app.mount(root)
}).catch(startupError)
