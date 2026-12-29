import { defineConfig, type Plugin } from 'vite'
import vue from '@vitejs/plugin-vue'

function excludeSnapshots(): Plugin {
  let privateRoot: string
  return {
    name: 'exclude-game-snapshots',
    apply: 'build',
    enforce: 'pre',
    configResolved(config) {
      privateRoot = config.root.replaceAll('\\', '/').toLowerCase() + '/plugins/'
    },
    load(id) {
      const path = id.replaceAll('\\', '/').split('?')[0]
      if (path.toLowerCase().startsWith(privateRoot)) {
        this.error('本机插件不得打入应用')
      }
      if (path.endsWith('/src/data/development.ts')) return 'export default {}'
      if (/\/(?:\.catalog\/(?!theme\.css$)|offline\/(?:islands\/|data\/|public\/icons\/|seed-50367\.webp))/.test(path)) {
        this.error(`正式版不能引用开发快照 ${id}`)
      }
    },
  }
}

export default defineConfig({
  plugins: [vue(), excludeSnapshots(), {
    name: 'brand-only',
    apply: 'build',
    async buildStart() {
      const files = ['brand-wordmark-v3-280.webp', 'hyg-favicon-48.webp', 'official-cursor-1.webp', 'coin.webp', 'paper-texture-0.svg', 'paper-texture-1.svg']
      for (const file of files) {
        const source = await this.fs.readFile(`offline/public/brand/${file}`)
        this.emitFile({ type: 'asset', fileName: `brand/${file}`, source })
      }
    },
  }, {
    name: 'check-startup-dependencies',
    apply: 'build',
    transformIndexHtml(_, { bundle }) {
      // 读取本地资料的同时预取并解析主界面脚本。modulepreload 不执行模块，
      // 手账、识别等依赖仍须等 main.ts 确认资料可用后才由动态 import 初始化。
      for (const chunk of Object.values(bundle ?? {})) {
        if (chunk.type === 'chunk' && chunk.isDynamicEntry && chunk.facadeModuleId?.replaceAll('\\', '/').endsWith('/src/App.vue')) {
          return [{ tag: 'link', attrs: { rel: 'modulepreload', crossorigin: '', href: `/${chunk.fileName}` } }]
        }
      }
    },
    generateBundle(_, bundle) {
      // 资料准备之前只能加载启动界面。App 和它的静态依赖也计入首屏大小。
      const startup = new Set<string>()
      function visit(file: string) {
        const chunk = bundle[file]
        if (!chunk || chunk.type !== 'chunk' || startup.has(file)) return
        startup.add(file)
        for (const id of chunk.moduleIds) {
          if (beforeData && /\/src\/(?:App\.vue|(?:catalog-core|backup|recognition-items|islands|market-directory|model)\.ts)$/.test(id.replaceAll('\\', '/'))) {
            throw Error(`资料准备前意外加载 ${id}`)
          }
        }
        chunk.imports.forEach(visit)
        chunk.viteMetadata?.importedCss.forEach(css => startup.add(css))
      }
      let beforeData = true
      for (const chunk of Object.values(bundle)) {
        if (chunk.type === 'chunk' && chunk.isEntry) visit(chunk.fileName)
        if (/^icons\/|^assets\/.*\.webp$/i.test(chunk.fileName)) throw Error(`正式版包含意外图片 ${chunk.fileName}`)
      }
      beforeData = false
      for (const chunk of Object.values(bundle)) {
        if (chunk.type === 'chunk' && chunk.moduleIds.some(id => id.replaceAll('\\', '/').endsWith('/App.vue'))) visit(chunk.fileName)
      }
      const size = [...startup].reduce((total, file) => {
        const part = bundle[file]
        const content = part.type === 'chunk' ? part.code : part.source
        return total + (typeof content === 'string' ? new TextEncoder().encode(content).length : content.length)
      }, 0)
      console.log(`首屏 JS + CSS ${size} 字节（${[...startup].join('、')}）`)
    },
  }],
  // Vue 与 CSS 需要 publicDir 解析 /brand。正式构建只手动输出以上白名单。
  publicDir: '.catalog/public',
  worker: { plugins: () => [excludeSnapshots()] },
  server: { host: 'localhost', port: 5186, strictPort: true },
  // 避免 WebP 被内联，保证上面的产物检查能发现误打包的位图。
  build: { target: 'es2022', copyPublicDir: false, assetsInlineLimit: file => file.endsWith('.webp') ? false : undefined },
})
