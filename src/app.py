import ctypes
import os
import subprocess
import sys
from ctypes import wintypes
from pathlib import Path
from PyQt6.QtCore import QAbstractNativeEventFilter, QObject, Qt, QTimer
from PyQt6.QtGui import QAction, QCursor, QIcon
from PyQt6.QtWidgets import QApplication, QMessageBox, QMenu, QSystemTrayIcon, QStyle
import win32con
import win32gui

from .config import config, get_inbox_dir, get_resource_path
from .line import Line
from .line_panel import LinePanel
from .screenshot_watcher import ScreenshotWatcher
from .sound_player import sound_player

HOTKEY_ID = 1001

class MSG(ctypes.Structure):
    _fields_ = [
        ("hwnd", wintypes.HWND),
        ("message", wintypes.UINT),
        ("wParam", wintypes.WPARAM),
        ("lParam", wintypes.LPARAM),
        ("time", wintypes.DWORD),
        ("pt", wintypes.POINT),
    ]

class GlobalHotkeyFilter(QAbstractNativeEventFilter):
    def __init__(self, callback):
        super().__init__()
        self.callback = callback

    def nativeEventFilter(self, eventType, message):
        try:
            if eventType == b"windows_generic_MSG":
                msg = MSG.from_address(int(message))
                if msg.message == 0x0312:  # WM_HOTKEY
                    if msg.wParam == HOTKEY_ID:
                        self.callback()
                        return True, 0
        except Exception:
            pass
        return False, 0

class TendederoApp(QObject):
    def __init__(self):
        super().__init__()
        self.line = Line()
        self.panel = LinePanel(self.line)
        self.watcher = ScreenshotWatcher()

        # Connect watcher to line
        self.watcher.new_screenshot.connect(self._on_new_screenshot)
        self.watcher.new_text.connect(self._on_new_text)

        # Set up System Tray
        self._setup_tray()

        # Set up Global Hotkey (Ctrl + Alt + T)
        self._setup_hotkey()

        # Photos restored from last session show themselves for a moment
        if self.line.live_count > 0:
            QTimer.singleShot(600, lambda: self.panel.reveal(peek_seconds=2.5))

    def _setup_hotkey(self):
        self.hotkey_filter = GlobalHotkeyFilter(self.panel.toggle)
        QApplication.instance().installNativeEventFilter(self.hotkey_filter)

        # Register Ctrl + Alt + T (VK_T = 0x54)
        try:
            ctypes.windll.user32.RegisterHotKey(
                None,
                HOTKEY_ID,
                win32con.MOD_CONTROL | win32con.MOD_ALT,
                0x54
            )
        except Exception as e:
            print(f"[App] Error registering global hotkey: {e}")

    def _setup_tray(self):
        icon_path = get_resource_path("icon.ico")
        if not icon_path.exists():
            icon_path = get_resource_path("icon.png")

        self.tray = QSystemTrayIcon(self)
        if icon_path.exists():
            self.tray.setIcon(QIcon(str(icon_path)))
        else:
            style = QApplication.style()
            if style:
                self.tray.setIcon(style.standardIcon(QStyle.StandardPixmap.SP_ComputerIcon))

        self.tray.setToolTip("ClipLine · 桌贴")

        self._tray_menu = QMenu()
        self._build_tray_menu()
        self._tray_menu.aboutToShow.connect(self._sync_tray_menu)
        self.tray.setContextMenu(self._tray_menu)
        self.tray.activated.connect(self._on_tray_activated)
        self.tray.show()

    def _build_tray_menu(self):
        self._tray_menu.clear()
        is_zh = config.get("language") == "zh"

        # 0. App Title Header
        act_title = self._tray_menu.addAction("📌 ClipLine (桌贴)")
        act_title.setEnabled(False)

        self._tray_menu.addSeparator()

        # 1. Toggle Show / Hide line
        self.act_toggle = self._tray_menu.addAction(
            ("隐藏桌贴" if self.panel.is_revealed else "显示桌贴") if is_zh else ("Hide line" if self.panel.is_revealed else "Show line")
        )
        self.act_toggle.setShortcut("Ctrl+Alt+T")
        self.act_toggle.triggered.connect(self.panel.toggle)

        # 2. Clear all
        self.act_clear = self._tray_menu.addAction("取下所有卡片" if is_zh else "Take everything down")
        self.act_clear.setEnabled(self.line.live_count > 0)
        self.act_clear.triggered.connect(self.line.clear)

        self._tray_menu.addSeparator()

        # 3. Launch at login (开机自动启动)
        self.act_startup = self._tray_menu.addAction("开机自动启动" if is_zh else "Open at login")
        self.act_startup.setCheckable(True)
        self.act_startup.setChecked(config.launch_at_login)
        self.act_startup.triggered.connect(lambda chk: config.set_launch_at_login(chk))

        # 4. Handle screenshots mode
        act_inbox = self._tray_menu.addAction("接管系统截图 (保存并跳过桌面)" if is_zh else "Handle screenshots")
        act_inbox.setCheckable(True)
        act_inbox.setChecked(config.inbox_mode)
        act_inbox.triggered.connect(lambda chk: config.set("inbox_mode", chk))

        # 5. Clipboard monitoring
        act_clip = self._tray_menu.addAction("自动收录剪贴板 (截图与文本)" if is_zh else "Watch clipboard")
        act_clip.setCheckable(True)
        act_clip.setChecked(config.watch_clipboard)
        act_clip.triggered.connect(lambda chk: config.set("watch_clipboard", chk))

        # 6. Sounds toggle
        act_sound = self._tray_menu.addAction("音效提示" if is_zh else "Sounds")
        act_sound.setCheckable(True)
        act_sound.setChecked(config.sound_on)
        act_sound.triggered.connect(lambda chk: config.set("sound_on", chk))

        # 7. Open screenshots folder
        act_open_dir = self._tray_menu.addAction("打开截图收纳箱..." if is_zh else "Open screenshots folder...")
        act_open_dir.triggered.connect(self._open_screenshots_folder)

        self._tray_menu.addSeparator()

        # 8. Author Info (周一 微信&小红书：xscanzm)
        act_author = self._tray_menu.addAction("👨‍💻 作者：周一")
        act_author.setEnabled(False)

        act_contact = self._tray_menu.addAction("📱 微信 & 小红书: xscanzm (点击复制)")
        act_contact.triggered.connect(self._copy_author_contact)

        # 9. About
        act_about = self._tray_menu.addAction("关于 ClipLine..." if is_zh else "About ClipLine...")
        act_about.triggered.connect(self._show_about)

        self._tray_menu.addSeparator()

        # 10. Quit
        act_quit = self._tray_menu.addAction("🚪 退出 ClipLine" if is_zh else "Quit ClipLine")
        act_quit.triggered.connect(self._quit)

    def _sync_tray_menu(self):
        is_zh = config.get("language") == "zh"
        if hasattr(self, "act_toggle"):
            self.act_toggle.setText(
                ("隐藏桌贴" if self.panel.is_revealed else "显示桌贴") if is_zh else ("Hide line" if self.panel.is_revealed else "Show line")
            )
        if hasattr(self, "act_startup"):
            self.act_startup.setChecked(config.launch_at_login)
        if hasattr(self, "act_clear"):
            self.act_clear.setEnabled(self.line.live_count > 0)

    def _on_tray_activated(self, reason):
        if reason in (QSystemTrayIcon.ActivationReason.Trigger, QSystemTrayIcon.ActivationReason.DoubleClick):
            self.panel.toggle()
        elif reason == QSystemTrayIcon.ActivationReason.Context:
            self._sync_tray_menu()

    def _copy_author_contact(self):
        QApplication.clipboard().setText("xscanzm")
        self.tray.showMessage(
            "已复制作者联系方式",
            "已将微信号/小红书号 [xscanzm] 复制到剪贴板！",
            QSystemTrayIcon.MessageIcon.Information,
            2500
        )

    def _open_screenshots_folder(self):
        inbox = get_inbox_dir()
        try:
            os.startfile(str(inbox))
        except Exception as e:
            print(f"[App] Error opening inbox folder: {e}")

    def _show_about(self):
        is_zh = config.get("language") == "zh"
        if is_zh:
            text = (
                "<b>ClipLine for Windows (桌贴)</b> (v1.1.0)<br><br>"
                "<b>开发者 / 作者</b>：周一<br>"
                "<b>微信 & 小红书</b>：xscanzm<br><br>"
                "原项目灵感: <a href='https://github.com/alejandrobujan/tendedero'>alejandrobujan/tendedero</a><br><br>"
                "• 拍下的每张截图与复制的文本，都会挂在屏幕顶部的一根细绳上。<br>"
                "• 指针停在屏幕顶部，绳子优雅滑下；移开指针，绳子收起。<br>"
                "• <b>便签卡片</b>：集中收纳最近 10～20 条文本，卡片内滚轮滑动，单点选中即复制。<br>"
                "• 快捷键 <b>Ctrl+Alt+T</b> 随开随收。"
            )
        else:
            text = (
                "<b>ClipLine for Windows</b> (v1.1.0)<br><br>"
                "<b>Developer</b>: 周一<br>"
                "<b>WeChat & RED</b>: xscanzm<br><br>"
                "Original project: <a href='https://github.com/alejandrobujan/tendedero'>alejandrobujan/tendedero</a><br><br>"
                "• Every screenshot you take and text you copy hangs on a line at the top of your screen.<br>"
                "• Rest the pointer at the top edge to bring it down; move away to tuck it up.<br>"
                "• <b>Sticky Notes</b>: Holds up to 20 text snippets across 2 cards, internal scroll, click to copy.<br>"
                "• Shortcut: <b>Ctrl+Alt+T</b> to toggle."
            )
        QMessageBox.about(None, "关于 ClipLine" if is_zh else "About ClipLine", text)

    def _on_new_screenshot(self, path: Path):
        self.panel.place_on_screen()
        self.line.hang(path)
        self.panel.reveal(peek_seconds=3.5)

    def _on_new_text(self, text: str):
        # Silently hang copied text onto the clothesline (ready for hover reveal)
        self.line.hang_text(text, quietly=True)

    def _quit(self):
        try:
            ctypes.windll.user32.UnregisterHotKey(None, HOTKEY_ID)
        except Exception:
            pass
        self.panel.close()
        self.tray.hide()
        QApplication.quit()
        os._exit(0)
