# Asset Bridge - Substance 3D Painter Live Connector (Startup Python Plugin)
import json
import os
import shutil
import time
import traceback

INBOX = os.path.join(os.path.expanduser("~"), ".asset_bridge", "inbox", "substance_painter")
STATUS_FILE = os.path.join(os.path.expanduser("~"), ".asset_bridge", "status", "substance_painter.json")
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
    files = sorted(f for f in os.listdir(INBOX) if f.endswith("_substance_painter.py"))
    if not files:
        return 0
    count = 0
    for name in files:
        path = os.path.join(INBOX, name)
        try:
            with open(path, "r", encoding="utf-8") as f:
                exec(compile(f.read(), path, "exec"), {"__name__": "__main__"})
            os.remove(path)
            _write_status(last_asset=name.replace("_substance_painter.py", ""), inc=1)
            count += 1
        except Exception as exc:
            failed_dir = os.path.join(INBOX, "_failed")
            os.makedirs(failed_dir, exist_ok=True)
            shutil.move(path, os.path.join(failed_dir, name))
            _write_status(err=str(exc))
            traceback.print_exc()
    return count


def start_plugin():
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
    print("Asset Bridge: Substance 3D Painter live inbox watcher started.")


def close_plugin():
    global _TIMER
    if _TIMER is not None:
        _TIMER.stop()
        _TIMER = None
