"""Exercise the requester as a separate process against a fake agent queue."""
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest

SCRIPT = Path(__file__).resolve().parents[3] / "docs/examples/request-export.py"
LINK = "https://cad.onshape.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef"


def put(temporary, path):
    """Give a finished file its name. Windows refuses that while somebody reads the old one."""
    for _ in range(200):
        try:
            return temporary.replace(path)
        except PermissionError:
            time.sleep(0.02)
    temporary.replace(path)


class RequesterProtocol(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.jobs = self.root / "queue"
        self.jobs.mkdir()
        (self.root / "agents").mkdir()
        self.agent = {"protocol": 1, "protocols": [1], "pid": os.getpid(),
                      "updated": datetime.now(timezone.utc).isoformat(),
                      "jobs_dir": str(self.jobs),
                      "features": ["export", "documents", "step", "cancel", "canceled"]}
        self.publish_agent()

    def publish_agent(self):
        (self.root / "agents/lifeboat-onshape.json").write_text(
            json.dumps(self.agent), encoding="utf-8")

    def start(self):
        process = subprocess.Popen(
            [sys.executable, str(SCRIPT), "--root", str(self.root),
             "--output", str(self.root / "output"), LINK],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.addCleanup(self.stop, process)
        return process

    @staticmethod
    def stop(process):
        if process.poll() is None:
            process.kill()
        process.communicate()

    def wait_for(self, predicate):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            result = predicate()
            if result:
                return result
            time.sleep(0.02)
        self.fail("Timed out waiting for protocol file")

    def claim(self):
        path = self.wait_for(lambda: next(
            (p for p in self.jobs.glob("*.json") if not p.name.startswith(".")), None))
        job = json.loads(path.read_text(encoding="utf-8"))
        self.assertEqual(job["id"], path.stem)
        self.assertEqual(job["protocol"], 1)
        self.assertEqual(job["documents"], [LINK])
        self.assertTrue(Path(job["output_dir"]).is_absolute())
        self.assertTrue(job["step"])
        self.assertIsNotNone(datetime.fromisoformat(job["requested"]).tzinfo)
        # The exclusive-create fallback may expose an incomplete initial claim.
        status = self.jobs / (path.stem + ".status.json")
        with status.open("x", encoding="utf-8") as target:
            target.write('{"protocol":')
        return job, status

    def status(self, job, path, state):
        value = {"protocol": 1, "id": job["id"], "agent": "lifeboat-onshape",
                 "state": state, "message": "Progress", "progress": {"done": 1, "total": 2},
                 "updated": datetime.now(timezone.utc).isoformat(),
                 "paused_until": "2030-01-01T00:00:00Z" if state == "paused" else None,
                 "saved": [], "future_field": True, "reason": "future_reason"}
        temporary = self.jobs / ".status.tmp"
        temporary.write_text(json.dumps(value), encoding="utf-8")
        put(temporary, path)

    def test_final_states_and_progress_without_queued(self):
        for state, code in [("done", 0), ("failed", 1), ("canceled", 130)]:
            with self.subTest(state=state):
                process = self.start()
                job, path = self.claim()
                time.sleep(0.3)
                self.status(job, path, "paused")
                time.sleep(0.4)
                self.status(job, path, state)
                output, error = process.communicate(timeout=10)
                self.assertEqual(process.returncode, code, error)
                self.assertIn("paused 1/2", output)
                self.assertIn(state + " 1/2", output)
                for entry in self.jobs.iterdir():
                    entry.unlink()

    @unittest.skipIf(os.name == "nt", "SIGINT delivery to a child differs on Windows")
    def test_ctrl_c_requests_cancel_and_waits_for_acknowledgment(self):
        process = self.start()
        job, path = self.claim()
        self.status(job, path, "running")
        time.sleep(0.3)
        process.send_signal(signal.SIGINT)
        self.wait_for(lambda: (self.jobs / (job["id"] + ".cancel")).exists())
        self.assertIsNone(process.poll())
        self.status(job, path, "canceled")
        output, error = process.communicate(timeout=10)
        self.assertEqual(process.returncode, 130, error)
        self.assertIn("Cancel requested", output)

    def test_slow_pace_is_requested_and_needs_the_pace_feature(self):
        def run():
            return subprocess.Popen(
                [sys.executable, str(SCRIPT), "--root", str(self.root), "--pace", "slow",
                 "--output", str(self.root / "output"), LINK],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        process = run()
        self.addCleanup(self.stop, process)
        _, error = process.communicate(timeout=10)
        self.assertEqual(process.returncode, 2, error)
        self.assertEqual(list(self.jobs.iterdir()), [])
        self.agent["features"].append("pace")
        self.publish_agent()
        process = run()
        self.addCleanup(self.stop, process)
        job, path = self.claim()
        self.assertEqual(job["pace"], "slow")
        self.status(job, path, "done")
        process.communicate(timeout=10)

    def test_limit_stop_prints_the_carry_on_time(self):
        process = self.start()
        job, path = self.claim()
        value = {"protocol": 1, "id": job["id"], "state": "failed", "reason": "limit",
                 "message": "Allowance used up.", "progress": {"done": 1, "total": 2},
                 "resume_at": "2030-01-01T00:00:00Z", "saved": []}
        temporary = self.jobs / ".status.tmp"
        temporary.write_text(json.dumps(value), encoding="utf-8")
        put(temporary, path)
        output, error = process.communicate(timeout=10)
        self.assertEqual(process.returncode, 1, error)
        self.assertIn("after 2030-01-01T00:00:00Z", output)

    def test_unsupported_agent_creates_no_job(self):
        for field, value in [("protocols", [2]), ("features", ["export"])]:
            with self.subTest(field=field):
                original = self.agent[field]
                self.agent[field] = value
                self.publish_agent()
                process = self.start()
                _, error = process.communicate(timeout=10)
                self.assertEqual(process.returncode, 2, error)
                self.assertEqual(list(self.jobs.iterdir()), [])
                self.agent[field] = original


if __name__ == "__main__":
    unittest.main()
