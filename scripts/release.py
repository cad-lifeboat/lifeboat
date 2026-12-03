"""Validate release metadata and prepare the five public installers."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import tomllib


def check(root, tag=None):
    version = tomllib.loads((root / 'Cargo.toml').read_text())['workspace']['package']['version']
    app = json.loads((root / 'app/tauri.conf.json').read_text())['version']
    export = tomllib.loads((root / 'crates/onshape-export/Cargo.toml').read_text())['package']['version']
    if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', version):
        raise ValueError('Expected a stable x.y.z version')
    if version != app or version != export:
        raise ValueError('The three release versions must agree')
    if tag is not None:
        if tag != f'v{version}':
            raise ValueError('Tag must match the release version')
        notes = root / 'docs/release-notes' / f'{tag}.md'
        if not notes.is_file() or not notes.read_text().strip():
            raise ValueError(f'Missing or empty release notes: {notes}')
    return version


def prepare(source, output, version):
    suffixes = {'.dmg', '.exe', '.msi', '.AppImage', '.deb'}
    files = sorted(p for p in source.rglob('*') if p.is_file())
    if len(files) != 5 or {p.suffix for p in files} != suffixes:
        raise ValueError('Expected exactly one dmg, exe, msi, AppImage and deb')
    names = [p.name.replace(' ', '.') for p in files]
    if len(set(names)) != 5 or any(not n.startswith(f'CAD.Lifeboat_{version}_') for n in names):
        raise ValueError('Unexpected installer name or version')
    output.mkdir(parents=True, exist_ok=False)
    sums = []
    for path, name in sorted(zip(files, names), key=lambda pair: pair[1]):
        destination = output / name
        shutil.copyfile(path, destination)
        with destination.open("rb") as installer:
            digest = hashlib.file_digest(installer, "sha256").hexdigest()
        sums.append(f'{digest}  {name}\n')
    (output / 'SHA256SUMS').write_text(''.join(sums), encoding='utf-8')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['check', 'prepare'])
    parser.add_argument('--tag')
    parser.add_argument('--source', type=Path)
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    version = check(Path.cwd(), args.tag)
    if args.command == 'prepare':
        if not args.tag or args.source is None or args.output is None:
            parser.error('prepare requires --tag, --source and --output')
        prepare(args.source, args.output, version)
