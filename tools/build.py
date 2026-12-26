#!/usr/bin/env python3
"""Builds a release: the audio module, then the app with it inside. Rust writes the folders of the building PC,
and with them the name of its user, into programs; here they get neutral names. tools/package.py refuses others.
Usage: python tools/build.py"""
import os
import subprocess

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def main() -> None:
    home = os.path.expanduser('~')
    cargo = os.environ.get('CARGO_HOME') or os.path.join(home, '.cargo')
    rustup = os.environ.get('RUSTUP_HOME') or os.path.join(home, '.rustup')
    # the last one that fits is taken
    names = [(home, 'home'), (ROOT, 'weyrdrgb'), (rustup, 'rustup'), (cargo, 'cargo')]
    flags = '\x1f'.join(f'--remap-path-prefix={path}={name}' for path, name in names)
    for part in ('apo', ''):
        subprocess.run(['cargo', 'build', '--release'], cwd=os.path.join(ROOT, 'rust', part), env={**os.environ, 'CARGO_ENCODED_RUSTFLAGS': flags}, check=True)


if __name__ == '__main__':
    main()
