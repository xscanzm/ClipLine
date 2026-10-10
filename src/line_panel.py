import ctypes
import math
import time
from ctypes import wintypes
from typing import Optional
from PyQt6.QtCore import (
    QEasingCurve, QPoint, QPointF, QRect, QRectF, QSize, Qt,
    QTimer, QVariantAnimation, pyqtSignal
)
from PyQt6.QtGui import QCursor, QGuiApplication, QScreen
from PyQt6.QtWidgets import QWidget
import win32con
import win32gui

from .card_item import CardItem
from .config import config
from .line import Line
from .rope_canvas import PANEL_HEIGHT, RopeCanvas

class MSG(ctypes.Structure):
    _fields_ = [
        ("hwnd", wintypes.HWND),
        ("message", wintypes.UINT),
        ("wParam", wintypes.WPARAM),
        ("lParam", wintypes.LPARAM),
        ("time", wintypes.DWORD),
        ("pt", wintypes.POINT),
    ]

class LinePanel(QWidget):
    def __init__(self, line: Line):
        super().__init__()
        self.line = line
        self.canvas = RopeCanvas(line, self)

        # Window Flags
        self.setWindowFlags(
            Qt.WindowType.FramelessWindowHint
            | Qt.WindowType.WindowStaysOnTopHint
            | Qt.WindowType.Tool
        )
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground, True)
        self.setAttribute(Qt.WidgetAttribute.WA_ShowWithoutActivating, True)

        # State tracking
        self.is_present = False
        self.is_revealed = False
        self.pinned = False
        self.peek_until: float = 0.0
        self.hot_zone_since: Optional[float] = None
        self.away_since: Optional[float] = None
        self.current_screen: Optional[QScreen] = None
        self.offset_y: float = -PANEL_HEIGHT

        # Slide animation
        self._slide_anim = QVariantAnimation(self)
        self._slide_anim.setDuration(240)
        self._slide_anim.setEasingCurve(QEasingCurve.Type.OutCubic)
        self._slide_anim.valueChanged.connect(self._on_slide_step)

        # 30Hz Mouse Tracking Timer
        self._mouse_timer = QTimer(self)
        self._mouse_timer.setInterval(33)
        self._mouse_timer.timeout.connect(self._on_mouse_tick)
        self._mouse_timer.start()

        self.place_on_screen()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.canvas.setGeometry(0, 0, self.width(), self.height())

    def showEvent(self, event):
        super().showEvent(event)
        self._apply_win32_styles()

    def _apply_win32_styles(self):
        try:
            hwnd = int(self.winId())
            ex_style = win32gui.GetWindowLong(hwnd, win32con.GWL_EXSTYLE)
            win32gui.SetWindowLong(
                hwnd,
                win32con.GWL_EXSTYLE,
                ex_style | win32con.WS_EX_NOACTIVATE | win32con.WS_EX_TOOLWINDOW
            )
        except Exception as e:
            print(f"[LinePanel] Error setting win32 ex_style: {e}")

    def nativeEvent(self, eventType, message):
        try:
            if eventType == b"windows_generic_MSG":
                msg = MSG.from_address(int(message))

                # 1. Non-activating click (WM_MOUSEACTIVATE = 0x0021)
                if msg.message == 0x0021:
                    return True, 3  # MA_NOACTIVATE

                # 2. Transparent hit testing (WM_NCHITTEST = 0x0084)
                if msg.message == 0x0084:
                    # Extract screen cursor coordinates
                    screen_x = msg.lParam & 0xFFFF
                    screen_y = (msg.lParam >> 16) & 0xFFFF
                    if screen_x >= 0x8000:
                        screen_x -= 0x10000
                    if screen_y >= 0x8000:
                        screen_y -= 0x10000

                    local_pt = self.mapFromGlobal(QPoint(screen_x, screen_y))
                    item, part = self.canvas.hit_test_local(QPointF(local_pt.x(), local_pt.y()))

                    if item is not None or part is not None:
                        return True, 1  # HTCLIENT (Catch mouse click/drag)
                    else:
                        return True, -1  # HTTRANSPARENT (Pass click to background window)
        except Exception:
            pass

        return False, 0

    def place_on_screen(self, screen: Optional[QScreen] = None):
        if screen is None:
            pos = QCursor.pos()
            screen = QGuiApplication.screenAt(pos) or QGuiApplication.primaryScreen()

        if not screen:
            return

        self.current_screen = screen
        geo = screen.geometry()
        # Full width across the target display
        self.setGeometry(geo.x(), int(geo.y() + self.offset_y), geo.width(), int(PANEL_HEIGHT))
        self.update_capacity()

    def update_capacity(self):
        self.line.max_items = 20

    # MARK: Slide Animation & Visibility
    def reveal(self, pinned: bool = False, peek_seconds: float = 0.0):
        self.place_on_screen()
        if pinned:
            self.pinned = True
        if peek_seconds > 0.0:
            self.peek_until = time.time() + peek_seconds

        self.away_since = None
        self.is_revealed = True
        self.line.revealed = True

        if not self.isVisible():
            self.show()

        self.raise_()
        try:
            hwnd = int(self.winId())
            win32gui.SetWindowPos(
                hwnd,
                win32con.HWND_TOPMOST,
                0, 0, 0, 0,
                win32con.SWP_NOMOVE | win32con.SWP_NOSIZE | win32con.SWP_NOACTIVATE | win32con.SWP_SHOWWINDOW
            )
        except Exception:
            pass

        self._slide_anim.stop()
        self._slide_anim.setStartValue(self.offset_y)
        self._slide_anim.setEndValue(0.0)
        self._slide_anim.start()
        self.canvas.update()

    def retract(self):
        self.is_revealed = False
        self.pinned = False
        self.peek_until = 0.0
        self.line.revealed = False

        self._slide_anim.stop()
        self._slide_anim.setStartValue(self.offset_y)
        self._slide_anim.setEndValue(-PANEL_HEIGHT)
        self._slide_anim.start()

    def toggle(self):
        if self.is_revealed:
            self.retract()
        else:
            self.reveal(pinned=True)

    def _on_slide_step(self, val):
        self.offset_y = float(val)
        if self.current_screen:
            geo = self.current_screen.geometry()
            self.move(geo.x(), int(geo.y() + self.offset_y))

    # MARK: Edge Hover Mouse Tracking
    def _on_mouse_tick(self):
        pos = QCursor.pos()
        now = time.time()

        screen = QGuiApplication.screenAt(pos) or self.current_screen
        if not screen:
            return

        screen_geo = screen.geometry()
        in_top_band = (
            screen_geo.left() <= pos.x() <= screen_geo.right()
            and screen_geo.top() <= pos.y() <= screen_geo.top() + 4
        )

        if not self.is_revealed:
            # Cursor hovering near top edge triggers reveal after 0.25s
            if in_top_band:
                since = self.hot_zone_since or now
                self.hot_zone_since = since
                if now - since >= 0.25:
                    self.hot_zone_since = None
                    if self.current_screen != screen:
                        self.place_on_screen(screen)
                    if not self._is_fullscreen_active():
                        self.reveal()
            else:
                self.hot_zone_since = None

        else:
            # When line is dropped down:
            # Zone runs from top edge down to panel bottom + 12px
            line_zone = QRect(
                screen_geo.left(),
                screen_geo.top(),
                screen_geo.width(),
                int(PANEL_HEIGHT + 14)
            )
            inside = line_zone.contains(pos)

            if inside and self.pinned:
                # User has visited, allow retracting once user leaves
                self.pinned = False

            busy = self.pinned or (self.line.dragging_id is not None) or (now < self.peek_until)
            if inside or busy:
                self.away_since = None
            else:
                since = self.away_since or now
                self.away_since = since
                # Retract after cursor has been away for 0.45s
                if now - since >= 0.45:
                    self.away_since = None
                    self.retract()

    def _is_fullscreen_active(self) -> bool:
        """Checks if a fullscreen application / game is active"""
        try:
            hwnd = win32gui.GetForegroundWindow()
            if not hwnd or hwnd == int(self.winId()):
                return False
            cls = win32gui.GetClassName(hwnd)
            if cls in ("Progman", "WorkerW", "Shell_TrayWnd"):
                return False
            rect = win32gui.GetWindowRect(hwnd)
            if self.current_screen:
                geo = self.current_screen.geometry()
                # If foreground window completely covers screen
                if (rect[0] <= geo.left() and rect[1] <= geo.top() and
                    rect[2] >= geo.right() and rect[3] >= geo.bottom()):
                    return True
        except Exception:
            pass
        return False
