import { createApp } from 'vue'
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
import('./App.vue').then(({ default: App }) => createApp(App).mount('#app'))
