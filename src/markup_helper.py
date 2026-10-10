import os
import subprocess
from pathlib import Path
from typing import Callable, Optional
from PyQt6.QtCore import QObject, QTimer

class MarkupHelper(QObject):
    def __init__(self):
        super().__init__()
        self._watchers = {}  # str(path) -> (QTimer, float mtime, Callable)

    def edit(self, path: Path, on_saved: Optional[Callable[[Path], None]] = None):
        """
        Opens the image for editing in the system editor (Paint or default image editor),
        and watches for file modifications to refresh thumbnail.
        """
        path = Path(path).resolve()
        if not path.exists():
            return

        initial_mtime = path.stat().st_mtime

        # Attempt to open with edit verb or fallback to mspaint
        opened = False
        try:
            os.startfile(str(path), "edit")
            opened = True
        except Exception:
            pass

        if not opened:
            try:
                subprocess.Popen(["mspaint.exe", str(path)])
                opened = True
            except Exception:
                try:
                    os.startfile(str(path))
                    opened = True
                except Exception as e:
                    print(f"[MarkupHelper] Failed to open image editor: {e}")

        if opened and on_saved:
            self._start_watch(path, initial_mtime, on_saved)

    def _start_watch(self, path: Path, initial_mtime: float, on_saved: Callable[[Path], None]):
        key = str(path)
        if key in self._watchers:
            old_timer, _, _ = self._watchers[key]
            old_timer.stop()

        timer = QTimer(self)
        timer.setInterval(800)  # Check every 800ms
        timer.timeout.connect(lambda: self._check_mtime(path, initial_mtime, on_saved))
        self._watchers[key] = (timer, initial_mtime, on_saved)
        timer.start()

    def _check_mtime(self, path: Path, initial_mtime: float, on_saved: Callable[[Path], None]):
        key = str(path)
        if not path.exists():
            if key in self._watchers:
                timer, _, _ = self._watchers.pop(key)
                timer.stop()
            return

        try:
            curr_mtime = path.stat().st_mtime
            if curr_mtime > initial_mtime:
                # File was saved! Update initial_mtime and fire callback
                timer, _, cb = self._watchers[key]
                self._watchers[key] = (timer, curr_mtime, cb)
                on_saved(path)
        except Exception:
            pass

markup_helper = MarkupHelper()
