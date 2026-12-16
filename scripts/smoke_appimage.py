"""Launch the built AppImage on the X server supplied by xvfb-run."""
import os
from pathlib import Path
import signal
import subprocess
import time


def describe():
    """What was on the screen and running, for the log of a failed check."""
    for command in (
        ['sh', '-c', 'for w in $(xdotool search --name ""); do echo "window $w'
                     ' pid $(xdotool getwindowpid $w 2>&1) title $(xdotool getwindowname $w 2>&1)"; done'],
        ['ps', '-eo', 'pid,ppid,pgid,stat,etimes,comm', '--sort=-pid'],
    ):
        found = subprocess.run(command, capture_output=True, text=True, timeout=20, check=False)
        print('\n'.join((found.stdout + found.stderr).splitlines()[:40]), flush=True)


def main():
    images = list(Path('out').glob('*.AppImage'))
    if len(images) != 1:
        raise RuntimeError('Expected exactly one AppImage')
    image = images[0].resolve()
    image.chmod(image.stat().st_mode | 0o111)
    # Extraction mode exercises the shipped launcher without requiring host FUSE.
    env = dict(os.environ, APPIMAGE_EXTRACT_AND_RUN='1')
    process = subprocess.Popen([str(image)], env=env, start_new_session=True)
    try:
        def window_visible():
            windows = subprocess.run(
                ['xdotool', 'search', '--onlyvisible', '--name', '^CAD Lifeboat$'],
                capture_output=True, text=True, timeout=10, check=False,
            )
            # AppImage extraction may keep a launcher parent. Accept its children.
            for window in windows.stdout.split():
                owner = subprocess.run(
                    ['xdotool', 'getwindowpid', window], capture_output=True,
                    text=True, timeout=10, check=False,
                )
                try:
                    if os.getpgid(int(owner.stdout.strip())) == process.pid:
                        return True
                except (ValueError, ProcessLookupError):
                    pass
            return False

        deadline = time.monotonic() + 30
        while not window_visible():
            if process.poll() is not None:
                raise RuntimeError(f'AppImage exited during startup: {process.returncode}')
            if time.monotonic() >= deadline:
                raise RuntimeError('No visible CAD Lifeboat window within 30 seconds')
            time.sleep(0.5)
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            if process.poll() is not None or not window_visible():
                raise RuntimeError('AppImage or its window disappeared during the 20-second check')
            time.sleep(0.5)
        print('AppImage stayed running with a visible CAD Lifeboat window for 20 seconds')
    except RuntimeError:
        describe()
        raise
    finally:
        # Include WebKit children even when the launcher has already exited.
        try:
            os.killpg(process.pid, signal.SIGTERM)
            process.wait(timeout=5)
        except (ProcessLookupError, subprocess.TimeoutExpired):
            pass
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.wait()


if __name__ == '__main__':
    main()
