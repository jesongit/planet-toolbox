import { readFileSync, writeFileSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
import { pathToFileURL } from 'node:url'

const read = path => readFileSync(path, 'utf8').replaceAll('\r\n', '\n')
export function version() {
  const current = JSON.parse(read('package.json')).version
  if (!/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(current) || current.split('.').some(x => +x > 65535)) throw Error('版本应为 x.y.z，每段不超过 65535')
  if (current !== JSON.parse(read('src-tauri/tauri.conf.json')).version || !read('src-tauri/Cargo.toml').includes(`\nversion = "${current}"\n`)) throw Error('桌面版本号不一致')
  return current
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const before = version(), next = process.argv[2]
  if (!/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(next) || next.split('.').some(x => +x > 65535)) throw Error('请提供有效稳定版本 x.y.z')
  for (const path of ['package.json', 'src-tauri/tauri.conf.json', 'src-tauri/Cargo.toml']) {
    writeFileSync(path, read(path).replace(`"${before}"`, `"${next}"`))
  }
  execFileSync('cargo', ['update', '--offline', '-p', 'toolbox', '--manifest-path', 'src-tauri/Cargo.toml'], {stdio:'inherit'})
  console.log(`v${before} → v${version()}，请同步更新 CHANGELOG.md`)
}
