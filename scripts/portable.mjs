import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { version } from './version.mjs'
import { buildModule, checkModule, configurePaths } from './portable-config.mjs'

const v = version(), sign = process.argv.includes('--sign')
if (process.platform !== 'win32' || process.arch !== 'x64') throw Error('请在 Windows x64 构建')
process.env.RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-msvc'
const run = (program, ...args) => execFileSync(program, args, {stdio:'inherit'})
const launcher = process.env.npm_execpath
const pnpm = (...args) => /\.exe$/i.test(launcher) ? run(launcher, ...args) : run(process.execPath, launcher, ...args)
const exe = 'src-tauri/target/release/toolbox.exe'
// Make sure an external Cargo target or feature override cannot select stale test output.
delete process.env.CARGO_TARGET_DIR
delete process.env.TAURI_CONFIG
const root = buildModule(sign)
if (root) process.env.TOOLBOX_MODULE_DIR = root
if (sign) {
  if (readFileSync('CHANGELOG.md','utf8').split(/\r?\n/)[0] !== `星笺工具箱 ${v}`) throw Error('请更新日志')
  pnpm('test')
  run('cargo', 'test', '--locked', '--manifest-path', 'src-tauri/Cargo.toml', ...(process.env.TOOLBOX_TEST_TARGET ? ['--target-dir',process.env.TOOLBOX_TEST_TARGET] : []))
}
configurePaths(root)
pnpm('tauri', 'build', '--no-bundle', '--', '--locked')
const image = readFileSync(exe)
if (root) checkModule(image, root)
const keys = ['update', 'planet-data', 'distributor'].map(name =>
  readFileSync(`src-tauri/${name}.pub`, 'ascii').trim())
if (keys.some(key => !key || !image.includes(key)) ||
    image.includes('PLANET_UPDATE_TEST_DIR') ||
    !image.includes('<requestedExecutionLevel level="requireAdministrator" uiAccess="false"') ||
    !image.includes('https://cdn.pid.im')) {
  throw Error('请核查正式签名公钥、更新来源和运行权限')
}
const bytes = statSync(exe).size
console.log(`v${v} · ${(bytes / 1048576).toFixed(2)} MiB`)
if (bytes > 20 * 1048576) throw Error('超过 20 MiB，请核对资源及编译参数')
mkdirSync('release', {recursive:true})
if (readdirSync('release').some(s => s !== '星笺工具箱.exe')) throw Error('交付目录有其他文件，请核对后再构建')
copyFileSync(exe, 'release/星笺工具箱.exe')
if (sign) {
  mkdirSync('artifacts', {recursive:true})
  copyFileSync(exe, 'artifacts/toolbox.exe')
  run('python', '-B', 'scripts/sign.py', 'sign')
  run('python', '-B', 'scripts/sign.py', 'verify')
}
