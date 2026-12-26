#!/usr/bin/env python3
"""Packs a release: WeyrdRGB-<version>.zip in the repository root with WeyrdRGB.exe, README.txt,
LICENSE.txt, THIRD_PARTY.md and OFL-Onest.txt inside an WeyrdRGB-<version> folder, and the bare
WeyrdRGB-<version>.exe next to it (for the app's "Update"), the installer WeyrdRGB-<version>-setup.exe when
Inno Setup 6 is here, WeyrdRGB-<version>.exe.sig when there is a signing key, and RELEASE_NOTES.md: this version's part of CHANGELOG.md.
Usage: python tools/package.py [path to the exe]   (default: rust/target/release/weyrdrgb.exe)"""
import hashlib, os, re, shutil, subprocess, sys, zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def version():
    toml = open(os.path.join(ROOT, 'rust', 'Cargo.toml'), encoding='utf-8').read()
    return re.search(r'^version = "([^"]+)"', toml, re.M).group(1)


def crlf(path):
    # text files in the zip open well in Notepad on any Windows
    return open(path, 'rb').read().replace(b'\r\n', b'\n').replace(b'\n', b'\r\n')


def inno():
    dirs = [os.path.join(os.environ.get(v, ''), *p, 'Inno Setup 6') for v, p in (('ProgramFiles(x86)', ()), ('ProgramFiles', ()), ('LOCALAPPDATA', ('Programs',)))]
    return shutil.which('iscc') or next((e for e in (os.path.join(d, 'ISCC.exe') for d in dirs) if os.path.isfile(e)), None)


def write_notes(ver):
    log = open(os.path.join(ROOT, 'CHANGELOG.md'), encoding='utf-8').read()
    m = re.search(rf'^## {re.escape(ver)} .*?\n(.*?)(?=^## |\Z)', log, re.M | re.S)
    if not m:
        sys.exit(f'CHANGELOG.md has no part for {ver}: run tools/release.py')
    with open(os.path.join(ROOT, 'RELEASE_NOTES.md'), 'w', encoding='utf-8') as f:
        f.write(m[1].strip() + '\n')


def sign(exe, ver):
    """<exe>.sig, without which the app does not take the update once it knows a key (tools/sign.ps1)."""
    if not open(os.path.join(ROOT, 'assets', 'update.pub'), encoding='utf-8').read().strip():
        print('not signed: there is no key yet (tools/sign.ps1 -NewKey)')
        return
    pub = open(os.path.join(ROOT, 'assets', 'update.pub'), 'rb').read().strip()
    if pub not in open(exe, 'rb').read():
        sys.exit('this exe does not have the key of assets/update.pub in it: build it again')
    subprocess.run(['pwsh', '-NoProfile', '-File', os.path.join(ROOT, 'tools', 'sign.ps1'), '-Exe', exe, '-Ver', ver], check=True)


def no_home(exe):
    """The name of the PC's user is nobody's business."""
    home, data = os.path.expanduser('~').lower(), open(exe, 'rb').read().lower()
    if any(h.encode(c) in data for h in (home, home.replace('\\', '/')) for c in ('utf-8', 'utf-16-le')):
        sys.exit('this exe has your user folder in it: build it with tools/build.py')


def main():
    ver = version()
    exe = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, 'rust', 'target', 'release', 'weyrdrgb.exe')
    no_home(exe)
    title = f'WeyrdRGB {ver}'
    readme = open(os.path.join(ROOT, 'tools', 'release', 'README.txt'), encoding='utf-8').read()
    readme = readme.replace('{version}', ver).replace('{rule}', '=' * len(title))
    items = [
        ('WeyrdRGB.exe', open(exe, 'rb').read()),
        ('README.txt', readme.replace('\r\n', '\n').replace('\n', '\r\n').encode('utf-8')),
        ('LICENSE.txt', crlf(os.path.join(ROOT, 'LICENSE'))),
        ('THIRD_PARTY.md', open(os.path.join(ROOT, 'THIRD_PARTY.md'), 'rb').read()),
        ('LGPL-2.1.txt', crlf(os.path.join(ROOT, 'docs', 'licenses', 'LGPL-2.1.txt'))),
        ('OFL-Onest.txt', crlf(os.path.join(ROOT, 'web', 'OFL-Onest.txt'))),
    ]
    out = os.path.join(ROOT, f'WeyrdRGB-{ver}.zip')
    with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for name, data in items:
            # a fixed date: the same files give the same zip
            z.writestr(zipfile.ZipInfo(f'WeyrdRGB-{ver}/{name}', date_time=(2026, 1, 1, 12, 0, 0)), data, zipfile.ZIP_DEFLATED)
    data = open(out, 'rb').read()
    print(f'{out}: {len(data)} bytes, sha256 {hashlib.sha256(data).hexdigest()}')
    # the bare exe next to the zip: "Update" in the app downloads it (update::install)
    exe_out = os.path.join(ROOT, f'WeyrdRGB-{ver}.exe')
    if os.path.exists(exe_out + '.sig'):
        os.remove(exe_out + '.sig')  # it is another exe's
    open(exe_out, 'wb').write(items[0][1])
    print(f'{exe_out}: {len(items[0][1])} bytes')
    sign(exe_out, ver)
    write_notes(ver)
    iscc = inno()
    if iscc:
        subprocess.run([iscc, '/Qp', f'/DMyVer={ver}', f'/DMyExe={os.path.abspath(exe)}', os.path.join(ROOT, 'tools', 'installer.iss')], check=True)
        print(os.path.join(ROOT, f'WeyrdRGB-{ver}-setup.exe'))
    elif os.environ.get('CI'):
        sys.exit('Inno Setup 6 is missing: no installer')
    else:
        print('no installer: Inno Setup 6 is not here')


main()
