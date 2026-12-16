"""Check guidance against the protocol implementation shipped in the add-in zip.

Release zips omit docs/job-protocol.md, so read its jobs.py constants instead.
Never import add-in code (it requires Fusion).
"""
import ast
import json
from pathlib import Path
import subprocess
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[1]


class FusionGuidanceTests(unittest.TestCase):
    def test_bundled_protocol_codes_have_explanation_and_next_step(self):
        codes = set()
        (addin,) = (ROOT / 'crates/lifeboat-core/assets').glob('FusionBulkExport-*.zip')
        with zipfile.ZipFile(addin) as archive:
            for suffix in ('/jobs.py', '/core.py'):
                name = next(n for n in archive.namelist() if n.endswith(suffix))
                tree = ast.parse(archive.read(name).decode('utf-8'))
                for node in ast.walk(tree):
                    if isinstance(node, ast.Assign):
                        names = {n.id for n in node.targets if isinstance(n, ast.Name)}
                        if names & {'MESSAGES'}:
                            codes.update(ast.literal_eval(node.value))
                        if names & {'CANCELED', 'CANCELED_OLD'}:
                            codes.add(ast.literal_eval(node.value))
                        if names & {'FINAL'}:
                            codes.update(n.value for n in node.value.elts if isinstance(n, ast.Constant))
                    if isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
                        if node.func.id in {'JobError', 'Trouble'} and node.args and isinstance(node.args[0], ast.Constant):
                            codes.add(node.args[0].value)
        self.assertGreaterEqual(len(codes), 16)
        script = """
const fs = require('node:fs');
const vm = require('node:vm');
const source = fs.readFileSync('ui/app.js', 'utf8');
const start = source.indexOf('const fusionGuidance =');
const end = source.indexOf('function renderFusionResult', start);
const context = vm.createContext({});
vm.runInContext(source.slice(start, end), context);
const codes = JSON.parse(process.argv[1]);
for (const code of codes) {
  const text = vm.runInContext('fusionGuidance[' + JSON.stringify(code) + ']', context);
  if (!Array.isArray(text) || text.length !== 2 || text.some(line => typeof line !== 'string' || !line.endsWith('.'))) {
    throw Error('Missing explanation or next step for ' + code);
  }
}
"""
        subprocess.run(['node', '-e', script, json.dumps(sorted(codes))], cwd=ROOT, check=True)
