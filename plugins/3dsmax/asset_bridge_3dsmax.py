# Asset Bridge - 3ds Max Live Connector (QTimer Inbox Watcher + Status)
import json
import os
import shutil
import time
import traceback

INBOX = os.path.join(os.path.expanduser("~"), ".asset_bridge", "inbox", "3dsmax")
STATUS_FILE = os.path.join(os.path.expanduser("~"), ".asset_bridge", "status", "3dsmax.json")
_TIMER = None


def _write_status(last_asset=None, err=None, inc=0):
    try:
        os.makedirs(os.path.dirname(STATUS_FILE), exist_ok=True)
        prev_total = 0
        if os.path.isfile(STATUS_FILE):
            with open(STATUS_FILE, "r", encoding="utf-8") as rf:
                prev_total = int(json.load(rf).get("imported_total", 0))
        st = {
            "last_sync": time.strftime("%Y-%m-%dT%H:%M:%S"),
            "last_asset": last_asset,
            "last_error": err,
            "imported_total": prev_total + inc,
        }
        with open(STATUS_FILE, "w", encoding="utf-8") as wf:
            json.dump(st, wf, indent=2)
    except Exception:
        pass


def sync_now():
    if not os.path.isdir(INBOX):
        return 0
    files = sorted(f for f in os.listdir(INBOX) if f.endswith("_3dsmax.py"))
    if not files:
        return 0
    count = 0
    for name in files:
        p = os.path.join(INBOX, name)
        try:
            with open(p, "r", encoding="utf-8") as f:
                exec(compile(f.read(), p, "exec"), {"__name__": "__main__"})
            os.remove(p)
            _write_status(last_asset=name.replace("_3dsmax.py", ""), inc=1)
            count += 1
        except Exception as exc:
            failed = os.path.join(INBOX, "_failed")
            os.makedirs(failed, exist_ok=True)
            shutil.move(p, os.path.join(failed, name))
            _write_status(err=str(exc))
            traceback.print_exc()
    return count


def start_watcher():
    global _TIMER
    try:
        from PySide6 import QtCore
    except ImportError:
        from PySide2 import QtCore
    if _TIMER is not None:
        return
    _TIMER = QtCore.QTimer()
    _TIMER.timeout.connect(sync_now)
    _TIMER.start(1000)
    print("Asset Bridge: 3ds Max live inbox watcher started.")


if __name__ == "__main__":
    start_watcher()
