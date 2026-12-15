"""Offline tests using a local fake release and an injected downloader."""

import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from contextlib import redirect_stdout

from bump_fusion_addin import DOWNLOAD_PREFIX, bump, download


class BumpTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.assets = self.root / 'crates/lifeboat-core/assets'
        self.assets.mkdir(parents=True)
        self.source = self.root / 'crates/lifeboat-core/src/fusion.rs'
        self.source.parent.mkdir()
        self.source.write_text(
            'pub const BUILTIN_VERSION: &str = "0.1.0";\n'
            'pub const BUILTIN_SHA256: &str = "old";\n'
            'pub static BUILTIN_ZIP: &[u8] = include_bytes!("../assets/FusionBulkExport-0.1.0.zip");\n'
        )
        self.old = self.assets / 'FusionBulkExport-0.1.0.zip'
        self.old.write_bytes(b'old')
        self.zip = b'fake release archive'
        self.info = dict(version='0.2.0', sha256=hashlib.sha256(self.zip).hexdigest(),
                         zip_url=DOWNLOAD_PREFIX + 'v0.2.0/FusionBulkExport-0.2.0.zip')
        self.calls = []
        self.before = self.snapshot()

    def snapshot(self):
        return {str(p.relative_to(self.root)): p.read_bytes()
                for p in self.root.rglob('*') if p.is_file()}

    def fetch(self, url):
        self.calls.append(url)
        if url == DOWNLOAD_PREFIX + 'v0.2.0/FusionBulkExport-release.json':
            return json.dumps(self.info).encode()
        if url == self.info['zip_url']:
            return self.zip
        raise AssertionError(url)

    def run_bump(self, **kwargs):
        with redirect_stdout(io.StringIO()) as output:
            bump(self.root, '0.2.0', fetch=self.fetch, **kwargs)
        return output.getvalue()

    def test_replaces_asset_and_all_declarations(self):
        self.run_bump()
        self.assertFalse(self.old.exists())
        self.assertEqual((self.assets / 'FusionBulkExport-0.2.0.zip').read_bytes(), self.zip)
        text = self.source.read_text()
        self.assertIn('BUILTIN_VERSION: &str = "0.2.0"', text)
        self.assertIn(f'BUILTIN_SHA256: &str = "{self.info["sha256"]}"', text)
        self.assertIn('include_bytes!("../assets/FusionBulkExport-0.2.0.zip")', text)
        self.assertEqual(len(self.calls), 2)
        self.run_bump()  # Repeating the update is safe.

    def test_dry_run_verifies_and_prints_without_writes(self):
        output = self.run_bump(dry_run=True)
        self.assertIn('Would write', output)
        self.assertIn('Would delete', output)
        self.assertIn('Would update', output)
        self.assertEqual(len(self.calls), 2)
        self.assertEqual(self.snapshot(), self.before)

    def test_invalid_metadata_leaves_checkout_unchanged(self):
        for key, value in [('version', '0.3.0'), ('zip_url', 'https://example.org/x.zip'),
                           ('sha256', 'invalid'), ('sha256', '0' * 64)]:
            with self.subTest(key=key, value=value):
                original = self.info.copy()
                self.info[key] = value
                with self.assertRaises(ValueError):
                    self.run_bump()
                self.assertEqual(self.snapshot(), self.before)
                self.info = original

    def test_invalid_version_does_not_fetch(self):
        for version in ['v0.2.0', '../x', '0.2.0-rc1', '01.2.0']:
            with self.assertRaises(ValueError):
                bump(self.root, version, fetch=self.fetch)
        self.assertEqual(self.calls, [])

    def test_missing_declaration_leaves_files_unchanged(self):
        self.source.write_text('unexpected source')
        before = self.snapshot()
        with self.assertRaises(ValueError):
            self.run_bump()
        self.assertEqual(self.snapshot(), before)

    def test_download_failure_leaves_files_unchanged(self):
        def fail(url):
            if url.endswith('.json'):
                return self.fetch(url)
            raise OSError('download interrupted')
        with self.assertRaises(OSError):
            bump(self.root, '0.2.0', fetch=fail)
        self.assertEqual(self.snapshot(), self.before)

    def test_downloader_reads_local_fake_release(self):
        local = self.root / 'release.json'
        local.write_text(json.dumps(self.info))
        self.assertEqual(json.loads(download(local.as_uri())), self.info)


if __name__ == '__main__':
    unittest.main()
