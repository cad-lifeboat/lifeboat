"""Validate release metadata and prepare the public installers."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys
import subprocess
import tomllib
import urllib.request

LATEST_URL = 'https://api.github.com/repos/cad-lifeboat/lifeboat/releases/latest'


def new_notes(root, version, fbe=None):
    """Scaffold notes using the newest release's installation instructions."""
    for value in (version, fbe):
        if value is not None and not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', value):
            raise ValueError('Expected a stable x.y.z version')
    directory = root / 'docs/release-notes'
    destination = directory / f'v{version}.md'
    if destination.exists():
        raise FileExistsError(f'Refusing to overwrite {destination}')
    candidates = []
    for path in directory.glob('v*.md'):
        match = re.fullmatch(r'v([0-9]+)\.([0-9]+)\.([0-9]+)\.md', path.name)
        if match:
            candidates.append((tuple(map(int, match.groups())), path))
    if not candidates:
        raise ValueError('No release notes available as a template')
    previous, template = max(candidates)
    text = template.read_text(encoding='utf-8')
    sections = []
    for heading in ('Download', 'Opening it the first time'):
        match = re.search(rf'(?m)^## {heading}\n.*?(?=^## |\Z)', text, re.DOTALL)
        if match is None:
            raise ValueError(f'Template is missing the {heading} section')
        sections.append(match.group().strip())
    instructions = '\n\n'.join(sections).replace('.'.join(map(str, previous)), version)
    fusion = 'TODO: Describe Fusion changes.'
    if fbe is not None:
        fusion = (f'**Fusion Bulk Export {fbe}** is the built-in add-in '
                  '(CAD Lifeboat still installs a newer release when one is out). '
                  f'See its [release notes](https://github.com/cad-lifeboat/fusion-bulk-export/releases/tag/v{fbe}).')
    content = f'TODO: Summarize this release.\n\n## Fusion\n\n{fusion}\n\n{instructions}\n'
    with destination.open('x', encoding='utf-8') as output:
        output.write(content)
    return destination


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


def prepare(source, output, version, allow_missing_mac=False):
    files = sorted(p for p in source.rglob('*') if p.is_file())
    names = [p.name.replace(' ', '.') for p in files]
    expected = installer_names(version)
    if allow_missing_mac and not any(p.suffix == '.dmg' for p in files):
        expected = installer_names(version, allow_missing_mac=True)
    if sorted(names) != sorted(expected):
        raise ValueError(f'Expected exactly these installers: {expected}')
    output.mkdir(parents=True, exist_ok=False)
    sums = []
    for path, name in sorted(zip(files, names), key=lambda pair: pair[1]):
        destination = output / name
        shutil.copyfile(path, destination)
        with destination.open("rb") as installer:
            digest = hashlib.file_digest(installer, "sha256").hexdigest()
        sums.append(f'{digest}  {name}\n')
    (output / 'SHA256SUMS').write_text(''.join(sums), encoding='utf-8')


def installer_names(version, allow_missing_mac=False):
    stem = f'CAD.Lifeboat_{version}_'
    tails = ['universal.dmg', 'x64-setup.exe', 'x64_en-US.msi', 'amd64.AppImage', 'amd64.deb']
    return [stem + tail for tail in (tails[1:] if allow_missing_mac else tails)]


MAC_UNAVAILABLE = "Not in this release yet; use the previous release's .dmg"


def release_notes(notes, missing_mac=False):
    if not missing_mac:
        return notes
    notes, count = re.subn(r"(?m)^(\| Mac[^|]*\|)[^\n]*$",
                           lambda match: f'{match[1]} {MAC_UNAVAILABLE} |', notes)
    if count != 1:
        raise ValueError('Expected one Mac row in the release notes Download table')
    return notes


def fetch(url):
    request = urllib.request.Request(url, headers={'User-Agent': 'lifeboat-release-verify'})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def fetch_draft(url):
    """Use gh authentication for draft metadata and binary asset downloads."""
    accept = 'application/octet-stream' if '/releases/assets/' in url else 'application/vnd.github+json'
    return subprocess.run(['gh', 'api', url, '-H', f'Accept: {accept}'],
                          check=True, capture_output=True).stdout


def verify(root, tag, download=False, get=None, allow_missing_mac=False, draft=False):
    """Check a published release or an authenticated draft. Returns (ok, message) pairs."""
    results = []

    def record(ok, message):
        results.append((bool(ok), message))
        return ok

    get = get or (fetch_draft if draft else fetch)
    repo = os.environ.get('GH_REPO') or os.environ.get('GITHUB_REPOSITORY') or 'cad-lifeboat/lifeboat'
    # GitHub answers 404 for a draft asked for by its tag: look it up in the list.
    url = f'https://api.github.com/repos/{repo}/releases?per_page=30' if draft else LATEST_URL
    label = 'draft' if draft else 'latest'
    try:
        release = json.loads(get(url))
        if draft:
            found = [item for item in release if item.get('tag_name') == tag]
            if len(found) != 1:
                raise ValueError(f'expected one release for {tag}, found {len(found)}')
            release = found[0]
    except Exception as error:
        record(False, f'{label} release fetch: {error}')
        return results
    record(release.get('tag_name') == tag, f'{label} tag is {tag} (got {release.get("tag_name")})')
    if draft:
        record(release.get('draft') and not release.get('prerelease'), 'is a draft and not a prerelease')
    else:
        record(not release.get('draft') and not release.get('prerelease'), 'not a draft or prerelease')
    assets = {a.get('name'): a for a in release.get('assets', [])}
    version = tag.removeprefix('v')
    missing_mac = installer_names(version)[0] not in assets
    skip_mac = allow_missing_mac and missing_mac
    expected = installer_names(version, skip_mac)
    missing = [n for n in expected + ['SHA256SUMS'] if n not in assets]
    extra = sorted(n for n in assets if n not in expected + ['SHA256SUMS'])
    record(not missing and not extra, f'assets are {len(expected)} installers and SHA256SUMS (missing {missing}, unexpected {extra})')

    sums = {}
    if 'SHA256SUMS' in assets:
        try:
            text = get(assets['SHA256SUMS']['url' if draft else 'browser_download_url']).decode('utf-8')
            for line in text.splitlines():
                digest, _, name = line.partition('  ')
                sums[name] = digest
            record(sorted(sums) == sorted(expected), f'SHA256SUMS lists exactly {len(expected)} installers (got {sorted(sums)})')
        except Exception as error:
            record(False, f'SHA256SUMS fetch: {error}')
    else:
        record(False, f'SHA256SUMS lists exactly {len(expected)} installers (file missing)')

    if download:
        for name in expected:
            if name not in assets or name not in sums:
                record(False, f'sha256 of {name} (not available)')
                continue
            try:
                digest = hashlib.sha256(get(assets[name]['url' if draft else 'browser_download_url'])).hexdigest()
                record(digest == sums[name], f'sha256 of {name} matches SHA256SUMS')
            except Exception as error:
                record(False, f'sha256 of {name}: {error}')

    if allow_missing_mac and missing_mac:
        record(MAC_UNAVAILABLE in (release.get('body') or ''), 'release notes disclose missing Mac installer')

    notes = root / 'docs/release-notes' / f'{tag}.md'
    try:
        want = notes.read_text().splitlines()[0]
    except (OSError, IndexError):
        record(False, f'release notes file {notes} is missing or empty')
    else:
        got = (release.get('body') or '').splitlines()
        record(got and got[0] == want, 'release body first line equals the notes first line')
    return results


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['check', 'prepare', 'verify', 'new-notes'])
    parser.add_argument('version', nargs='?', help='Release version for new-notes (x.y.z)')
    parser.add_argument('--fbe', help='Built-in Fusion Bulk Export version (x.y.z)')
    parser.add_argument('--tag')
    parser.add_argument('--source', type=Path)
    parser.add_argument('--output', type=Path)
    parser.add_argument('--download', action='store_true')
    parser.add_argument('--draft', action='store_true',
                        help='Verify the tagged draft using gh and GH_TOKEN')
    parser.add_argument('--allow-missing-mac', action='store_true',
                        help='Explicitly permit the four non-Mac installers')
    parser.add_argument('--notes-output', type=Path)
    return parser


if __name__ == '__main__':
    parser = build_parser()
    args = parser.parse_args()
    if args.command == 'new-notes':
        if not args.version:
            parser.error('new-notes requires a version')
        try:
            print(new_notes(Path.cwd(), args.version, args.fbe))
        except (ValueError, OSError) as error:
            parser.error(str(error))
        sys.exit(0)
    if args.version is not None or args.fbe is not None:
        parser.error('version and --fbe are only supported for new-notes')
    if args.command == 'verify':
        if not args.tag:
            parser.error('verify requires --tag')
        results = verify(Path.cwd(), args.tag, args.download, allow_missing_mac=args.allow_missing_mac, draft=args.draft)
        for ok, message in results:
            print(f'{"OK" if ok else "FAIL"}: {message}')
        sys.exit(0 if all(ok for ok, _ in results) else 1)
    version = check(Path.cwd(), args.tag)
    if args.command == 'prepare':
        if not args.tag or args.source is None or args.output is None:
            parser.error('prepare requires --tag, --source, and --output')
        prepare(args.source, args.output, version, args.allow_missing_mac)
        if args.notes_output:
            notes = (Path('docs/release-notes') / f'{args.tag}.md').read_text()
            missing_mac = not (args.output / installer_names(version)[0]).exists()
            args.notes_output.write_text(release_notes(notes, missing_mac), encoding='utf-8')
