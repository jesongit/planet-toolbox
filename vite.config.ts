import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

export default defineConfig({
  plugins: [vue()],
  publicDir: '.catalog/public',
  server: { host: 'localhost', port: 5186, strictPort: true },
  build: { target: 'es2022' },
})
