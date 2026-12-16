"""Linux-safe checks of the macOS launch, permissions and cleanup paths."""
import plistlib
import subprocess
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

import smoke_macos as smoke


class SmokeTests(unittest.TestCase):
    @patch('smoke_macos.time.sleep')
    @patch('smoke_macos.time.monotonic')
    @patch('smoke_macos.window_visible')
    def test_observation(self, window, clock, sleep):
        for visibility in (True, None):
            with self.subTest(visibility=visibility):
                clock.side_effect = range(100)
                window.return_value = visibility
                process = Mock(pid=123, returncode=0)
                process.poll.return_value = None
                smoke.observe(process, 90)
                self.assertGreaterEqual(process.poll.call_count, 10)
                self.assertTrue(sleep.called)

    @patch('smoke_macos.window_visible', return_value=False)
    def test_early_exit(self, window):
        process = Mock(returncode=7)
        process.poll.return_value = 7
        with self.assertRaisesRegex(RuntimeError, 'exited'):
            smoke.observe(process, 90)
        window.assert_not_called()

    @patch('smoke_macos.time.sleep')
    @patch('smoke_macos.time.monotonic', side_effect=range(100))
    @patch('smoke_macos.window_visible', side_effect=[True, False])
    def test_window_disappears(self, window, clock, sleep):
        process = Mock(pid=123)
        process.poll.return_value = None
        with self.assertRaisesRegex(RuntimeError, 'disappeared'):
            smoke.observe(process, 90)

    @patch('smoke_macos.time.sleep')
    @patch('smoke_macos.time.monotonic', side_effect=range(100))
    @patch('smoke_macos.window_visible', return_value=False)
    def test_missing_window_fails(self, window, clock, sleep):
        process = Mock(pid=123)
        process.poll.return_value = None
        with self.assertRaisesRegex(RuntimeError, 'No CAD Lifeboat window'):
            smoke.observe(process, 90)

    def test_unanswered_permission_prompt(self):
        timeout = subprocess.TimeoutExpired('osascript', 20)
        with patch.object(smoke, 'run', side_effect=timeout):
            # Time left: only the window check is given up. No time left: the test fails.
            self.assertIsNone(smoke.window_visible(1, smoke.time.monotonic() + 60))
            with self.assertRaisesRegex(RuntimeError, 'time budget'):
                smoke.window_visible(1, smoke.time.monotonic() - 1)

    @patch('smoke_macos.run')
    def test_permissions_and_probe_errors(self, run):
        run.return_value.stdout = b'unavailable\n'
        self.assertIsNone(smoke.window_visible(123, 90))
        self.assertIn('unix id is 123', run.call_args.args[0][-1])
        run.side_effect = subprocess.CalledProcessError(1, 'osascript', stderr=b'(-1743)')
        self.assertIsNone(smoke.window_visible(123, 90))
        run.side_effect = subprocess.CalledProcessError(1, 'osascript', stderr=b'syntax error')
        with self.assertRaises(subprocess.CalledProcessError):
            smoke.window_visible(123, 90)

    @patch('smoke_macos.subprocess.run')
    @patch('smoke_macos.subprocess.Popen')
    @patch('smoke_macos.observe')
    @patch('smoke_macos.run')
    @patch('smoke_macos.Path.glob')
    def test_copy_launch_and_cleanup(self, glob, run, observe, popen, cleanup):
        glob.side_effect = [[Path('out/app.dmg')], [Path('/volume/CAD Lifeboat.app')]]
        def copy(command, deadline):
            if command[0] == 'ditto':
                contents = Path(command[2]) / 'Contents'
                contents.mkdir(parents=True)
                (contents / 'Info.plist').write_bytes(plistlib.dumps({'CFBundleExecutable': 'lifeboat'}))
        run.side_effect = copy
        process = popen.return_value
        process.poll.return_value = None
        for failure in (False, True):
            glob.side_effect = [[Path('out/app.dmg')], [Path('/volume/CAD Lifeboat.app')]]
            observe.side_effect = RuntimeError('startup failed') if failure else None
            if failure:
                with self.assertRaisesRegex(RuntimeError, 'startup failed'):
                    smoke.main()
            else:
                smoke.main()
            self.assertIn('/Contents/MacOS/lifeboat', Path(popen.call_args.args[0][0]).as_posix())
            self.assertEqual(cleanup.call_args.args[0][:3], ['hdiutil', 'detach', '-force'])
            process.terminate.assert_called()

    @patch('smoke_macos.subprocess.run')
    @patch('smoke_macos.run', side_effect=RuntimeError('attach failed'))
    @patch('smoke_macos.Path.glob', return_value=[Path('out/app.dmg')])
    def test_attach_failure_still_detaches(self, glob, run, cleanup):
        with self.assertRaisesRegex(RuntimeError, 'attach failed'):
            smoke.main()
        self.assertEqual(cleanup.call_args.args[0][:3], ['hdiutil', 'detach', '-force'])


if __name__ == '__main__':
    unittest.main()
