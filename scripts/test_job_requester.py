"""Exercise the documented requester with a file-backed fake agent."""
import argparse
import contextlib
from datetime import datetime, timezone
import importlib.util
import io
import json
from pathlib import Path
import re
import signal
import tempfile
import time
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "request_export", ROOT / "docs/examples/request-export.py")
requester = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(requester)
EXAMPLES = [json.loads(block) for block in re.findall(
    r"```json\n(.*?)```", (ROOT / "docs/job-protocol.md").read_text(encoding="utf-8"), re.S)]


def put(temporary, path):
    """Give a finished file its name. Windows refuses that while somebody reads the old one."""
    for _ in range(200):
        try:
            return temporary.replace(path)
        except PermissionError:
            time.sleep(0.02)
    temporary.replace(path)


class RequesterTests(unittest.TestCase):
    def setup_agent(self, root):
        agent, _, _ = EXAMPLES
        agent = dict(agent, updated=datetime.now(timezone.utc).isoformat(),
                     jobs_dir=str(root / "queue with spaces"))
        jobs = Path(agent["jobs_dir"])
        jobs.mkdir()
        (root / "agents").mkdir()
        (root / "agents/lifeboat-onshape.json").write_text(json.dumps(agent), encoding="utf-8")
        return jobs

    def test_fake_agent_terminal_states_options_and_cancel_acknowledgment(self):
        for state, code in requester.FINAL.items():
            for slow in (False, True):
                with self.subTest(state=state, slow=slow), tempfile.TemporaryDirectory() as directory:
                    root = Path(directory)
                    jobs = self.setup_agent(root)
                    args = argparse.Namespace(root=root, output=root / "export with spaces",
                                              documents=EXAMPLES[1]["documents"],
                                              no_step=slow, pace="slow" if slow else "normal")
                    handlers = {}
                    seen = []
                    def install(sig, handler):
                        old = handlers.get(sig)
                        handlers[sig] = handler
                        return old
                    def agent_tick(_):
                        files = list(jobs.glob("*.json"))
                        job_files = [p for p in files if not p.name.endswith(".status.json")]
                        self.assertEqual(len(job_files), 1)
                        job_path = job_files[0]
                        job = json.loads(job_path.read_text(encoding="utf-8"))
                        self.assertEqual(job["id"], job_path.stem)
                        self.assertEqual(job["output_dir"], str(args.output.resolve()))
                        self.assertEqual(job["documents"], args.documents)
                        self.assertEqual(job["step"], not slow)
                        self.assertEqual(job.get("pace", "normal"), args.pace)
                        self.assertFalse(list(jobs.glob(".*.tmp")))
                        status_path = jobs / (job["id"] + ".status.json")
                        if not seen:
                            # A fallback exclusive claim can be incomplete.
                            status_path.write_text("{")
                        else:
                            status = dict(EXAMPLES[2], id=job["id"], state=state,
                                          reason="future_reason", future_field=True)
                            if state == "canceled":
                                handlers[signal.SIGINT](signal.SIGINT, None)
                                self.assertTrue((jobs / (job["id"] + ".cancel")).exists())
                            temp = jobs / ".status.tmp"
                            temp.write_text(json.dumps(status), encoding="utf-8")
                            put(temp, status_path)
                        seen.append(job)
                        self.assertLessEqual(len(seen), 2, "requester failed to observe final status")
                    with patch.object(requester.signal, "signal", side_effect=install), \
                            patch.object(requester.time, "sleep", side_effect=agent_tick), \
                            contextlib.redirect_stdout(io.StringIO()):
                        self.assertEqual(requester.request(args), code)
                    self.assertEqual(len(seen), 2)
                    self.assertIsNone(handlers[signal.SIGINT])

    def test_discovery_feature_and_liveness_rules(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            jobs = self.setup_agent(root)
            path = root / "agents/lifeboat-onshape.json"
            agent = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(requester.find_agent(root, True, True), jobs)
            for changes in ({"protocols": [2]}, {"features": ["export"]},
                            {"jobs_dir": "relative path"},
                            {"updated": "2000-01-01T00:00:00Z", "pid": 0}):
                path.write_text(json.dumps(dict(agent, **changes)), encoding="utf-8")
                with self.assertRaises(ValueError):
                    requester.find_agent(root, True, True)
            path.write_text(json.dumps(dict(agent, updated="2000-01-01T00:00:00Z")))
            if requester.os.name != "nt":
                with patch.object(requester.os, "kill", side_effect=ProcessLookupError):
                    with self.assertRaisesRegex(ValueError, "no longer running"):
                        requester.find_agent(root, True)
                with patch.object(requester.os, "kill", side_effect=PermissionError):
                    self.assertEqual(requester.find_agent(root, True), jobs)


if __name__ == "__main__":
    unittest.main()
