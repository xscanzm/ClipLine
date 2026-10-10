import json
import os
import sys
import winreg
from pathlib import Path
from typing import Any, Dict, List

APP_NAME = "ClipLine"
REG_RUN_KEY = r"Software\Microsoft\Windows\CurrentVersion\Run"

def get_app_data_dir() -> Path:
    local_app_data = os.environ.get("LOCALAPPDATA")
    if local_app_data:
        base = Path(local_app_data)
    else:
        base = Path.home() / "AppData" / "Local"
    app_dir = base / APP_NAME
    if not app_dir.exists():
        old_dir = base / "Tendedero"
        if old_dir.exists():
            try:
                import shutil
                shutil.copytree(str(old_dir), str(app_dir))
            except Exception:
                pass
    app_dir.mkdir(parents=True, exist_ok=True)
    return app_dir

def get_inbox_dir() -> Path:
    inbox = get_app_data_dir() / "Screenshots"
    inbox.mkdir(parents=True, exist_ok=True)
    return inbox

def get_default_pictures_screenshots() -> Path:
    pictures = Path.home() / "Pictures" / "Screenshots"
    return pictures

def get_resource_path(relative_path: str = "") -> Path:
    """
    Finds the absolute path to a resource file, whether running from source
    or from a PyInstaller frozen executable (_internal or root).
    """
    candidates = []
    if getattr(sys, "frozen", False):
        if hasattr(sys, "_MEIPASS"):
            meipass = Path(sys._MEIPASS)
            candidates.append(meipass / "resources")
            candidates.append(meipass)
        exe_dir = Path(sys.executable).parent
        candidates.append(exe_dir / "_internal" / "resources")
        candidates.append(exe_dir / "_internal")
        candidates.append(exe_dir / "resources")
        candidates.append(exe_dir)
    else:
        root_dir = Path(__file__).resolve().parent.parent
        candidates.append(root_dir / "resources")
        candidates.append(root_dir)

    for c in candidates:
        target = c / relative_path if relative_path else c
        if target.exists():
            return target

    default_base = candidates[0] if candidates else Path.cwd()
    return default_base / relative_path if relative_path else default_base

class Config:
    def __init__(self):
        self.config_dir = get_app_data_dir()
        self.config_file = self.config_dir / "settings.json"
        self._data: Dict[str, Any] = {
            "sound_on": True,
            "inbox_mode": True,
            "watch_clipboard": True,
            "watch_pictures": True,
            "watch_desktop": False,
            "launch_at_login": False,
            "hotkey": "Ctrl+Alt+T",
            "language": "zh",  # "zh" or "en"
            "stored_items": [],
            "welcomed": False,
        }
        self.load()

    def load(self):
        if self.config_file.exists():
            try:
                with open(self.config_file, "r", encoding="utf-8") as f:
                    loaded = json.load(f)
                    if isinstance(loaded, dict):
                        self._data.update(loaded)
            except Exception as e:
                print(f"[Config] Error loading settings: {e}")

    def save(self):
        try:
            with open(self.config_file, "w", encoding="utf-8") as f:
                json.dump(self._data, f, indent=2, ensure_ascii=False)
        except Exception as e:
            print(f"[Config] Error saving settings: {e}")

    def get(self, key: str, default: Any = None) -> Any:
        return self._data.get(key, default)

    def set(self, key: str, value: Any):
        self._data[key] = value
        self.save()

    @property
    def sound_on(self) -> bool:
        return bool(self._data.get("sound_on", True))

    @sound_on.setter
    def sound_on(self, value: bool):
        self.set("sound_on", bool(value))

    @property
    def inbox_mode(self) -> bool:
        return bool(self._data.get("inbox_mode", True))

    @inbox_mode.setter
    def inbox_mode(self, value: bool):
        self.set("inbox_mode", bool(value))

    @property
    def watch_clipboard(self) -> bool:
        return bool(self._data.get("watch_clipboard", True))

    @watch_clipboard.setter
    def watch_clipboard(self, value: bool):
        self.set("watch_clipboard", bool(value))

    @property
    def watch_pictures(self) -> bool:
        return bool(self._data.get("watch_pictures", True))

    @watch_pictures.setter
    def watch_pictures(self, value: bool):
        self.set("watch_pictures", bool(value))

    @property
    def watch_desktop(self) -> bool:
        return bool(self._data.get("watch_desktop", False))

    @watch_desktop.setter
    def watch_desktop(self, value: bool):
        self.set("watch_desktop", bool(value))

    @property
    def stored_items(self) -> List[str]:
        return list(self._data.get("stored_items", []))

    @stored_items.setter
    def stored_items(self, value: List[str]):
        self.set("stored_items", list(value))

    @property
    def launch_at_login(self) -> bool:
        return self._is_launch_at_login_registered()

    def set_launch_at_login(self, enable: bool):
        try:
            key = winreg.OpenKey(
                winreg.HKEY_CURRENT_USER,
                REG_RUN_KEY,
                0,
                winreg.KEY_SET_VALUE | winreg.KEY_QUERY_VALUE
            )
            if enable:
                if getattr(sys, "frozen", False):
                    exe_path = f'"{sys.executable}"'
                else:
                    main_py = Path(__file__).resolve().parent.parent / "main.py"
                    exe_path = f'"{sys.executable}" "{main_py}"'
                winreg.SetValueEx(key, APP_NAME, 0, winreg.REG_SZ, exe_path)
                self.set("launch_at_login", True)
            else:
                try:
                    winreg.DeleteValue(key, APP_NAME)
                except FileNotFoundError:
                    pass
                self.set("launch_at_login", False)
            winreg.CloseKey(key)
        except Exception as e:
            print(f"[Config] Error updating startup registry: {e}")

    def _is_launch_at_login_registered(self) -> bool:
        try:
            key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, REG_RUN_KEY, 0, winreg.KEY_READ)
            val, _ = winreg.QueryValueEx(key, APP_NAME)
            winreg.CloseKey(key)
            return bool(val)
        except FileNotFoundError:
            return False
        except Exception:
            return False

config = Config()
