#!/usr/bin/env python3
"""The last release as a person has it, then a new one installed over it through the real installer.

Both are the published files, unchanged. The settings, the start menu, the list of installed apps, and
the saved files have to be the same afterward. Then it photographs the start page, About, and
what the app says about a folder that isn't there. Meant for a throwaway Windows computer (looks.yml).

  windows_upgrade.py <old setup.exe> <new setup.exe> <new version> <picture folder>

Needs: `pip install websocket-client pillow`.
"""
import ctypes
import hashlib
import json
import os
import subprocess
import sys
import time
import urllib.request
import winreg
from ctypes import wintypes
from pathlib import Path

import websocket
from PIL import ImageGrab

OLD, NEW, VERSION, PICTURES = sys.argv[1], sys.argv[2], sys.argv[3].lstrip('v'), Path(sys.argv[4])
PICTURES.mkdir(parents=True, exist_ok=True)
LOCAL, ROAMING = Path(os.environ['LOCALAPPDATA']), Path(os.environ['APPDATA'])
EXE = LOCAL / 'CAD Lifeboat' / 'lifeboat.exe'
OUT = Path(r'C:\Backup\My Onshape')
DESIGN = 'ISO-10303-21;END-ISO-10303-21;'
LINK = 'https://cad.onshape.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef'
user32 = ctypes.windll.user32
user32.SetProcessDPIAware()
EACH = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
count = 0


def shot(name):
    global count
    count += 1
    ImageGrab.grab().save(PICTURES / f'{count:02}-{name}.png')


def wait(what, check, seconds=60):
    end = time.time() + seconds
    while time.time() < end:
        value = check()
        if value:
            return value
        time.sleep(.3)
    shot('timeout')
    raise SystemExit('Timed out waiting for ' + what)


class Page:
    """The app's own page, through the DevTools port that open_port() asks WebView2 for."""

    def __init__(self):
        def target():
            try:
                with urllib.request.urlopen('http://127.0.0.1:9233/json', timeout=2) as answer:
                    return next((t for t in json.load(answer) if t['type'] == 'page'), None)
            except OSError:
                return None
        self.socket = websocket.create_connection(wait('the page', target, 90)['webSocketDebuggerUrl'], timeout=30)
        self.number = 0
        wait('the start page', lambda: self.seen('go-onshape') and self.js("document.getElementById('version').textContent"))

    def js(self, code):
        self.number += 1
        self.socket.send(json.dumps({'id': self.number, 'method': 'Runtime.evaluate', 'params': {
            'expression': code, 'awaitPromise': True, 'returnByValue': True}}))
        while True:
            message = json.loads(self.socket.recv())
            if message.get('id') == self.number:
                return message['result'].get('result', {}).get('value')

    def text(self, name):
        return self.js(f"document.getElementById('{name}')?.innerText || ''")

    def value(self, name):
        return self.js(f"document.getElementById('{name}')?.value || ''")

    def put(self, name, value):
        self.js(f"(()=>{{const e=document.getElementById('{name}');e.value={json.dumps(value)};"
                "e.dispatchEvent(new Event('input'));e.dispatchEvent(new Event('change'))})()")

    def off(self, name):
        self.js(f"(()=>{{const e=document.getElementById('{name}');if(e.checked)e.click()}})()")

    def click(self, name):
        if not self.js(f"(()=>{{const e=document.getElementById('{name}');if(!e||e.disabled)return false;e.click();return true}})()"):
            raise SystemExit('Cannot click ' + name)

    def seen(self, name):
        return self.js(f"(()=>{{const e=document.getElementById('{name}');return !!e&&!e.hidden&&e.offsetParent!==null}})()")

    def home(self):
        self.js("document.querySelector('#onshape [data-back]').click()")
        time.sleep(2)

    def settings(self):
        return {'folder': self.value('o-folder'), 'pace': self.value('o-pace'),
                'sign in again': self.js("document.getElementById('o-sign-in').checked"),
                'kept': self.js('JSON.stringify(Object.keys(localStorage).sort())')}


def open_port():
    """The published app has no DevTools port. This policy opens one without changing the app."""
    with winreg.CreateKeyEx(winreg.HKEY_LOCAL_MACHINE, r'Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments',
                            0, winreg.KEY_WRITE) as key:
        winreg.SetValueEx(key, 'lifeboat.exe', 0, winreg.REG_SZ, '--remote-debugging-port=9233 --remote-allow-origins=*')


def installed():
    """The versions that Windows lists under Installed apps."""
    found = set()
    for hive in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
        for view in (winreg.KEY_WOW64_64KEY, winreg.KEY_WOW64_32KEY):
            try:
                root = winreg.OpenKey(hive, r'Software\Microsoft\Windows\CurrentVersion\Uninstall', 0, winreg.KEY_READ | view)
            except OSError:
                continue
            for index in range(winreg.QueryInfoKey(root)[0]):
                name = winreg.EnumKey(root, index)
                with winreg.OpenKey(root, name) as key:
                    try:
                        title = winreg.QueryValueEx(key, 'DisplayName')[0]
                        if 'lifeboat' in str(title).lower():
                            found.add((hive, name, winreg.QueryValueEx(key, 'DisplayVersion')[0]))
                    except OSError:
                        pass
    return sorted(version for _, _, version in found)


def start_menu():
    return [p for root in (ROAMING, Path(os.environ['PROGRAMDATA']))
            for p in (root / 'Microsoft/Windows/Start Menu').rglob('*Lifeboat*')]


def sums(folder):
    return {str(p.relative_to(folder)): hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.rglob('*') if p.is_file()}


def words(window):
    buffer = ctypes.create_unicode_buffer(600)
    user32.GetWindowTextW(window, buffer, 600)
    return buffer.value


def inner(window):
    found = []
    user32.EnumChildWindows(window, EACH(lambda h, _: found.append(h) or True), 0)
    return found


def dialog():
    """The installer's window, or a question on top of it."""
    found = []
    user32.EnumWindows(EACH(lambda h, _: found.append(h) or True), 0)
    for window in found:
        kind = ctypes.create_unicode_buffer(60)
        user32.GetClassNameW(window, kind, 60)
        if (kind.value == '#32770' and user32.IsWindowVisible(window) and user32.IsWindowEnabled(window)
                and words(window).startswith('CAD Lifeboat')):
            return window
    return None


def install_over(path):
    """Clicks through the installer as it stands, and returns the words of its pages."""
    setup = subprocess.Popen([path])
    last, pages, finished = None, '', False
    for _ in range(150):
        if setup.poll() is not None:
            break
        time.sleep(1)
        window = dialog()
        button = window and (user32.GetDlgItem(window, 1) or user32.GetDlgItem(window, 6) or user32.GetDlgItem(window, 2))
        if not button or not user32.IsWindowEnabled(button):
            continue
        label = words(button).replace('&', '')
        text = ' / '.join(words(c) for c in inner(window) if words(c) and user32.IsWindowVisible(c))
        if (window, text) != last:
            user32.SetForegroundWindow(window)
            time.sleep(.4)
            shot('installer')
            print('page:', label, '|', text[:300])
        last, pages = (window, text), pages + text + '\n'
        user32.PostMessageW(window, 0x111, user32.GetDlgCtrlID(button), button)
        finished = finished or label == 'Finish'
    try:
        setup.wait(20)
    except subprocess.TimeoutExpired:
        shot('stuck')
        raise
    if not finished:
        raise SystemExit('The installer never came to its last page')
    return pages


def main():
    open_port()
    subprocess.run([OLD, '/S'], check=True, timeout=120)
    print('installed before:', installed())
    subprocess.Popen([str(EXE)])
    page = Page()

    # Settings and saved files, as a person leaves them.
    page.click('go-onshape')
    suggested = Path(wait('the form', lambda: page.value('o-folder')))
    for folder in (OUT, suggested):
        folder.mkdir(parents=True, exist_ok=True)
        (folder / 'Bracket.step').write_text(DESIGN)
    page.put('o-folder', str(OUT))
    page.put('o-pace', 'slow')
    page.off('o-sign-in')
    page.off('o-all')
    page.put('o-links', LINK)
    page.click('o-start')
    wait('the export', lambda: page.seen('r-stop') or page.text('o-message'))
    time.sleep(8)
    page.click('r-stop')
    wait('the end of the export', lambda: page.seen('r-open') and not page.seen('r-stop'))
    page.home()
    shot('old-version')
    before, files = page.settings(), sums(OUT)
    print('before:', before)

    # The old app is still open, as it often is. The last page opens the new one.
    pages = install_over(NEW)
    page = Page()
    version = page.js("document.getElementById('version').textContent")
    time.sleep(3)
    shot('new-version')
    page.js("document.getElementById('about').open=true;document.getElementById('about').scrollIntoView()")
    time.sleep(1)
    shot('about')
    page.click('go-onshape')
    wait('the form', lambda: page.value('o-folder'))
    time.sleep(2)
    shot('settings-kept')
    after, now = page.settings(), sums(OUT)
    print('after:', version, after)

    # A folder chosen earlier whose drive is gone.
    page.put('o-folder', r'E:\Backup\My Onshape')
    page.js('updateFolderText()')
    page.off('o-all')
    page.put('o-links', LINK)
    page.click('o-start')
    error = wait('the message about the folder', lambda: page.text('o-folder-message'))
    button = page.js('document.activeElement.id')
    time.sleep(1)
    shot('folder-gone')
    print('folder gone:', error, '| button:', button)

    running = subprocess.run(['tasklist', '/fi', 'imagename eq lifeboat.exe', '/fo', 'csv', '/nh'], capture_output=True, text=True).stdout
    problems = [what for what, wrong in {
        'the installer asked about the old version': 'uninstall' in pages.lower() or 'already' in pages.lower(),
        f'the app says version {version}': version != VERSION,
        f'Installed apps lists {installed()}': installed() != [VERSION],
        'not one start menu entry': len(start_menu()) != 1,
        'settings changed': after != before,
        'saved files changed': now != files or not (suggested / 'Bracket.step').exists(),
        'not one app running': running.count('lifeboat.exe') != 1,
        'the message does not name the folder': 'E:' not in error,
        'the button that helps is not chosen': button != 'o-choose',
    }.items() if wrong]
    print('problems:', '; '.join(problems) or 'none')
    raise SystemExit(bool(problems))


if __name__ == '__main__':
    main()
