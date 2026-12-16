"""Exercise the shipped DMG; platform commands are mockable on Linux."""
import plistlib
from pathlib import Path
import subprocess
import tempfile
import time


def run(command, deadline):
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise RuntimeError('macOS smoke test exceeded its time budget')
    return subprocess.run(command, capture_output=True, timeout=min(remaining, 20), check=True)


def window_visible(pid, deadline):
    # System Events reports accessibility permission separately from an empty window list.
    script = f'''tell application "System Events"
if not UI elements enabled then return "unavailable"
set matches to application processes whose unix id is {pid}
if (count of matches) is 0 then return "missing"
tell item 1 of matches
if exists (window "CAD Lifeboat") then return "visible"
end tell
return "missing"
end tell'''
    try:
        result = run(['osascript', '-e', script], deadline)
    except subprocess.TimeoutExpired:
        if time.monotonic() >= deadline:
            raise RuntimeError('macOS smoke test exceeded its time budget') from None
        return None  # waiting for someone to answer a permission prompt
    except subprocess.CalledProcessError as error:
        # Automation/accessibility denial is common on hosted runners. Other errors fail.
        if any(code in (error.stderr or b'') for code in (b'-1743', b'-1719', b'-25211')):
            return None
        raise
    status = result.stdout.decode().strip()
    if status == 'unavailable':
        return None
    if status not in ('visible', 'missing'):
        raise RuntimeError(f'Unexpected window probe result: {status}')
    return status == 'visible'


def observe(process, deadline):
    startup = min(deadline, time.monotonic() + 25)
    checking_windows = True
    while True:
        if process.poll() is not None:
            raise RuntimeError(f'App exited during startup: {process.returncode}')
        visible = window_visible(process.pid, deadline)
        if visible is None:
            checking_windows = False
            print('Window access unavailable; only the process was checked', flush=True)
            break
        if visible:
            break
        if time.monotonic() >= startup:
            raise RuntimeError('No CAD Lifeboat window within 25 seconds')
        time.sleep(0.5)
    until = time.monotonic() + 20
    while time.monotonic() < until:
        if time.monotonic() >= deadline:
            raise RuntimeError('macOS smoke test exceeded its time budget')
        if process.poll() is not None:
            raise RuntimeError(f'App exited during the 20-second check: {process.returncode}')
        if checking_windows and window_visible(process.pid, deadline) is not True:
            raise RuntimeError('CAD Lifeboat window disappeared during the 20-second check')
        time.sleep(0.5)
    if process.poll() is not None:
        raise RuntimeError('App exited at the end of the 20-second check')
    print('App stayed running for 20 seconds' +
          (' with a CAD Lifeboat window' if checking_windows else ' (process only)'), flush=True)


def main():
    images = list(Path('out').glob('*.dmg'))
    if len(images) != 1:
        raise RuntimeError('Expected exactly one DMG')
    deadline = time.monotonic() + 90
    with tempfile.TemporaryDirectory(prefix='lifeboat-smoke-') as temporary:
        root = Path(temporary)
        mount = root / 'mounted'
        mount.mkdir()
        process = None
        try:
            run(['hdiutil', 'attach', '-readonly', '-nobrowse', '-mountpoint',
                 str(mount), str(images[0].resolve())], deadline)
            apps = list(mount.glob('*.app'))
            if len(apps) != 1:
                raise RuntimeError('Expected exactly one app in the DMG')
            app = root / apps[0].name
            run(['ditto', str(apps[0]), str(app)], deadline)
            with (app / 'Contents/Info.plist').open('rb') as info:
                binary = plistlib.load(info)['CFBundleExecutable']
            executable = app / 'Contents/MacOS' / binary
            if executable.parent != app / 'Contents/MacOS':
                raise RuntimeError('Invalid bundle executable')
            process = subprocess.Popen([str(executable)])
            observe(process, deadline)
        finally:
            try:
                if process is not None and process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=5)
            finally:
                # Attempt even after attach fails: hdiutil may have mounted before timing out.
                subprocess.run(['hdiutil', 'detach', '-force', str(mount)],
                               capture_output=True, timeout=10, check=True)


if __name__ == '__main__':
    main()
