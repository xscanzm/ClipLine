import math
import random
import re
import time
import uuid
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple
from PyQt6.QtCore import QPointF, QRectF, QSize, Qt
from PyQt6.QtGui import QColor, QFont, QImage, QPainter, QPainterPath, QPixmap

PHOTO_CARD_WIDTH = 150.0
CARD_WIDTH = 150.0
NOTE_CARD_WIDTH = 180.0
NOTE_CARD_HEIGHT = 144.0
ROW_HEIGHT = 22.0
HEADER_HEIGHT = 24.0

MAX_PHOTO_W = PHOTO_CARD_WIDTH - 14.0  # 136
MAX_PHOTO_H = 104.0
FRAME_RADIUS = 16.0
FRAME_INSET = 4.0
PIN_WIDTH = 9.0
PIN_HEIGHT = 26.0
PIN_ABOVE = 9.5
PIN_OVERLAP = 12.0

PASTEL_PALETTES = [
    {
        "name": "Canary Yellow",
        "bg_top": QColor(255, 253, 235),
        "bg_bot": QColor(255, 244, 200),
        "border": QColor(240, 222, 168),
        "text": QColor(68, 56, 42),
        "subtext": QColor(145, 128, 105),
        "fold": QColor(242, 226, 175),
        "highlight": QColor(0, 0, 0, 14),
    },
    {
        "name": "Sky Blue",
        "bg_top": QColor(244, 249, 255),
        "bg_bot": QColor(226, 240, 255),
        "border": QColor(198, 222, 252),
        "text": QColor(38, 55, 80),
        "subtext": QColor(105, 128, 160),
        "fold": QColor(205, 226, 250),
        "highlight": QColor(0, 0, 0, 14),
    },
]

def calculate_photo_size(orig_w: float, orig_h: float) -> Tuple[float, float]:
    if orig_w <= 0 or orig_h <= 0:
        return MAX_PHOTO_W, MAX_PHOTO_H
    scale = min(MAX_PHOTO_W / orig_w, MAX_PHOTO_H / orig_h)
    return orig_w * scale, orig_h * scale

def calculate_card_size(photo_w: float, photo_h: float) -> Tuple[float, float]:
    return photo_w + FRAME_INSET * 2, photo_h + FRAME_INSET * 2

class TextSnippet:
    def __init__(self, text: str, timestamp: float = None, snippet_id: str = None):
        self.id = snippet_id or str(uuid.uuid4())
        self.text = text
        self.time = timestamp or time.time()
        self.is_url = bool(re.match(r"^https?://", text.strip(), re.IGNORECASE))

    def time_ago_str(self) -> str:
        diff = max(0.0, time.time() - self.time)
        if diff < 60:
            return "刚刚"
        elif diff < 3600:
            return f"{int(diff // 60)}m"
        elif diff < 86400:
            return f"{int(diff // 3600)}h"
        else:
            return f"{int(diff // 86400)}d"

    def to_dict(self) -> Dict[str, Any]:
        return {"id": self.id, "text": self.text, "time": self.time}

    @classmethod
    def from_dict(cls, d: Dict[str, Any]) -> "TextSnippet":
        return cls(text=d.get("text", ""), timestamp=d.get("time", time.time()), snippet_id=d.get("id"))

class CardItem:
    def __init__(
        self,
        path: Optional[Path] = None,
        item_type: str = "screenshot",
        card_index: int = 0,
        snippets: Optional[List[TextSnippet]] = None
    ):
        self.id = str(uuid.uuid4())
        self.item_type = item_type  # "screenshot" or "note"
        self.path: Optional[Path] = Path(path).resolve() if path else None
        self.created_time: float = time.time()

        # Tilt (-2.5 to 2.5 degrees)
        self.tilt: float = random.uniform(-2.2, 2.2)

        # Physics sway/swing
        self.swing: float = 16.0
        self.swing_velocity: float = 0.0

        # Falling state
        self.falling: bool = False
        self.fall_progress: float = 0.0
        self.fall_duration: float = 0.55

        # Dragging & press states
        self.dragging: bool = False
        self.hovered: bool = False
        self.pressed: bool = False
        self.press_start_time: float = 0.0
        self.press_scale: float = 1.0
        self.anchor_x: Optional[float] = None

        # Feedback
        self.copied_time: float = 0.0

        # Note Card specific attributes
        self.card_index = card_index  # 0 for Card #1, 1 for Card #2
        self._snippets: List[TextSnippet] = []
        self.scroll_y: float = 0.0
        self.target_scroll_y: float = 0.0
        self.hovered_row_idx: Optional[int] = None
        self.hovered_del_row: Optional[int] = None
        self.copied_row_idx: Optional[int] = None
        self.copied_row_time: float = 0.0

        # Multi-select states
        self.selected: bool = False  # Used for screenshot card multi-select
        self.hovered_check: bool = False
        self.selected_snippet_ids: set = set()  # Used for note snippet multi-select
        self.multi_select_mode: bool = False
        self.last_selected_row_idx: Optional[int] = None

        # Dimensions
        if self.item_type == "note":
            self.card_w = NOTE_CARD_WIDTH
            self.card_h = NOTE_CARD_HEIGHT
            self.photo_w = 0.0
            self.photo_h = 0.0
            self.thumb_pixmap = None
            self.snippets = snippets or []
        else:
            self.card_w = PHOTO_CARD_WIDTH
            self.photo_w = MAX_PHOTO_W
            self.photo_h = MAX_PHOTO_H
            self.card_h = MAX_PHOTO_H + FRAME_INSET * 2
            self.thumb_pixmap: Optional[QPixmap] = None
            if self.path:
                self.load_thumbnail()

    def toggle_select_snippet(self, snip_id: str):
        if snip_id in self.selected_snippet_ids:
            self.selected_snippet_ids.remove(snip_id)
        else:
            self.selected_snippet_ids.add(snip_id)

    def select_all_snippets(self):
        self.selected_snippet_ids = {s.id for s in self._snippets}

    def clear_snippet_selection(self):
        self.selected_snippet_ids.clear()
        self.multi_select_mode = False
        self.last_selected_row_idx = None

    def select_range_snippets(self, from_idx: int, to_idx: int):
        low = max(0, min(from_idx, to_idx))
        high = min(len(self._snippets) - 1, max(from_idx, to_idx))
        for i in range(low, high + 1):
            self.selected_snippet_ids.add(self._snippets[i].id)

    @property
    def snippets(self) -> List[TextSnippet]:
        return self._snippets

    @snippets.setter
    def snippets(self, value: List[TextSnippet]):
        self._snippets = value or []
        self.update_note_dimensions()

    def update_note_dimensions(self):
        if self.item_type == "note":
            count = len(self._snippets)
            if count <= 5:
                self.card_h = NOTE_CARD_HEIGHT
            else:
                self.card_h = NOTE_CARD_HEIGHT + (count - 5) * ROW_HEIGHT
            self.clamp_scroll()

    @property
    def is_note(self) -> bool:
        return self.item_type == "note"

    @property
    def is_text(self) -> bool:
        return self.item_type == "note"

    @property
    def palette(self) -> Dict[str, Any]:
        idx = self.card_index % len(PASTEL_PALETTES)
        return PASTEL_PALETTES[idx]

    @property
    def max_scroll_y(self) -> float:
        total_h = len(self.snippets) * ROW_HEIGHT
        visible_h = self.card_h - HEADER_HEIGHT - 6.0
        return max(0.0, total_h - visible_h)

    def scroll_by(self, delta_pixels: float):
        self.target_scroll_y = max(0.0, min(self.max_scroll_y, self.target_scroll_y - delta_pixels))

    def clamp_scroll(self):
        self.target_scroll_y = max(0.0, min(self.max_scroll_y, self.target_scroll_y))
        self.scroll_y = max(0.0, min(self.max_scroll_y, self.scroll_y))

    def get_list_rect(self, card_rect: QRectF) -> QRectF:
        return QRectF(
            card_rect.left() + 4.0,
            card_rect.top() + HEADER_HEIGHT,
            card_rect.width() - 8.0,
            card_rect.height() - HEADER_HEIGHT - 6.0
        )

    def get_row_rect(self, row_idx: int, card_rect: QRectF) -> QRectF:
        list_rect = self.get_list_rect(card_rect)
        y = list_rect.top() + row_idx * ROW_HEIGHT - self.scroll_y
        return QRectF(list_rect.left(), y, list_rect.width(), ROW_HEIGHT)

    def hit_test_row(self, local_pt: QPointF, card_rect: QRectF) -> Tuple[Optional[int], bool]:
        if not self.is_note or not self.snippets:
            return None, False
        list_rect = self.get_list_rect(card_rect)
        if not list_rect.contains(local_pt):
            return None, False

        offset_y = (local_pt.y() - list_rect.top()) + self.scroll_y
        row_idx = int(offset_y // ROW_HEIGHT)
        if 0 <= row_idx < len(self.snippets):
            row_rect = self.get_row_rect(row_idx, card_rect)
            del_rect = QRectF(row_rect.right() - 22.0, row_rect.top() + 3.0, 18.0, 18.0)
            if del_rect.contains(local_pt):
                return row_idx, True
            return row_idx, False
        return None, False

    def load_thumbnail(self):
        if not self.path or not self.path.exists():
            return
        try:
            image = QImage(str(self.path))
            if not image.isNull():
                self.photo_w, self.photo_h = calculate_photo_size(image.width(), image.height())
                self.card_w, self.card_h = calculate_card_size(self.photo_w, self.photo_h)

                scaled = image.scaled(
                    int(self.photo_w),
                    int(self.photo_h),
                    Qt.AspectRatioMode.KeepAspectRatio,
                    Qt.TransformationMode.SmoothTransformation,
                )
                self.thumb_pixmap = QPixmap.fromImage(scaled)
            else:
                self.thumb_pixmap = None
        except Exception as e:
            print(f"[CardItem] Error loading {self.path}: {e}")
            self.thumb_pixmap = None

    def nudge(self, degrees: float):
        if not self.falling and not self.dragging:
            self.swing += degrees

    def update_physics(self, dt: float) -> bool:
        active = False

        # 1. Swing spring damping
        if not self.falling:
            if abs(self.swing) > 0.01 or abs(self.swing_velocity) > 0.01:
                active = True
                stiffness = 42.0
                damping = 3.2
                accel = -stiffness * self.swing - damping * self.swing_velocity
                self.swing_velocity += accel * dt
                self.swing += self.swing_velocity * dt
                if abs(self.swing) < 0.01 and abs(self.swing_velocity) < 0.01:
                    self.swing = 0.0
                    self.swing_velocity = 0.0

        # 2. Falling animation
        if self.falling:
            active = True
            self.fall_progress += dt / self.fall_duration
            if self.fall_progress >= 1.0:
                self.fall_progress = 1.0

        # 3. Pressed scale
        if self.pressed:
            hold_duration = time.time() - self.press_start_time
            target_scale = max(0.95, 1.0 - (hold_duration / 0.45) * 0.05)
            if abs(self.press_scale - target_scale) > 0.005:
                self.press_scale += (target_scale - self.press_scale) * min(1.0, dt * 10.0)
                active = True
            else:
                self.press_scale = target_scale
        else:
            if abs(self.press_scale - 1.0) > 0.005:
                self.press_scale += (1.0 - self.press_scale) * min(1.0, dt * 15.0)
                active = True
            else:
                self.press_scale = 1.0

        # 4. Note internal scroll interpolation
        if self.is_note:
            diff_y = self.target_scroll_y - self.scroll_y
            if abs(diff_y) > 0.3:
                self.scroll_y += diff_y * min(1.0, dt * 16.0)
                active = True
            else:
                self.scroll_y = self.target_scroll_y

        # 5. Copied state active
        if self.is_copied or self.is_row_copied:
            active = True

        return active

    @property
    def is_copied(self) -> bool:
        return (time.time() - self.copied_time) < 1.2

    @property
    def is_row_copied(self) -> bool:
        return (time.time() - self.copied_row_time) < 1.2

    @property
    def copied_alpha(self) -> float:
        elapsed = time.time() - self.copied_time
        if elapsed >= 1.2:
            return 0.0
        if elapsed < 0.8:
            return 1.0
        return max(0.0, 1.0 - (elapsed - 0.8) / 0.4)

    @property
    def copied_row_alpha(self) -> float:
        elapsed = time.time() - self.copied_row_time
        if elapsed >= 1.2:
            return 0.0
        if elapsed < 0.8:
            return 1.0
        return max(0.0, 1.0 - (elapsed - 0.8) / 0.4)
