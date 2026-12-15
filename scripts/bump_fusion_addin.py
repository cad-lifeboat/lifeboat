#!/usr/bin/env python3
"""Update the embedded Fusion add-in from a verified public release."""

import argparse
import hashlib
import json
from pathlib import Path
import re
from urllib.request import urlopen


DOWNLOAD_PREFIX = 'https://github.com/cad-lifeboat/fusion-bulk-export/releases/download/'
ROOT = Path(__file__).resolve().parents[1]


def download(url):
    with urlopen(url, timeout=60) as response:
        return response.read()


def bump(root, version, *, dry_run=False, fetch=download):
    """Fetch and validate everything before changing the checkout."""
    if not re.fullmatch(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)', version):
        raise ValueError('VERSION must be a plain version such as 0.6.2 (without v)')
    base = f'{DOWNLOAD_PREFIX}v{version}/'
    info_url = base + 'FusionBulkExport-release.json'
    info = json.loads(fetch(info_url))
    name = f'FusionBulkExport-{version}.zip'
    if not isinstance(info, dict) or info.get('version') != version:
        raise ValueError('Release metadata does not match VERSION')
    if info.get('zip_url') != base + name:
        raise ValueError('Release zip_url must name this version on the project release page')
    sha = info.get('sha256')
    if not isinstance(sha, str) or not re.fullmatch(r'[0-9a-f]{64}', sha):
        raise ValueError('Release sha256 must be 64 lowercase hexadecimal digits')
    source = root / 'crates/lifeboat-core/src/fusion.rs'
    original = source.read_text(encoding='utf-8')
    updated = original
    for pattern, replacement in (
        (r'(pub const BUILTIN_VERSION: &str = ")[^"]*(";)', rf'\g<1>{version}\2'),
        (r'(pub const BUILTIN_SHA256: &str = ")[^"]*(";)', rf'\g<1>{sha}\2'),
        (r'(pub static BUILTIN_ZIP: &\[u8\] = include_bytes!\(")[^"]*("\);)',
         rf'\g<1>../assets/{name}\2'),
    ):
        updated, count = re.subn(pattern, replacement, updated)
        if count != 1:
            raise ValueError('Expected exactly one embedded add-in declaration for each field')
    data = fetch(info['zip_url'])
    if hashlib.sha256(data).hexdigest() != sha:
        raise ValueError('Zip SHA256 does not match release metadata')
    assets = root / 'crates/lifeboat-core/assets'
    old = sorted(path for path in assets.glob('FusionBulkExport-*.zip') if path.name != name)
    print(f'Verified {info_url}')
    print(f'{"Would write" if dry_run else "Write"} {assets / name} (sha256 {sha})')
    for path in old:
        print(f'{"Would delete" if dry_run else "Delete"} {path}')
    print(f'{"Would update" if dry_run else "Update"} {source}: BUILTIN_VERSION, BUILTIN_SHA256, and include_bytes!')
    if not dry_run:
        (assets / name).write_bytes(data)
        source.write_text(updated, encoding='utf-8')
        for path in old:
            path.unlink()


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('version', metavar='VERSION')
    parser.add_argument('--dry-run', action='store_true', help='download and verify, then print the plan without writing files')
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        bump(ROOT, args.version, dry_run=args.dry_run)
    except (OSError, ValueError) as error:
        parser.exit(1, f'error: {error}\n')


if __name__ == '__main__':
    main()
