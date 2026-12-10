"""Validate release metadata and prepare the five public installers."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import sys
import tomllib
import urllib.request

LATEST_URL = 'https://api.github.com/repos/cad-lifeboat/lifeboat/releases/latest'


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
        raise ValueError('Expected exactly one dmg, exe, msi, AppImage, and deb')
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


def installer_names(version):
    stem = f'CAD.Lifeboat_{version}_'
    return [stem + tail for tail in ('universal.dmg', 'x64-setup.exe', 'x64_en-US.msi', 'amd64.AppImage', 'amd64.deb')]


def fetch(url):
    request = urllib.request.Request(url, headers={'User-Agent': 'lifeboat-release-verify'})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def verify(root, tag, download=False, get=fetch):
    """Check the published release anonymously. Returns a list of (ok, message)."""
    results = []

    def record(ok, message):
        results.append((bool(ok), message))
        return ok

    try:
        release = json.loads(get(LATEST_URL))
    except Exception as error:
        record(False, f'latest release fetch: {error}')
        return results
    record(release.get('tag_name') == tag, f'latest tag is {tag} (got {release.get("tag_name")})')
    record(not release.get('draft') and not release.get('prerelease'), 'not a draft or prerelease')
    assets = {a.get('name'): a for a in release.get('assets', [])}
    expected = installer_names(tag.removeprefix('v'))
    missing = [n for n in expected + ['SHA256SUMS'] if n not in assets]
    extra = sorted(n for n in assets if n not in expected + ['SHA256SUMS'])
    record(not missing and not extra, f'assets are the 5 installers and SHA256SUMS (missing {missing}, unexpected {extra})')

    sums = {}
    if 'SHA256SUMS' in assets:
        try:
            text = get(assets['SHA256SUMS']['browser_download_url']).decode('utf-8')
            for line in text.splitlines():
                digest, _, name = line.partition('  ')
                sums[name] = digest
            record(sorted(sums) == sorted(expected), f'SHA256SUMS lists exactly the 5 installers (got {sorted(sums)})')
        except Exception as error:
            record(False, f'SHA256SUMS fetch: {error}')
    else:
        record(False, 'SHA256SUMS lists exactly the 5 installers (file missing)')

    if download:
        for name in expected:
            if name not in assets or name not in sums:
                record(False, f'sha256 of {name} (not available)')
                continue
            try:
                digest = hashlib.sha256(get(assets[name]['browser_download_url'])).hexdigest()
                record(digest == sums[name], f'sha256 of {name} matches SHA256SUMS')
            except Exception as error:
                record(False, f'sha256 of {name}: {error}')

    notes = root / 'docs/release-notes' / f'{tag}.md'
    try:
        want = notes.read_text().splitlines()[0]
    except (OSError, IndexError):
        record(False, f'release notes file {notes} is missing or empty')
    else:
        got = (release.get('body') or '').splitlines()
        record(got and got[0] == want, 'release body first line equals the notes first line')
    return results


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['check', 'prepare', 'verify'])
    parser.add_argument('--tag')
    parser.add_argument('--source', type=Path)
    parser.add_argument('--output', type=Path)
    parser.add_argument('--download', action='store_true')
    args = parser.parse_args()
    if args.command == 'verify':
        if not args.tag:
            parser.error('verify requires --tag')
        results = verify(Path.cwd(), args.tag, args.download)
        for ok, message in results:
            print(f'{"OK" if ok else "FAIL"}: {message}')
        sys.exit(0 if all(ok for ok, _ in results) else 1)
    version = check(Path.cwd(), args.tag)
    if args.command == 'prepare':
        if not args.tag or args.source is None or args.output is None:
            parser.error('prepare requires --tag, --source, and --output')
        prepare(args.source, args.output, version)
