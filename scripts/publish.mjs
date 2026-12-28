import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { version } from './version.mjs'
import { buildModule, checkModule } from './portable-config.mjs'

// Run manually on the signing machine only after auditing the tagged commit.
const tag = 'v' + version(), repo = 'jesongit/planet-toolbox'
const git = (...args) => execFileSync('git', args, {encoding:'utf8'}).trim()
const run = (file, ...args) => execFileSync(file, args, {stdio:'inherit'})
if (process.argv[2] !== tag) throw Error(`请显式指定已验收的标签 ${tag}`)
const head = git('rev-parse','HEAD')
if (git('branch','--show-current') !== 'main' || git('status','--porcelain') || head !== git('rev-parse', tag+'^{commit}')) throw Error('请在已打对应标签的干净 main 上发布')
const ref = 'refs/tags/' + tag
const refs = git('ls-remote', `https://github.com/${repo}.git`, 'refs/heads/main', ref, ref + '^{}').split('\n')
if (!refs.includes(head + '\trefs/heads/main') || ![ref, ref + '^{}'].some(name => refs.includes(head + '\t' + name))) throw Error('远端 main 或标签未指向已验收提交')
run('python', '-B', 'scripts/sign.py', 'verify')
const exe = readFileSync('artifacts/toolbox.exe')
checkModule(exe, buildModule(true))
if (!readFileSync('release/星笺工具箱.exe').equals(exe)) throw Error('签名程序与本地便携版不一致')
run('gh', 'release', 'create', tag, '--repo', repo, '--verify-tag', '--draft', '--title', `星笺工具箱 ${tag}`, '--notes-file', 'CHANGELOG.md', 'artifacts/update.json', 'artifacts/toolbox.exe#星笺工具箱.exe')
console.log('已创建草稿。核对附件与更新日志后再在 GitHub Releases 中设为最新正式版。')
