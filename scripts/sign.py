"""Windows-only release signing. Only public keys leave the Windows user profile."""
import argparse, base64, hashlib, json, os, re
from pathlib import Path
import win32crypt
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
from cryptography.hazmat.primitives.serialization import Encoding, PrivateFormat, PublicFormat, NoEncryption

ROOT = Path(__file__).resolve().parents[1]
ORIGIN = 'https://github.com/jesongit/planet-toolbox/releases/download'

def encode(value):
    return base64.b64encode(value).decode('ascii')

def paths(test):
    directory = Path(os.environ['LOCALAPPDATA']) / 'PlanetToolboxSigning'
    return (directory / ('integration.dpapi' if test else 'release.dpapi'),
            ROOT / ('src-tauri/tests/update.pub' if test else 'src-tauri/update.pub'))

def public(key):
    return encode(key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw))

def load(test):
    secret, pub = paths(test)
    private = Ed25519PrivateKey.from_private_bytes(win32crypt.CryptUnprotectData(secret.read_bytes(), None, None, None, 1)[1])
    if public(private) != pub.read_text('ascii').strip():
        raise ValueError('签名密钥与程序公钥不匹配')
    return private

def init(test):
    secret, pub = paths(test)
    if secret.exists() or pub.exists():
        load(test)
        return
    secret.parent.mkdir(parents=True, exist_ok=True)
    pub.parent.mkdir(parents=True, exist_ok=True)
    private = Ed25519PrivateKey.generate()
    data = private.private_bytes(Encoding.Raw, PrivateFormat.Raw, NoEncryption())
    with secret.open('xb') as f:
        f.write(win32crypt.CryptProtectData(data, 'Planet Toolbox Ed25519', None, None, None, 1))
    with pub.open('x', encoding='ascii') as f:
        f.write(public(private) + '\n')
    load(test)

def manifest(exe, version, notes):
    if not re.fullmatch(r'(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)', version):
        raise ValueError('版本必须为稳定版 x.y.z')
    return dict(version=version, url=f'{ORIGIN}/v{version}/toolbox.exe',
                sha256=hashlib.sha256(exe.read_bytes()).hexdigest(), size=exe.stat().st_size, notes=notes.strip())

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('action', choices=['init', 'sign', 'verify'])
    parser.add_argument('--test', action='store_true')
    parser.add_argument('--version')
    parser.add_argument('--dir', type=Path, default=ROOT/'artifacts')
    parser.add_argument('--notes', type=Path, default=ROOT/'CHANGELOG.md')
    args = parser.parse_args()
    if args.action == 'init':
        init(args.test)
        return
    current = json.loads((ROOT/'package.json').read_text('utf8'))['version']
    version = args.version or current
    if not args.test and version != current:
        raise ValueError('正式清单版本必须与当前仓库一致')
    exe = args.dir/'toolbox.exe'
    if not args.test:
        import win32api
        info = win32api.GetFileVersionInfo(str(exe.resolve()), '\\')
        major, minor = divmod(info['FileVersionMS'], 65536)
        patch = info['FileVersionLS'] >> 16
        image = exe.read_bytes()
        if (f'{major}.{minor}.{patch}' != version or b'PLANET_UPDATE_TEST_DIR' in image
                or paths(False)[1].read_bytes().strip() not in image):
            raise ValueError('拒绝签署或发布版本、公钥或渠道不符的程序')
    body = manifest(exe, version, args.notes.read_text('utf8').split('\n## ', 1)[0])
    path = args.dir/'update.json'
    if args.action == 'sign':
        raw = json.dumps(body, ensure_ascii=False, separators=(',', ':')).encode()
        signature = load(args.test).sign(raw)
        path.write_text(json.dumps(dict(payload=encode(raw), signature=encode(signature)), indent=2)+'\n', encoding='ascii')
    record = json.loads(path.read_text('ascii'))
    raw = base64.b64decode(record['payload'], validate=True)
    pub = Ed25519PublicKey.from_public_bytes(base64.b64decode(paths(args.test)[1].read_text('ascii').strip(), validate=True))
    pub.verify(base64.b64decode(record['signature'], validate=True), raw)
    if json.loads(raw) != body:
        raise ValueError('清单、版本、日志与程序不一致')
    print(f"v{version}  {body['size']} bytes  SHA-256 {body['sha256']}")

if __name__ == '__main__':
    main()
