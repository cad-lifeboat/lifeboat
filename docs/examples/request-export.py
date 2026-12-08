#!/usr/bin/env python3
"""Request an Onshape export. Requires Python 3.9+, standard library only."""
import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import signal
import sys
import time
import uuid


FINAL = {"done": 0, "failed": 1, "canceled": 130}


def read_json(path):
    with path.open(encoding="utf-8") as source:
        return json.load(source)


def find_agent(root, step, slow=False):
    # Discover the advertised queue and require the features this request uses.
    agent = read_json(root / "agents" / "lifeboat-onshape.json")
    protocols = agent.get("protocols", [agent.get("protocol")])
    required = {"export", "documents", "cancel", "canceled"}
    if step:
        required.add("step")
    if slow:
        required.add("pace")
    if 1 not in protocols or not required.issubset(agent.get("features", [])):
        raise ValueError("Agent does not support protocol 1 and the required features.")
    updated = datetime.fromisoformat(agent["updated"].replace("Z", "+00:00"))
    if (datetime.now(timezone.utc) - updated).total_seconds() >= 60:
        # A stale heartbeat is usable only if its process still exists.
        pid = agent["pid"]
        if type(pid) is not int or pid <= 0:
            raise ValueError("Agent has an invalid process id.")
        try:
            if os.name == "nt":
                # Windows os.kill(pid, 0) can terminate a process. Query instead.
                import ctypes
                from ctypes import wintypes
                kernel = ctypes.WinDLL("kernel32", use_last_error=True)
                kernel.OpenProcess.restype = wintypes.HANDLE
                kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
                kernel.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
                kernel.CloseHandle.argtypes = [wintypes.HANDLE]
                handle = kernel.OpenProcess(0x1000, False, pid)
                if not handle:
                    raise ValueError("Cannot confirm that the stale agent is running.")
                try:
                    code = wintypes.DWORD()
                    if not kernel.GetExitCodeProcess(handle, ctypes.byref(code)) or code.value != 259:
                        raise ValueError("Agent is no longer running.")
                finally:
                    kernel.CloseHandle(handle)
            else:
                os.kill(pid, 0)
        except PermissionError:
            pass  # The process exists, but belongs to another user.
        except ProcessLookupError:
            raise ValueError("Agent is no longer running.") from None
    jobs = Path(agent["jobs_dir"])
    if not jobs.is_absolute():
        raise ValueError("Agent queue path must be absolute.")
    return jobs


def request(args):
    jobs = find_agent(args.root, not args.no_step, args.pace == "slow")
    job_id = str(uuid.uuid4())
    job = {"protocol": 1, "id": job_id,
           "requested": datetime.now(timezone.utc).isoformat(),
           "requester": "Example requester", "action": "export",
           "output_dir": str(args.output.resolve()), "documents": args.documents,
           "step": not args.no_step}
    if args.pace == "slow":
        job["pace"] = "slow"
    temporary = jobs / ("." + job_id + ".tmp")
    # Publish complete UTF-8 JSON with a same-folder rename. Never reuse an id.
    try:
        with temporary.open("x", encoding="utf-8") as target:
            json.dump(job, target, ensure_ascii=False)
        temporary.rename(jobs / (job_id + ".json"))
    finally:
        temporary.unlink(missing_ok=True)

    def cancel(signum, frame):
        # Keep following status after Ctrl-C: cancellation is asynchronous.
        (jobs / (job_id + ".cancel")).touch()
        print("Cancel requested; waiting for final status.", flush=True)

    previous = signal.signal(signal.SIGINT, cancel)
    print("Submitted " + job_id, flush=True)
    last = None
    try:
        while True:
            try:
                status = read_json(jobs / (job_id + ".status.json"))
            except (FileNotFoundError, json.JSONDecodeError):
                # Exclusive-create claims may briefly contain incomplete JSON.
                time.sleep(0.2)
                continue
            if status.get("protocol") != 1 or status.get("id") != job_id:
                raise ValueError("Status protocol or job id does not match.")
            # queued may never be visible. Ignore additive fields and reason codes.
            progress = status.get("progress") or {}
            display = (status.get("state"), progress.get("done"),
                       progress.get("total"), status.get("message", ""),
                       status.get("paused_until"))
            if display != last:
                print("{} {}/{}: {}{}".format(
                    display[0], display[1], display[2], display[3],
                    " (until {})".format(display[4]) if display[4] else ""), flush=True)
                last = display
            if status.get("state") in FINAL:
                if status.get("reason") == "limit" and status.get("resume_at"):
                    print("Onshape's allowance ran out. Run again after {}.".format(
                        status["resume_at"]), flush=True)
                return FINAL[status["state"]]
            time.sleep(0.2)
    finally:
        signal.signal(signal.SIGINT, previous)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path.home() / ".cad-export")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--no-step", action="store_true")
    parser.add_argument("--pace", choices=["normal", "slow"], default="normal",
                        help="slow waits longer between requests to Onshape")
    parser.add_argument("documents", nargs="+")
    args = parser.parse_args()
    if len(args.documents) > 500:
        parser.error("At most 500 document links are allowed.")
    try:
        return request(args)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(str(error), file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
