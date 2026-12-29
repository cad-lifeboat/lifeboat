"""Validate release metadata and prepare the public installers."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import sys
import subprocess
import tomllib
import urllib.request

LATEST_URL = 'https://api.github.com/repos/cad-lifeboat/lifeboat/releases/latest'


def new_notes(root, version, fbe=None):
    """Scaffold notes from pending fragments and the newest installation instructions."""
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
    fragments = sorted((directory / 'unreleased').glob('*.md'))
    bullets = []
    for fragment in fragments:
        bullet = fragment.read_text(encoding='utf-8').strip()
        if fragment.is_symlink() or not re.fullmatch(r'- [^\s].*', bullet):
            raise ValueError(f'Expected one nonempty "- " bullet in {fragment}')
        bullets.append(bullet)
    changes = '## Changes\n\n' + ('\n'.join(bullets) if bullets else 'TODO: Describe changes.')
    content = f'TODO: Summarize this release.\n\n## Fusion\n\n{fusion}\n\n{changes}\n\n{instructions}\n'
    with destination.open('x', encoding='utf-8') as output:
        output.write(content)
    for fragment in fragments:
        fragment.unlink()
    return destination


def check(root, tag=None):
    version = tomllib.loads((root / 'Cargo.toml').read_text())['workspace']['package']['version']
    app = json.loads((root / 'app/tauri.conf.json').read_text())['version']
    export = tomllib.loads((root / 'crates/onshape-export/Cargo.toml').read_text())['package']['version']
    if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', version):
        raise ValueError('Expected a stable x.y.z version')
    if version != app or version != export:
        raise ValueError('The three release versions must agree')
    # Pull requests check this too: the tag's own check would find it only after the merge.
    notes = root / 'docs/release-notes' / f'v{version}.md'
    if notes.is_file():
        text = notes.read_text(encoding='utf-8')
        if re.search(r'\bTODO\b', text, re.IGNORECASE):
            raise ValueError('Release notes contain a TODO')
        if len(text.split('\n', 1)[0]) > 200:
            raise ValueError('Release notes first line exceeds 200 characters')
    if tag is not None:
        if tag != f'v{version}':
            raise ValueError('Tag must match the release version')
        if not notes.is_file() or not notes.read_text().strip():
            raise ValueError(f'Missing or empty release notes: {notes}')
        fusion_versions = re.findall(r'Fusion Bulk Export\s+v?([0-9]+\.[0-9]+\.[0-9]+)', text)
        fusion_versions += re.findall(r'fusion-bulk-export/releases/(?:tag|download)/v([0-9]+\.[0-9]+\.[0-9]+)', text)
        if fusion_versions:
            source = (root / 'crates/lifeboat-core/src/fusion.rs').read_text(encoding='utf-8')
            builtin = re.search(r'pub const BUILTIN_VERSION: &str = "([^"]+)";', source)
            # Notes may also link earlier add-in releases (0.1.9 named 0.7.1 and 0.7.2).
            if builtin is None or builtin[1] not in fusion_versions:
                raise ValueError('Release notes must name the built-in Fusion Bulk Export version')
        download = re.search(r'(?m)^## Download\n.*?(?=^## |\Z)', text, re.DOTALL)
        if download:
            for row in download[0].splitlines():
                if row.startswith('|') and any(value != version for value in
                        re.findall(r'[0-9]+\.[0-9]+\.[0-9]+', row)):
                    raise ValueError('Download table version must match the release version')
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


def update_data(version):
    return f'CAD.Lifeboat_{version}_amd64.AppImage.zsync'


MAC_UNAVAILABLE = "Not in this release yet; use the previous release's .dmg"


def mac_disclosure(fallback_tag=None, tag=None):
    if fallback_tag is None:
        return MAC_UNAVAILABLE
    def version(value):
        if not re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', value):
            raise ValueError('Expected a stable vX.Y.Z Mac fallback tag')
        return tuple(map(int, value[1:].split('.')))
    fallback = version(fallback_tag)
    if tag is not None and fallback >= version(tag):
        raise ValueError('Mac fallback must be earlier than the release')
    return f"Not in this release yet; use {fallback_tag}'s .dmg"


def unavailable_mac_row(row, tag):
    """Whether the row says that the Mac app is missing. A link in parentheses may follow (0.1.9)."""
    match = re.fullmatch(
        r"\| Mac[^|]*\| (Not in this release yet; use (?:the previous release|v[0-9]+\.[0-9]+\.[0-9]+)'s \.dmg)(?: \([^|]*\))? \|",
        row)
    if not match:
        return False
    if match[1] == MAC_UNAVAILABLE:
        return True
    fallback = re.search(r'v[0-9]+\.[0-9]+\.[0-9]+', match[1])[0]
    try:
        return match[1] == mac_disclosure(fallback, tag)
    except ValueError:
        return False


def release_notes(notes, missing_mac=False, mac_fallback_tag=None, tag=None):
    if not missing_mac:
        return notes
    disclosure = mac_disclosure(mac_fallback_tag, tag)
    notes, count = re.subn(r"(?m)^(\| Mac[^|]*\|)[^\n]*$",
                           lambda match: f'{match[1]} {disclosure} |', notes)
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


def verify(root, tag, download=False, get=None, allow_missing_mac=False, draft=False, mac_fallback_tag=None):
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
    # The update data of the AppImage came with 0.2.1.
    updates = update_data(version)
    if tuple(map(int, version.split('.'))) >= (0, 2, 1) and updates not in assets:
        missing.append(updates)
    extra = sorted(n for n in assets if n not in expected + ['SHA256SUMS', updates])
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

    body = release.get('body') or ''
    rows = re.findall(r'(?m)^\| Mac[^|]*\|[^\n]*$', body)
    if not missing_mac:
        stale = any('use ' in row and '.dmg' in row for row in rows)
        record(not stale, 'release notes do not direct Mac users to an older release when a dmg is present')
    else:
        valid = len(rows) == 1 and unavailable_mac_row(rows[0], tag)
        named = re.search(r"v[0-9]+\.[0-9]+\.[0-9]+", rows[0]) if valid else None
        try:
            releases = []
            page = 1
            listing = f'https://api.github.com/repos/{repo}/releases?per_page=30'
            while True:
                batch = json.loads(get(listing if page == 1 else f'{listing}&page={page}'))
                releases.extend(batch)
                if len(batch) < 30:
                    break
                page += 1
            def version_key(value):
                return tuple(map(int, value[1:].split('.')))
            candidates = [item['tag_name'] for item in releases
                          if re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', item.get('tag_name', ''))
                          and version_key(item['tag_name']) < version_key(tag)
                          and not item.get('draft') and not item.get('prerelease')
                          and any(a.get('name', '').endswith('.dmg') for a in item.get('assets', []))]
            fallback = max(candidates, key=version_key, default=None)
            valid = valid and named is not None and named[0] == fallback
            if mac_fallback_tag is not None:
                valid = (valid and mac_fallback_tag == fallback
                         and mac_disclosure(mac_fallback_tag, tag) in rows[0])
        except Exception:
            valid = False
        record(valid, 'Mac fallback is the newest earlier published release with a dmg')

    notes = root / 'docs/release-notes' / f'{tag}.md'
    try:
        want = notes.read_text().splitlines()[0]
    except (OSError, IndexError):
        record(False, f'release notes file {notes} is missing or empty')
    else:
        got = (release.get('body') or '').splitlines()
        record(got and got[0] == want, 'release body first line equals the notes first line')
    return results


def release_check(root, tag, get=None):
    """Read the tagged draft or release and check every download without mutations."""
    results = []
    if not re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', tag):
        return [(False, 'expected a stable vX.Y.Z tag')]
    get = get or fetch_draft
    cache = {}

    def cached(url):
        if url not in cache:
            cache[url] = get(url)
        return cache[url]

    repo = os.environ.get('GH_REPO') or os.environ.get('GITHUB_REPOSITORY') or 'cad-lifeboat/lifeboat'
    listing_url = f'https://api.github.com/repos/{repo}/releases?per_page=30'
    try:
        releases = []
        page = 1
        while True:
            batch = json.loads(cached(listing_url if page == 1 else f'{listing_url}&page={page}'))
            if not isinstance(batch, list):
                raise ValueError('expected a release listing')
            releases.extend(batch)
            if len(batch) < 30:
                break
            page += 1
        matches = [item for item in releases if item.get('tag_name') == tag]
        if len(matches) != 1:
            raise ValueError(f'expected one release for {tag}, found {len(matches)}')
        release = matches[0]
    except Exception as error:
        return [(False, f'release listing: {error}')]

    draft = bool(release.get('draft'))
    # Reuse the existing verifier without asking for latest: older tags are valid too.
    def selected(url):
        if url == listing_url:
            return json.dumps(releases).encode()
        if url == LATEST_URL:
            return json.dumps(release).encode()
        return cached(url)

    try:
        results.extend(verify(root, tag, True, selected, allow_missing_mac=True, draft=draft))
        assets = release.get('assets', [])
        names = [asset.get('name') for asset in assets]
        results.append((len(names) == len(set(names)), 'asset names are unique'))
        for asset in assets:
            name = asset.get('name')
            try:
                data = cached(asset['url' if draft else 'browser_download_url'])
                size = asset.get('size')
                valid = type(size) is int and size > 0 and len(data) == size
                results.append((valid, f'download size of {name} matches positive asset size ({size})'))
            except Exception as error:
                results.append((False, f'download of {name}: {error}'))
        manifest = next((a for a in assets if a.get('name') == 'SHA256SUMS'), None)
        if manifest:
            text = cached(manifest['url' if draft else 'browser_download_url']).decode('utf-8')
            entries = [re.fullmatch(r'([0-9a-f]{64})  (.+)', line) for line in text.splitlines()]
            valid = bool(entries) and all(entries)
            if valid:
                listed = [entry[2] for entry in entries]
                valid = len(listed) == len(set(listed))
            results.append((valid, 'checksum entries are valid and unique'))
        body = release.get('body') or ''
        for platform, filename in zip(('Mac', 'Windows', 'Linux'),
                                      (installer_names(tag[1:])[i] for i in (0, 1, 3))):
            rows = re.findall(rf'(?m)^\| {platform}[^|]*\|[^\n]*$', body)
            valid = len(rows) == 1 and filename in rows[0]
            if platform == 'Mac' and filename not in names:
                valid = len(rows) == 1 and unavailable_mac_row(rows[0], tag)
            if platform != 'Mac' or not any('use ' in row and '.dmg' in row for row in rows):
                results.append((valid, f'notes have one {platform} download row for this release or a Mac fallback'))
        if installer_names(tag[1:])[0] not in names:
            def version(value):
                return tuple(map(int, value[1:].split('.')))
            candidates = [item for item in releases
                          if re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', item.get('tag_name', ''))
                          and version(item['tag_name']) < version(tag)
                          and not item.get('draft') and not item.get('prerelease')
                          and any(a.get('name', '').endswith('.dmg') for a in item.get('assets', []))]
            fallback = max(candidates, key=lambda item: version(item['tag_name']), default=None)
            if fallback:
                dmg = next(a for a in fallback['assets'] if a.get('name', '').endswith('.dmg'))
                data = cached(dmg['browser_download_url'])
                results.append((bool(data) and len(data) == dmg.get('size'), 'Mac fallback download matches asset size'))
    except Exception as error:
        results.append((False, f'release check: {error}'))
    return results


def add_mac(root, tag, dmg, output=None, get=None):
    """Prepare a late Mac installer locally; never mutate the remote release."""
    if not re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', tag):
        raise ValueError('Expected a stable vX.Y.Z tag')
    version = tag[1:]
    mac, *existing = installer_names(version)
    if dmg.name.replace(' ', '.') != mac or not dmg.is_file():
        raise ValueError(f'Expected the Mac installer {mac}')
    # Finder window layout is optional: hdiutil images need no mounting here.
    # These broad bounds reject empty/truncated files and implausibly large installers.
    size = dmg.stat().st_size
    if not 1024 ** 2 <= size <= 16 * 1024 ** 3:
        raise ValueError('Mac installer size must be between 1 MiB and 16 GiB')
    with dmg.open('rb') as installer:
        installer.seek(-512, os.SEEK_END)
        if installer.read(4) != b'koly':
            raise ValueError('Mac installer must have a UDIF koly trailer in its final 512 bytes')
    repo = os.environ.get('GH_REPO') or os.environ.get('GITHUB_REPOSITORY') or 'cad-lifeboat/lifeboat'
    get = get or fetch
    release = json.loads(get(f'https://api.github.com/repos/{repo}/releases/tags/{tag}'))
    if release.get('tag_name') != tag or release.get('draft') or release.get('prerelease'):
        raise ValueError('Expected the tagged published stable release')
    assets = release.get('assets', [])
    if any(a['name'].lower().endswith('.dmg') for a in assets):
        raise ValueError('Release already has a .dmg')
    by_name = {a['name']: a for a in assets}
    if len(by_name) != len(assets) or set(by_name) - {update_data(version)} != set(existing + ['SHA256SUMS']):
        raise ValueError('Expected exactly four non-Mac installers and SHA256SUMS')
    old_sums = get(by_name['SHA256SUMS']['browser_download_url']).decode('utf-8')
    sums = {}
    for line in old_sums.splitlines():
        match = re.fullmatch(r'([0-9a-f]{64})  (.+)', line)
        if not match or match[2] in sums:
            raise ValueError('Invalid or duplicate checksum entry')
        sums[match[2]] = match[1]
    if set(sums) != set(existing):
        raise ValueError('Expected exactly the existing four checksums')
    for name in existing:
        digest = hashlib.sha256(get(by_name[name]['browser_download_url'])).hexdigest()
        if digest != sums[name]:
            raise ValueError(f'Existing checksum would change: {name}')
    notes = release.get('body') or ''
    row_pattern = r'(?m)^\| Mac[^|]*\|[^\n]*$'
    rows = re.findall(row_pattern, notes)
    template = (root / 'docs/release-notes' / f'{tag}.md').read_text(encoding='utf-8')
    normal = re.findall(row_pattern, template)
    if (len(rows) != 1 or not unavailable_mac_row(rows[0], tag) or len(normal) != 1
            or mac not in normal[0] or MAC_UNAVAILABLE in normal[0]):
        raise ValueError('Expected one unavailable Mac row and a normal tagged Mac row')
    notes = re.sub(row_pattern, lambda match: normal[0], notes)
    with dmg.open('rb') as installer:
        sums[mac] = hashlib.file_digest(installer, 'sha256').hexdigest()
    output = output or root / 'target' / f'add-mac-{tag}'
    output.mkdir(parents=True, exist_ok=False)
    shutil.copyfile(dmg, output / mac)
    (output / 'SHA256SUMS').write_text(
        ''.join(f'{sums[name]}  {name}\n' for name in sorted(sums)), encoding='utf-8')
    (output / 'release-notes.md').write_text(notes, encoding='utf-8')
    return [
        shlex.join(['gh', 'release', 'upload', tag, str(output / mac),
                    str(output / 'SHA256SUMS'), '--clobber', '--repo', repo]),
        shlex.join(['gh', 'release', 'edit', tag, '--notes-file',
                    str(output / 'release-notes.md'), '--repo', repo]),
    ]


def cask(root, tag, get=None):
    """Point the Homebrew cask at a published release: its version and the Mac installer's checksum."""
    if not re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', tag):
        raise ValueError('Expected a stable vX.Y.Z tag')
    mac = installer_names(tag[1:])[0]
    sums = (get or fetch)(f'https://github.com/cad-lifeboat/lifeboat/releases/download/{tag}/SHA256SUMS').decode('utf-8')
    found = re.findall(rf'(?m)^([0-9a-f]{{64}})  {re.escape(mac)}$', sums)
    if len(found) != 1:
        raise ValueError(f'SHA256SUMS of {tag} names no {mac}')
    path = root / 'Casks' / 'cad-lifeboat.rb'
    text = path.read_text(encoding='utf-8')
    for name, value in (('version', tag[1:]), ('sha256', found[0])):
        text, count = re.subn(rf'(?m)^  {name} "[^"]*"$', f'  {name} "{value}"', text)
        if count != 1:
            raise ValueError(f'The cask has {count} lines with {name}')
    path.write_text(text, encoding='utf-8')
    return f'The Homebrew cask installs {tag[1:]} now. Open a pull request with it.'


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['check', 'review', 'prepare', 'verify', 'new-notes', 'notes', 'add-mac', 'cask'])
    parser.add_argument('version', nargs='?', help='Release version for new-notes (x.y.z)')
    parser.add_argument('--fbe', help='Built-in Fusion Bulk Export version (x.y.z)')
    parser.add_argument('--tag')
    parser.add_argument('--dmg', type=Path)
    parser.add_argument('--source', type=Path)
    parser.add_argument('--output', type=Path)
    parser.add_argument('--download', action='store_true')
    parser.add_argument('--draft', action='store_true',
                        help='Verify the tagged draft using gh and GH_TOKEN')
    parser.add_argument('--allow-missing-mac', action='store_true',
                        help='Explicitly permit the four non-Mac installers')
    parser.add_argument('--mac-fallback-tag',
                        help='Newest earlier release with a .dmg (vX.Y.Z)')
    parser.add_argument('--notes-output', type=Path)
    return parser


if __name__ == '__main__':
    parser = build_parser()
    args = parser.parse_args()
    if args.command in ('new-notes', 'notes'):
        if args.command == 'notes':
            if args.version or not args.tag or not re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+', args.tag):
                parser.error('notes requires --tag vX.Y.Z and no positional version')
            args.version = args.tag[1:]
        if not args.version:
            parser.error('new-notes requires a version')
        try:
            print(new_notes(Path.cwd(), args.version, args.fbe))
        except (ValueError, OSError) as error:
            parser.error(str(error))
        sys.exit(0)
    if args.version is not None or args.fbe is not None:
        parser.error('version and --fbe are only supported for new-notes')
    if args.command == 'cask':
        if not args.tag:
            parser.error('cask requires --tag')
        try:
            print(cask(Path.cwd(), args.tag))
        except (ValueError, OSError) as error:
            parser.error(str(error))
        sys.exit(0)
    if args.command == 'add-mac':
        if not args.tag or args.dmg is None:
            parser.error('add-mac requires --tag and --dmg')
        try:
            for command in add_mac(Path.cwd(), args.tag, args.dmg, args.output):
                print(command)
        except (ValueError, OSError) as error:
            parser.error(str(error))
        sys.exit(0)
    if args.command == 'review':
        if not args.tag:
            parser.error('review requires --tag')
        results = release_check(Path.cwd(), args.tag)
        for ok, message in results:
            message = ' '.join(message.splitlines())
            print(f'{"OK" if ok else "FAIL"}: {message}')
        sys.exit(0 if all(ok for ok, _ in results) else 1)
    if args.command == 'verify':
        if not args.tag:
            parser.error('verify requires --tag')
        results = verify(Path.cwd(), args.tag, args.download, allow_missing_mac=args.allow_missing_mac, draft=args.draft, mac_fallback_tag=args.mac_fallback_tag)
        for ok, message in results:
            message = ' '.join(message.splitlines())
            print(f'{"OK" if ok else "FAIL"}: {message}')
        sys.exit(0 if all(ok for ok, _ in results) else 1)
    version = check(Path.cwd(), args.tag)
    if args.command == 'prepare':
        if not args.tag or args.source is None or args.output is None:
            parser.error('prepare requires --tag, --source, and --output')
        if args.mac_fallback_tag is not None:
            mac_disclosure(args.mac_fallback_tag, args.tag)
        prepare(args.source, args.output, version, args.allow_missing_mac)
        if args.notes_output:
            notes = (Path('docs/release-notes') / f'{args.tag}.md').read_text()
            missing_mac = not (args.output / installer_names(version)[0]).exists()
            args.notes_output.write_text(release_notes(notes, missing_mac, args.mac_fallback_tag, args.tag), encoding='utf-8')
