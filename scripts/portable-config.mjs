import { existsSync, readFileSync, readdirSync, realpathSync } from 'node:fs'
import { homedir } from 'node:os'
import { isAbsolute, join, relative, sep } from 'node:path'

// 干净副本可从进程环境读取本机配置，无须复制外部文件到项目目录。
export function buildModule(required, env = process.env, cwd = process.cwd()) {
  const config = join(cwd, 'src-tauri', 'engine.local')
  const path = env.TOOLBOX_PUBLIC_ONLY !== undefined ? undefined :
    env.TOOLBOX_MODULE_DIR ?? (existsSync(config) ? readFileSync(config, 'utf8').trim() : undefined)
  if (path === undefined && !required) return
  if (!path || !isAbsolute(path) || !existsSync(join(path, 'mod.rs'))) throw Error('缺少有效的本机构建配置')
  const root = realpathSync.native(path)
  const rel = relative(realpathSync.native(cwd), root)
  if (!isAbsolute(rel) && !rel.startsWith('..' + sep)) throw Error('本机构建目录必须独立于项目目录')
  return root
}

export function configurePaths(root, env = process.env) {
  if (!root) return
  env.TOOLBOX_MODULE_DIR = root
  const flags = env.CARGO_ENCODED_RUSTFLAGS?.split('\x1f') ?? env.RUSTFLAGS?.split(/\s+/).filter(Boolean) ?? []
  const remap = (from, to) => flags.push('--remap-path-prefix=' + from + '=' + to)
  remap(env.CARGO_HOME || join(homedir(), '.cargo'), 'cargo')
  remap(root, 'module')
  // rustc 按逆序匹配。诊断位置仅保留文件序号和行号。
  readdirSync(root).filter(name => name.endsWith('.rs')).sort().forEach((name, i) =>
    remap(join(root, name), 'module/' + i + '.rs'))
  env.CARGO_ENCODED_RUSTFLAGS = flags.join('\x1f')
}

export function checkModule(image, root) {
  const commands = ['switch', 'read', 'inventory', 'watch', 'track', 'publish', 'qq_bind', 'qq_cancel',
    'qq_status', 'qq_accounts', 'qq_access', 'qq_preview', 'qq_sync', 'qq_bound_need', 'qq_need', 'qq_have', 'qq_notify']
  if (!commands.every(cmd => image.includes('enhanced_' + cmd))) throw Error('程序缺少预期的本机模块')
  for (const path of [root, root.replaceAll('\\', '/')]) {
    if (image.includes(path) || image.includes(Buffer.from(path, 'utf16le'))) throw Error('程序中残留本机构建路径')
  }
}
