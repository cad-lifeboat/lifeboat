"""The Windows installer leans on the inside of one Tauri version. A new version needs a new look."""
import hashlib
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
INSTALLER = ROOT / 'app/installer'
PINNED = '2.12.5'
LOOK_AGAIN = (
    'The Tauri CLI version changed. In tauri-apps/tauri, tag tauri-cli-v<new>, folder '
    'crates/tauri-bundler/src/bundle/windows/nsis: see that PageReinstall in installer.nsi still sets '
    'the title $(alreadyInstalled) after it has compared the versions into $R0, with $R4 and $WixMode '
    'as app/installer/hooks.nsh uses them, and before it shows the page. Copy languages/English.nsh '
    'to app/installer/English.nsh again with its one change. Then update PINNED and ORIGINAL here.'
)
# SHA-256 of languages/English.nsh in that version.
ORIGINAL = '033e981b5c7d734c56e943d496aa0ca45df22da50617f91e80561e63b13bc2ef'
CHANGED = {
    '"{{product_name}} is open. Click OK to close it and go on."':
        '"{{product_name}} is running!$\\nClick OK to kill it"',
}


class WindowsInstaller(unittest.TestCase):
    def test_the_tauri_version_is_the_one_that_was_looked_at(self):
        for name in ('.github/workflows/installers.yml', '.github/workflows/shots.yml', 'docs/releases.md', 'README.md'):
            versions = re.findall(r'@tauri-apps/cli@([\w.+-]+)', (ROOT / name).read_text(encoding='utf-8'))
            self.assertTrue(versions, name)
            self.assertEqual(set(versions), {PINNED}, f'{name}: {LOOK_AGAIN}')

    def test_the_copied_texts_differ_from_the_original_only_where_meant(self):
        text = (INSTALLER / 'English.nsh').read_text(encoding='utf-8')
        # The comment that names the source is ours, too.
        text = ''.join(line for line in text.splitlines(keepends=True) if not line.startswith(';'))
        for ours, original in CHANGED.items():
            self.assertEqual(text.count(ours), 1, ours)
            text = text.replace(ours, original)
        self.assertEqual(hashlib.sha256(text.encode()).hexdigest(), ORIGINAL)

    def test_the_installer_is_built_with_both_files(self):
        config = json.loads((ROOT / 'app/tauri.conf.json').read_text(encoding='utf-8'))
        nsis = config['bundle']['windows']['nsis']
        self.assertEqual(nsis['customLanguageFiles'], {'English': 'installer/English.nsh'})
        self.assertEqual(nsis['installerHooks'], 'installer/hooks.nsh')
        self.assertNotIn('template', nsis)

    def test_only_an_older_setup_installation_skips_the_page(self):
        hooks = (INSTALLER / 'hooks.nsh').read_text(encoding='utf-8')
        block = re.search(r'!if "\$\{TEXT\}" == "\$\(alreadyInstalled\)"\n(.*?)!endif', hooks, re.S).group(1)
        self.assertEqual([line.strip() for line in block.strip().splitlines()], [
            '${If} $R0 = 1', '${AndIf} $R4 == "$(older)"', '${AndIf} $WixMode <> 1',
            '${AndIf} $PassiveMode <> 1', 'Abort', '${EndIf}'])


if __name__ == '__main__':
    unittest.main()
