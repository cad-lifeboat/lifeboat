#!/usr/bin/env python3
"""Screenshot tour of the installed Lifeboat on a Windows desktop (the CI runner's).

The workflow builds Lifeboat with WebView2's DevTools port on (shots.yml), so this script can click the page's own
buttons by id and wait for text, and it captures the real window (frame included) with
PowerShell + System.Drawing. Nothing is signed in and no real account is used: the Fusion part
installs into a demo profile, and the Onshape part stops at Onshape's sign-in page.

  windows_tour.py <Lifeboat.exe> <output folder>

Needs: Python 3.9+, `pip install websocket-client`.
"""
import json
import os
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

import websocket  # websocket-client

PORT = 9233
DEMO = Path(r'C:\lb-demo')


def wait(what, check, timeout=60.0, every=0.25):
    end = time.time() + timeout
    while time.time() < end:
        value = check()
        if value:
            return value
        time.sleep(every)
    raise SystemExit('Timed out waiting for %s' % what)


class Page:
    def __init__(self):
        def target():
            try:
                with urllib.request.urlopen('http://127.0.0.1:%d/json' % PORT, timeout=2) as r:
                    pages = [t for t in json.load(r) if t.get('type') == 'page']
                return pages[0] if pages else None
            except OSError:
                return None
        page = wait('the Lifeboat page', target, timeout=120)
        self.ws = websocket.create_connection(page['webSocketDebuggerUrl'], timeout=30)
        self.n = 0

    def eval(self, expression):
        self.n += 1
        self.ws.send(json.dumps({'id': self.n, 'method': 'Runtime.evaluate',
                                 'params': {'expression': expression, 'awaitPromise': True, 'returnByValue': True}}))
        while True:
            message = json.loads(self.ws.recv())
            if message.get('id') == self.n:
                result = message.get('result', {})
                if 'exceptionDetails' in result:
                    raise SystemExit('Page error: %s' % result['exceptionDetails'])
                return result.get('result', {}).get('value')

    def click(self, element_id):
        ok = self.eval('(() => { const e = document.getElementById(%s); if (!e || e.disabled) return false; e.click(); return true; })()'
                       % json.dumps(element_id))
        if not ok:
            raise SystemExit('Cannot click #%s' % element_id)

    def text(self, element_id):
        return self.eval('(document.getElementById(%s) || {}).innerText || ""' % json.dumps(element_id)) or ''

    def visible(self, element_id):
        return self.eval('(() => { const e = document.getElementById(%s); return !!e && !e.hidden && e.offsetParent !== null; })()'
                         % json.dumps(element_id))

    def set_value(self, element_id, value):
        self.eval('document.getElementById(%s).value = %s' % (json.dumps(element_id), json.dumps(value)))


SHOT_PS = r'''
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool r);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int size);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
[W]::SetProcessDPIAware() | Out-Null
$p = Get-Process -Name lifeboat,Lifeboat -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
if (-not $p) { throw "no Lifeboat window" }
$h = $p.MainWindowHandle
if ("{size}" -ne "") { $s = "{size}".Split("x"); [W]::MoveWindow($h, 20, 0, [int]$s[0], [int]$s[1], $true) | Out-Null; Start-Sleep -Milliseconds 600 }
[W]::SetForegroundWindow($h) | Out-Null
Start-Sleep -Milliseconds 400
$r = New-Object W+RECT
# The visible frame (GetWindowRect includes the invisible resize border, which shows the desktop).
if ([W]::DwmGetWindowAttribute($h, 9, [ref]$r, 16) -ne 0) { [W]::GetWindowRect($h, [ref]$r) | Out-Null }
$w = $r.Right - $r.Left; $hh = $r.Bottom - $r.Top
$bmp = New-Object System.Drawing.Bitmap $w, $hh
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
$bmp.Save("{path}", [System.Drawing.Imaging.ImageFormat]::Png)
'''


def shot(out, name, size=''):
    path = str(Path(out) / name)
    script = SHOT_PS.replace('{path}', path).replace('{size}', size)
    subprocess.run(['powershell', '-NoProfile', '-Command', script], check=True)
    print('shot', name)


def main(exe, out):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    for sub in ('AppData\\Roaming', 'AppData\\Local', 'Documents'):
        (DEMO / sub).mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, USERPROFILE=str(DEMO), APPDATA=str(DEMO / 'AppData' / 'Roaming'))
    app = subprocess.Popen([exe], env=env)
    try:
        page = Page()
        wait('the home screen', lambda: page.visible('go-fusion'))
        time.sleep(1.0)
        shot(out, '04-home.png', '1200x700')

        page.click('go-fusion')
        wait('the Fusion status', lambda: 'Checking' not in page.text('f-offer'), timeout=90)
        time.sleep(0.5)
        shot(out, '05-fusion-ready.png')
        page.click('f-install')
        wait('the install', lambda: page.visible('f-done') or 'error' in (page.eval("document.getElementById('f-message').className") or ''), timeout=120)
        time.sleep(0.8)
        shot(out, '07-fusion-installed.png')
        manifest = DEMO / 'AppData' / 'Roaming' / 'Autodesk' / 'Autodesk Fusion 360' / 'API' / 'AddIns' / 'FusionBulkExport' / 'FusionBulkExport.manifest'
        print('installed manifest:', json.loads(manifest.read_text(encoding='utf-8')).get('version') if manifest.exists() else 'MISSING')

        page.eval("document.querySelector('#fusion [data-back]').click()")
        page.click('go-fusion')
        wait('the second check', lambda: 'Checking' not in page.text('f-offer'), timeout=90)
        time.sleep(0.5)
        shot(out, '08-fusion-up-to-date.png')

        page.eval("document.querySelector('#fusion [data-back]').click()")
        page.click('go-onshape')
        wait('the folder', lambda: page.eval("document.getElementById('o-folder').value"))
        time.sleep(0.5)
        shot(out, '09-onshape-form.png')
        if page.eval("document.getElementById('o-all').checked"):
            page.click('o-all')  # links, not the whole account
        page.click('o-start')
        wait('the empty-links message', lambda: page.text('o-message'))
        shot(out, '10-onshape-empty-error.png')

        page.set_value('o-links', 'https://cad.onshape.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef')
        page.click('o-start')
        wait('the running screen', lambda: page.visible('o-run'))
        time.sleep(6.0)  # the browser opens on Onshape's sign-in page
        shot(out, '12-onshape-running.png')
        page.click('r-stop')
        wait('the stopped screen', lambda: not page.visible('r-stop') and page.visible('r-open'), timeout=60)
        time.sleep(0.5)
        shot(out, '13-onshape-stopped.png')

        page.eval("document.querySelector('#onshape [data-back]').click()")
        wait('home', lambda: page.visible('go-fusion'))
        shot(out, '15-home-narrow.png', '560x480')
    finally:
        app.terminate()
        try:
            app.wait(10)
        except subprocess.TimeoutExpired:
            app.kill()
    agent = DEMO / '.cad-export' / 'agents' / 'lifeboat-onshape.json'
    print('agent file after quit:', 'still there' if agent.exists() else 'gone')


if __name__ == '__main__':
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    main(sys.argv[1], sys.argv[2])
