import ctypes
import datetime
import hashlib
import os
import time
from pathlib import Path
from typing import Optional, Set
from PIL import Image, ImageGrab
from PyQt6.QtCore import QFileSystemWatcher, QObject, QTimer, pyqtSignal
from PyQt6.QtWidgets import QApplication

from .config import config, get_default_pictures_screenshots, get_inbox_dir

IMAGE_EXTENSIONS = {".png", ".jpg", ".jpeg", ".bmp", ".webp", ".gif", ".tiff"}

class ScreenshotWatcher(QObject):
    new_screenshot = pyqtSignal(Path)
    new_text = pyqtSignal(str)

    def __init__(self):
        super().__init__()
        self.launch_time = time.time()
        self.known_files: Set[str] = set()
        self.last_clipboard_hash: Optional[str] = None
        self._last_seq_num: int = 0

        try:
            self._last_seq_num = ctypes.windll.user32.GetClipboardSequenceNumber()
        except Exception:
            self._last_seq_num = 0

        # 1. Directory change watcher
        self._fs_watcher = QFileSystemWatcher(self)
        self._fs_watcher.directoryChanged.connect(self._on_dir_changed)

        # 2. Fast clipboard sequence polling timer (every 180ms)
        # GetClipboardSequenceNumber is a 1-microsecond Win32 call (0% CPU)
        # It guarantees every screenshot (Win+Shift+S, WeChat, QQ, PrintScreen, Snipaste)
        # is detected instantly even if the app is in background/hidden!
        self._clip_timer = QTimer(self)
        self._clip_timer.setInterval(180)
        self._clip_timer.timeout.connect(self._check_clipboard_sequence)

        # 3. Directory polling fallback (every 1.5s)
        self._dir_poll_timer = QTimer(self)
        self._dir_poll_timer.setInterval(1500)
        self._dir_poll_timer.timeout.connect(self._scan_folders)

        # 4. Qt clipboard dataChanged event
        clipboard = QApplication.clipboard()
        clipboard.dataChanged.connect(self._on_clipboard_changed)

        self.start()

    def start(self):
        self._setup_watched_directories()
        self._initial_scan()
        self._dir_poll_timer.start()
        self._clip_timer.start()

    def _setup_watched_directories(self):
        inbox = get_inbox_dir()
        if inbox.exists():
            self._fs_watcher.addPath(str(inbox))

        pics = get_default_pictures_screenshots()
        if pics.exists():
            self._fs_watcher.addPath(str(pics))

        if config.watch_desktop:
            desktop = Path.home() / "Desktop"
            if desktop.exists():
                self._fs_watcher.addPath(str(desktop))

    def _initial_scan(self):
        """Indexes files present at launch so they are not treated as new captures"""
        dirs_to_check = [get_inbox_dir(), get_default_pictures_screenshots()]
        if config.watch_desktop:
            dirs_to_check.append(Path.home() / "Desktop")

        for d in dirs_to_check:
            if d.exists():
                for p in d.iterdir():
                    if p.is_file() and p.suffix.lower() in IMAGE_EXTENSIONS:
                        self.known_files.add(str(p.resolve()))

    def _on_dir_changed(self, path: str):
        self._scan_folder(Path(path))

    def _scan_folders(self):
        dirs_to_check = [get_inbox_dir(), get_default_pictures_screenshots()]
        if config.watch_desktop:
            dirs_to_check.append(Path.home() / "Desktop")

        for d in dirs_to_check:
            if d.exists():
                self._scan_folder(d)

    def _scan_folder(self, folder: Path):
        try:
            for p in folder.iterdir():
                if p.is_file() and p.suffix.lower() in IMAGE_EXTENSIONS:
                    resolved = str(p.resolve())
                    if resolved not in self.known_files:
                        self.known_files.add(resolved)
                        try:
                            mtime = p.stat().st_mtime
                            if mtime >= (self.launch_time - 5.0):
                                self.new_screenshot.emit(p)
                        except Exception:
                            pass
        except Exception:
            pass

    def _check_clipboard_sequence(self):
        if not config.watch_clipboard:
            return
        try:
            curr_seq = ctypes.windll.user32.GetClipboardSequenceNumber()
            if curr_seq != self._last_seq_num:
                self._last_seq_num = curr_seq
                self._on_clipboard_changed()
        except Exception:
            pass

    def _on_clipboard_changed(self):
        if not config.watch_clipboard:
            return

        # Ignore if this change was triggered by our own copy action
        if getattr(QApplication.instance(), "_is_self_copy", False):
            return

        try:
            # First try PIL ImageGrab which handles Windows DIB/Bitmap/PNG natively
            clip = ImageGrab.grabclipboard()
        except Exception:
            clip = None

        # Case A: An image bitmap in clipboard (Win+Shift+S, WeChat, QQ, Snipaste, PrtScn)
        if isinstance(clip, Image.Image):
            if clip.width < 10 or clip.height < 10:
                return

            # Compute hash to avoid duplicate captures
            try:
                sample = clip.tobytes()[:32768]
                img_hash = f"{clip.size}_{hashlib.md5(sample).hexdigest()}"
            except Exception:
                img_hash = f"{clip.size}_{time.time()}"

            if img_hash == self.last_clipboard_hash:
                return
            self.last_clipboard_hash = img_hash

            # Save to Tendedero inbox folder
            inbox = get_inbox_dir()
            now_str = datetime.datetime.now().strftime("%Y-%m-%d_%H%M%S")
            target_path = inbox / f"Screenshot_{now_str}.png"

            counter = 1
            while target_path.exists():
                target_path = inbox / f"Screenshot_{now_str}_{counter}.png"
                counter += 1

            try:
                clip.save(str(target_path), "PNG")
                self.known_files.add(str(target_path.resolve()))
                self.new_screenshot.emit(target_path)
            except Exception as e:
                print(f"[ScreenshotWatcher] Error saving clipboard image: {e}")
            return

        # Case B: Copied image files in clipboard
        if isinstance(clip, list):
            for file_str in clip:
                try:
                    fp = Path(file_str)
                    if fp.is_file() and fp.suffix.lower() in IMAGE_EXTENSIONS:
                        resolved = str(fp.resolve())
                        if resolved not in self.known_files:
                            self.known_files.add(resolved)
                            self.new_screenshot.emit(fp)
                except Exception:
                    pass
            return

        # Case C: Fallback to Qt clipboard QImage
        try:
            cb = QApplication.clipboard()
            qimg = cb.image()
            if not qimg.isNull() and qimg.width() >= 10 and qimg.height() >= 10:
                img_hash = f"{qimg.width()}x{qimg.height()}_{qimg.sizeInBytes()}"
                if img_hash == self.last_clipboard_hash:
                    return
                self.last_clipboard_hash = img_hash

                inbox = get_inbox_dir()
                now_str = datetime.datetime.now().strftime("%Y-%m-%d_%H%M%S")
                target_path = inbox / f"Screenshot_{now_str}.png"
                counter = 1
                while target_path.exists():
                    target_path = inbox / f"Screenshot_{now_str}_{counter}.png"
                    counter += 1

                if qimg.save(str(target_path), "PNG"):
                    self.known_files.add(str(target_path.resolve()))
                    self.new_screenshot.emit(target_path)
                    return
        except Exception:
            pass

        # Case D: Text in clipboard (Sticky Notes)
        try:
            cb = QApplication.clipboard()
            mime = cb.mimeData()
            if mime.hasText():
                text = cb.text()
                if text and len(text.strip()) > 0:
                    text_hash = f"text_{hashlib.md5(text.encode('utf-8')).hexdigest()}"
                    if text_hash == self.last_clipboard_hash:
                        return
                    self.last_clipboard_hash = text_hash
                    self.new_text.emit(text)
        except Exception as e:
            print(f"[ScreenshotWatcher] Error reading clipboard text: {e}")
