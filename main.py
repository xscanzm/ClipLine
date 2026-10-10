import ctypes
import os
import sys
from pathlib import Path

# Add project root to sys.path
root_dir = Path(__file__).resolve().parent
if str(root_dir) not in sys.path:
    sys.path.insert(0, str(root_dir))

def setup_exception_logging():
    def handle_exception(exc_type, exc_value, exc_traceback):
        if issubclass(exc_type, KeyboardInterrupt):
            sys.__excepthook__(exc_type, exc_value, exc_traceback)
            return
        import traceback
        from datetime import datetime
        log_file = root_dir / "app_error.log"
        try:
            with open(log_file, "a", encoding="utf-8") as f:
                f.write(f"\n--- Unhandled Exception at {datetime.now().isoformat()} ---\n")
                traceback.print_exception(exc_type, exc_value, exc_traceback, file=f)
        except Exception:
            pass
        sys.__excepthook__(exc_type, exc_value, exc_traceback)
    sys.excepthook = handle_exception

def main():
    setup_exception_logging()

    # 1. Windows High-DPI Awareness (Per-Monitor v2)
    try:
        ctypes.windll.shcore.SetProcessDpiAwareness(2)
    except Exception:
        try:
            ctypes.windll.user32.SetProcessDPIAware()
        except Exception:
            pass

    # 2. Single Instance Guard using Windows Named Mutex
    ERROR_ALREADY_EXISTS = 183
    mutex_name = "ClipLineWindowsAppMutex_Unique"
    mutex = ctypes.windll.kernel32.CreateMutexW(None, False, mutex_name)
    if ctypes.windll.kernel32.GetLastError() == ERROR_ALREADY_EXISTS:
        print("ClipLine is already running in background.")
        sys.exit(0)

    # 3. Initialize Qt Application
    from PyQt6.QtCore import Qt
    from PyQt6.QtWidgets import QApplication

    app = QApplication(sys.argv)
    app.setApplicationName("ClipLine")
    app.setApplicationDisplayName("ClipLine")
    app.setQuitOnLastWindowClosed(False)

    from src.app import TendederoApp
    clipline_app = TendederoApp()

    # Enter Qt Event Loop
    exit_code = app.exec()

    # Release Mutex on exit
    if mutex:
        ctypes.windll.kernel32.ReleaseMutex(mutex)
        ctypes.windll.kernel32.CloseHandle(mutex)

    sys.exit(exit_code)

if __name__ == "__main__":
    main()
