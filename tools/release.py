#!/usr/bin/env python3
"""The next version: read from the commits since the last one, written into Cargo.toml, Cargo.lock and
CHANGELOG.md, and committed as "release: vX.Y.Z". Nothing is pushed.
  python tools/release.py            the number follows the commits: feat -> minor, fix/perf -> patch,
                                     a "!" (breaking) -> major (minor while the version is 0.x)
  python tools/release.py 1.0.0      this number
  python tools/release.py --dry-run  only shows what would happen
  python tools/release.py --tag      tags the last release commit; pushing that tag publishes it"""
import datetime, os, re, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FORK = '5778186'  # Arcmix 1.5.3: what came before is not ours
TOML, LOCK, LOG = (os.path.join(ROOT, *p) for p in (('rust', 'Cargo.toml'), ('rust', 'Cargo.lock'), ('CHANGELOG.md',)))
TITLES = (('feat', 'New'), ('fix', 'Fixed'), ('perf', 'Faster'))


def git(*a):
    return subprocess.run(('git',) + a, cwd=ROOT, check=True, capture_output=True, text=True, encoding='utf-8').stdout.strip()


def read(path):
    with open(path, encoding='utf-8', newline='') as f:
        return f.read()


def write(path, text):
    with open(path, 'w', encoding='utf-8', newline='') as f:
        f.write(text)


def parse(subject):
    """(type, breaking, text) of a "type(scope)!: text" subject; None for another one."""
    m = re.match(r'(\w+)(?:\([^)]*\))?(!)?: (.+)', subject)
    return m and (m[1], bool(m[2]), m[3])


def next_version(cur, commits):
    major, minor, patch = map(int, cur.split('.'))
    if any(c[1] for c in commits):
        return f'{major + 1}.0.0' if major else f'0.{minor + 1}.0'
    if any(c[0] == 'feat' for c in commits):
        return f'{major}.{minor + 1}.0'
    if any(c[0] in ('fix', 'perf') for c in commits):
        return f'{major}.{minor}.{patch + 1}'
    return None


def notes(commits):
    out = []
    for kind, title in TITLES:
        lines = [f'- {c[2][0].upper()}{c[2][1:]}' for c in commits if c[0] == kind]
        if lines:
            out.append(f'### {title}\n\n' + '\n'.join(lines))
    return '\n\n'.join(out) or 'Small changes.'


def replace_once(text, pattern, new):
    text, n = re.subn(pattern, new, text, count=1, flags=re.M)
    if n != 1:
        sys.exit(f'not found: {pattern}')
    return text


def last_release():
    return git('log', '-1', '--format=%h', '--grep=^release: v', '-E', f'{FORK}..HEAD')


def tag():
    h = last_release()
    if not h:
        sys.exit('no release commit yet')
    name = git('log', '-1', '--format=%s', h).split()[1]
    git('tag', '-a', name, '-m', f'WeyrdRGB {name[1:]}', h)
    print(f'{name} tagged at {h}. To publish: git push origin HEAD:main {name}')


def main():
    args = sys.argv[1:]
    if '--tag' in args:
        return tag()
    dry = '--dry-run' in args
    given = next((a for a in args if not a.startswith('-')), None)
    if given and not re.fullmatch(r'\d+\.\d+\.\d+', given):
        sys.exit('a version is three numbers: 1.2.3')
    if not dry and git('status', '--porcelain'):
        sys.exit('commit the changes first')
    subjects = git('log', '--reverse', '--format=%s', f'{last_release() or FORK}..HEAD').splitlines()
    commits = [c for c in map(parse, subjects) if c]
    cur = re.search(r'^version = "([^"]+)"', read(TOML), re.M)[1]
    new = given or next_version(cur, commits)
    if not new:
        sys.exit(f'nothing new for users since {cur}')
    text = notes(commits)
    print(f'{cur} -> {new}\n\n{text}')
    if dry:
        return
    write(TOML, replace_once(read(TOML), r'^version = "[^"]+"', f'version = "{new}"'))
    write(LOCK, replace_once(read(LOCK), r'(name = "weyrdrgb"\r?\nversion = )"[^"]+"', rf'\g<1>"{new}"'))
    old = read(LOG).replace('\r\n', '\n') if os.path.exists(LOG) else '# Changelog\n'
    head, _, rest = old.partition('\n## ')
    section = f'## {new} ({datetime.date.today().isoformat()})\n\n{text}\n'
    write(LOG, head.rstrip('\n') + '\n\n' + section + (f'\n## {rest}' if rest else ''))
    git('add', TOML, LOCK, LOG)
    git('commit', '-qm', f'release: v{new}')
    print(f'\ncommitted as release: v{new}')


if __name__ == '__main__':
    main()
