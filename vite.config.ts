import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

export default defineConfig({
  plugins: [vue(), {
    name: 'check-startup-dependencies',
    apply: 'build',
    writeBundle(_, bundle) {
      // main 在启动时立即动态导入 App，二者的所有静态依赖均计入首屏。
      const startup = new Set<string>()
      function visit(file: string) {
        const chunk = bundle[file]
        if (!chunk || chunk.type !== 'chunk' || startup.has(file)) return
        startup.add(file)
        for (const id of chunk.moduleIds) {
          if (/(?:\.catalog\/(?:items|market|recognition)\.json|offline\/islands\/)/.test(id.replaceAll('\\', '/'))) {
            throw Error(`首屏意外加载离线资料 ${id}`)
          }
        }
        chunk.imports.forEach(visit)
        chunk.viteMetadata?.importedCss.forEach(css => startup.add(css))
      }
      for (const chunk of Object.values(bundle)) {
        if (chunk.type === 'chunk' && (chunk.isEntry || chunk.moduleIds.some(id => id.replaceAll('\\', '/').endsWith('/App.vue')))) visit(chunk.fileName)
      }
      const size = [...startup].reduce((total, file) => {
        const part = bundle[file]
        const content = part.type === 'chunk' ? part.code : part.source
        return total + (typeof content === 'string' ? new TextEncoder().encode(content).length : content.length)
      }, 0)
      console.log(`首屏 JS + CSS ${size} 字节（${[...startup].join('、')}）`)
    },
  }],
  publicDir: '.catalog/public',
  server: { host: 'localhost', port: 5186, strictPort: true },
  // 星图小图标保持独立文件，切换星域时才由 img 请求，避免把整套位图内联到脚本。
  build: { target: 'es2022', assetsInlineLimit: file => file.endsWith('.webp') ? false : undefined },
})
