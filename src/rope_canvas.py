import math
import subprocess
import time
from typing import Dict, List, Optional, Tuple
from PyQt6.QtCore import QPointF, QRectF, QSize, Qt, QTimer, QUrl, pyqtSignal
from PyQt6.QtGui import (
    QBrush, QColor, QCursor, QDrag, QFont, QFontMetrics, QGradient,
    QImage, QLinearGradient, QMouseEvent, QPainter, QPainterPath, QPen,
    QPixmap, QTransform, QWheelEvent
)
from PyQt6.QtWidgets import QMenu, QWidget

from .card_item import (
    CARD_WIDTH, FRAME_INSET, FRAME_RADIUS, MAX_PHOTO_H, MAX_PHOTO_W,
    PIN_ABOVE, PIN_HEIGHT, PIN_OVERLAP, PIN_WIDTH, ROW_HEIGHT, CardItem
)
from .config import config
from .line import Line

PANEL_HEIGHT = 260.0
ROPE_TOP = 14.0
CARD_GAP = 22.0

def sag_amount(width: float) -> float:
    return min(28.0, width * 0.016)

def rope_y_at(x: float, width: float) -> float:
    if width <= 0:
        return ROPE_TOP
    f = x / width
    return ROPE_TOP + 4.0 * sag_amount(width) * f * (1.0 - f)

def get_card_positions(items: List[CardItem], width: float, scroll_x: float = 0.0) -> List[float]:
    if not items:
        return []
    count = len(items)
    rel_x = [0.0] * count
    rel_x[0] = items[0].card_w / 2.0
    for i in range(1, count):
        dist = items[i - 1].card_w / 2.0 + items[i].card_w / 2.0 + CARD_GAP
        rel_x[i] = rel_x[i - 1] + dist

    total_w = (rel_x[-1] + items[-1].card_w / 2.0) - (rel_x[0] - items[0].card_w / 2.0)
    if total_w <= width - 200.0:
        start_x = (width - total_w) / 2.0 + items[0].card_w / 2.0
        return [start_x + (rel_x[i] - rel_x[0]) for i in range(count)]
    else:
        start_margin = 130.0 + items[0].card_w / 2.0
        return [start_margin + (rel_x[i] - rel_x[0]) + scroll_x for i in range(count)]

def get_scroll_bounds(items: List[CardItem], width: float) -> Tuple[float, float]:
    if not items:
        return 0.0, 0.0
    total_w = sum(it.card_w for it in items) + max(0, len(items) - 1) * CARD_GAP
    if total_w <= width - 200.0:
        return 0.0, 0.0
    start_margin = 130.0
    max_scroll = 0.0
    min_scroll = (width - start_margin) - (start_margin + total_w)
    return min_scroll, max_scroll

class RopeCanvas(QWidget):
    request_hide = pyqtSignal()

    def __init__(self, line: Line, parent=None):
        super().__init__(parent)
        self.line = line
        self.setMouseTracking(True)
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)

        # Horizontal scroll state
        self._scroll_x: float = 0.0
        self._target_scroll_x: float = 0.0

        # 60 FPS animation timer
        self._anim_timer = QTimer(self)
        self._anim_timer.setInterval(16)
        self._anim_timer.timeout.connect(self._tick)
        self._last_tick_time = time.time()
        self._anim_timer.start()

        # Connect line signals
        self.line.items_changed.connect(self._on_items_changed)
        self.line.item_copied.connect(lambda _: self.update())

        # Interaction state
        self._hovered_item_id: Optional[str] = None
        self._hovered_part: Optional[str] = None
        self._press_down_pos: Optional[QPointF] = None
        self._press_item_id: Optional[str] = None
        self._press_row_idx: Optional[int] = None
        self._did_long_press: bool = False
        self._long_press_timer = QTimer(self)
        self._long_press_timer.setSingleShot(True)
        self._long_press_timer.setInterval(450)
        self._long_press_timer.timeout.connect(self._on_long_press_timeout)

    def _on_items_changed(self):
        self._clamp_scroll()
        self.update()

    def _clamp_scroll(self):
        min_s, max_s = get_scroll_bounds(self.line.items, float(self.width()))
        self._target_scroll_x = max(min_s, min(max_s, self._target_scroll_x))

    def wheelEvent(self, event: QWheelEvent):
        pos = event.position()
        it, part, _, _ = self.hit_test_card_and_row(pos)
        if it and it.is_note and not it.falling:
            delta = event.angleDelta().y()
            if delta != 0:
                it.scroll_by(delta * 0.45)
                self.update()
                return

        # Clothesline horizontal scroll
        delta = event.angleDelta().y()
        if delta == 0:
            delta = event.angleDelta().x()
        if delta != 0:
            self._target_scroll_x += delta * 1.05
            self._clamp_scroll()
            self.update()

    def _tick(self):
        now = time.time()
        dt = min(0.05, max(0.001, now - self._last_tick_time))
        self._last_tick_time = now

        need_repaint = False

        # Physics simulation for all items
        for it in self.line.items:
            if it.update_physics(dt):
                need_repaint = True

        # Smooth horizontal scrolling interpolation
        diff = self._target_scroll_x - self._scroll_x
        if abs(diff) > 0.4:
            self._scroll_x += diff * 0.22
            need_repaint = True
        else:
            self._scroll_x = self._target_scroll_x

        if need_repaint:
            self.update()

    def get_card_transform_and_rect(self, item: CardItem, width: float) -> Tuple[QTransform, QRectF, QRectF, QPointF]:
        try:
            idx = self.line.items.index(item)
        except ValueError:
            idx = 0

        positions = get_card_positions(self.line.items, width, self._scroll_x)
        anchor_x = positions[idx] if 0 <= idx < len(positions) else width / 2.0
        anchor_y = rope_y_at(anchor_x, width)

        card_top = anchor_y + (PIN_HEIGHT - PIN_OVERLAP) - PIN_ABOVE
        card_left = anchor_x - item.card_w / 2.0
        card_rect = QRectF(card_left, card_top, item.card_w, item.card_h)
        if item.is_note:
            cross_rect = QRectF(card_left + item.card_w - 20.0, card_top + 3.5, 16.0, 16.0)
        else:
            cross_rect = QRectF(card_left + 5.0, card_top + 5.0, 22.0, 22.0)

        # Transformation matrix
        t = QTransform()
        t.translate(anchor_x, anchor_y)

        if item.falling:
            p = item.fall_progress
            e = p * p * p
            fall_y = 520.0 * e
            t.translate(0, fall_y)
            extra_rot = item.tilt + (item.tilt * 7.0 + 20.0) * e
            t.rotate(extra_rot)
        else:
            total_rot = item.tilt + item.swing
            t.rotate(total_rot)
            scale = item.press_scale * (1.035 if item.hovered and not item.pressed else 1.0)
            t.scale(scale, scale)

        t.translate(-anchor_x, -anchor_y)
        return t, card_rect, cross_rect, QPointF(anchor_x, anchor_y)

    def hit_test_card_and_row(self, pt: QPointF) -> Tuple[Optional[CardItem], Optional[str], Optional[int], bool]:
        """
        Returns: (item, part, row_idx, is_row_del)
        part: "cross" (card cross), "card", or None
        row_idx: int index of snippet in item if hovering/clicking a row
        is_row_del: True if mouse is over the row's delete button
        """
        width = float(self.width())
        for it in reversed(self.line.items):
            if it.falling:
                continue
            transform, card_rect, cross_rect, anchor = self.get_card_transform_and_rect(it, width)
            inv, invertible = transform.inverted()
            if not invertible:
                continue
            local_pt = inv.map(pt)

            if cross_rect.contains(local_pt) and it.hovered:
                return it, "cross", None, False

            if card_rect.contains(local_pt):
                if it.is_note:
                    row_idx, is_del = it.hit_test_row(local_pt, card_rect)
                    return it, "card", row_idx, is_del
                return it, "card", None, False

            pin_rect = QRectF(anchor.x() - PIN_WIDTH / 2.0, card_rect.top() - PIN_HEIGHT + PIN_OVERLAP, PIN_WIDTH, PIN_HEIGHT)
            if pin_rect.contains(local_pt):
                return it, "card", None, False

        return None, None, None, False

    def hit_test_local(self, pt: QPointF) -> Tuple[Optional[CardItem], Optional[str]]:
        it, part, _, _ = self.hit_test_card_and_row(pt)
        return it, part

    def paintEvent(self, event):
        painter = QPainter(self)
        painter.setRenderHint(QPainter.RenderHint.Antialiasing, True)
        painter.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform, True)

        width = float(self.width())

        # 1. Paint Parabolic Clothesline Rope
        self._paint_rope(painter, width)

        # 2. Paint Empty State Hint if no cards
        if not self.line.items:
            self._paint_hint(painter, width)
            return

        # 3. Paint Hanging Cards (both Screenshots & Sticky Notes)
        for it in self.line.items:
            self._paint_card(painter, it, width)

    def _paint_rope(self, painter: QPainter, width: float):
        sag = sag_amount(width)
        rope_path = QPainterPath()
        rope_path.moveTo(-20.0, ROPE_TOP)
        rope_path.quadTo(width / 2.0, ROPE_TOP + 2.0 * sag, width + 20.0, ROPE_TOP)

        painter.save()

        # Shadow stroke
        shadow_pen = QPen(QColor(0, 0, 0, 50), 1.6)
        painter.setPen(shadow_pen)
        painter.translate(0, 1.2)
        painter.drawPath(rope_path)
        painter.translate(0, -1.2)

        # Mid-gray Core
        core_pen = QPen(QColor(140, 142, 148, 220), 1.2)
        painter.setPen(core_pen)
        painter.drawPath(rope_path)

        # Highlight stroke
        hi_pen = QPen(QColor(255, 255, 255, 110), 0.5)
        painter.setPen(hi_pen)
        painter.translate(0, -0.35)
        painter.drawPath(rope_path)

        painter.restore()

    def _paint_hint(self, painter: QPainter, width: float):
        painter.save()
        text = "截一张图或复制一段文字，它会挂在这里" if config.get("language") == "zh" else "Take a screenshot or copy text to hang here"
        font = QFont("Segoe UI", 10, QFont.Weight.Medium)
        painter.setFont(font)
        fm = QFontMetrics(font)
        text_w = fm.horizontalAdvance(text)
        text_h = fm.height()

        padding_h, padding_v = 18.0, 7.0
        badge_w = text_w + padding_h * 2.0
        badge_h = text_h + padding_v * 2.0
        badge_x = (width - badge_w) / 2.0
        badge_y = rope_y_at(width / 2.0, width) + 36.0

        badge_rect = QRectF(badge_x, badge_y, badge_w, badge_h)
        path = QPainterPath()
        path.addRoundedRect(badge_rect, badge_h / 2.0, badge_h / 2.0)

        painter.fillPath(path, QColor(255, 255, 255, 175))
        painter.strokePath(path, QPen(QColor(255, 255, 255, 210), 0.8))

        painter.setPen(QColor(80, 85, 95, 220))
        painter.drawText(badge_rect, Qt.AlignmentFlag.AlignCenter, text)
        painter.restore()

    def _paint_card(self, painter: QPainter, item: CardItem, width: float):
        transform, card_rect, cross_rect, anchor = self.get_card_transform_and_rect(item, width)

        # Offscreen culling for high performance
        if card_rect.right() < -300 or card_rect.left() > width + 300:
            return

        painter.save()
        painter.setTransform(transform)

        if item.falling:
            p = item.fall_progress
            painter.setOpacity(max(0.0, 1.0 - p * p * p))

        # A. Drop Shadow
        shadow_rect = card_rect.adjusted(0, 5, 0, 5)
        shadow_path = QPainterPath()
        shadow_radius = 10.0 if item.is_text else FRAME_RADIUS
        shadow_path.addRoundedRect(shadow_rect, shadow_radius, shadow_radius)
        shadow_color = QColor(0, 0, 0, 58 if item.hovered else 36)
        painter.fillPath(shadow_path, shadow_color)

        # B. Card Body
        if item.is_text:
            self._paint_sticky_note(painter, item, card_rect)
        else:
            self._paint_screenshot_card(painter, item, card_rect)

        # C. Clothespin (Aluminium Clip)
        pin_x = anchor.x() - PIN_WIDTH / 2.0
        pin_y = card_rect.top() - PIN_HEIGHT + PIN_OVERLAP
        pin_rect = QRectF(pin_x, pin_y, PIN_WIDTH, PIN_HEIGHT)

        # Pin drop shadow
        pin_shadow = pin_rect.adjusted(0, 1.5, 0, 1.5)
        pin_shadow_path = QPainterPath()
        pin_shadow_path.addRoundedRect(pin_shadow, 3.5, 3.5)
        painter.fillPath(pin_shadow_path, QColor(0, 0, 0, 65))

        # Pin brushed metal gradient
        pin_grad = QLinearGradient(pin_rect.topLeft(), pin_rect.topRight())
        pin_grad.setColorAt(0.0, QColor(178, 182, 190))
        pin_grad.setColorAt(0.35, QColor(242, 245, 250))
        pin_grad.setColorAt(0.65, QColor(210, 215, 224))
        pin_grad.setColorAt(1.0, QColor(158, 162, 172))

        pin_path = QPainterPath()
        pin_path.addRoundedRect(pin_rect, 3.5, 3.5)
        painter.fillPath(pin_path, QBrush(pin_grad))

        # Pin stroke
        pin_stroke = QLinearGradient(pin_rect.topLeft(), pin_rect.bottomLeft())
        pin_stroke.setColorAt(0.0, QColor(255, 255, 255, 220))
        pin_stroke.setColorAt(1.0, QColor(0, 0, 0, 50))
        painter.strokePath(pin_path, QPen(QBrush(pin_stroke), 0.6))

        # Pin rope slot
        slot_rect = QRectF(anchor.x() - 2.5, pin_y + 8.5, 5.0, 1.4)
        slot_path = QPainterPath()
        slot_path.addRoundedRect(slot_rect, 0.7, 0.7)
        painter.fillPath(slot_path, QColor(0, 0, 0, 85))

        # D. Discard Button ("✕") on hover
        if item.hovered and not item.falling:
            cross_path = QPainterPath()
            cross_path.addEllipse(cross_rect)
            painter.fillPath(cross_path, QColor(255, 255, 255, 225))
            painter.strokePath(cross_path, QPen(QColor(0, 0, 0, 25), 0.8))

            painter.setPen(QPen(QColor(40, 45, 55, 220), 1.6, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
            cx, cy = cross_rect.center().x(), cross_rect.center().y()
            r = 3.6
            painter.drawLine(QPointF(cx - r, cy - r), QPointF(cx + r, cy + r))
            painter.drawLine(QPointF(cx - r, cy + r), QPointF(cx + r, cy - r))

        # E. Copied Feedback Badge ("✓ 已复制")
        if item.is_copied or item.is_row_copied:
            badge_alpha = item.copied_alpha if item.is_copied else item.copied_row_alpha
            painter.save()
            painter.setOpacity(badge_alpha)

            copied_text = "✓ 已复制" if config.get("language") == "zh" else "✓ Copied"
            badge_font = QFont("Segoe UI", 9, QFont.Weight.DemiBold)
            painter.setFont(badge_font)
            fm = QFontMetrics(badge_font)
            cw = fm.horizontalAdvance(copied_text) + 24.0
            ch = 26.0
            cx = card_rect.center().x() - cw / 2.0
            cy = card_rect.bottom() + 8.0
            badge_rect = QRectF(cx, cy, cw, ch)

            # Soft drop shadow for floating pop effect
            shadow_rect = badge_rect.adjusted(0, 1.8, 0, 1.8)
            shadow_path = QPainterPath()
            shadow_path.addRoundedRect(shadow_rect, ch / 2.0, ch / 2.0)
            painter.fillPath(shadow_path, QColor(0, 0, 0, 45))

            badge_path = QPainterPath()
            badge_path.addRoundedRect(badge_rect, ch / 2.0, ch / 2.0)
            painter.fillPath(badge_path, QColor(255, 255, 255, 252))
            painter.strokePath(badge_path, QPen(QColor(0, 0, 0, 35), 0.9))

            painter.setPen(QColor(25, 125, 45))
            painter.drawText(badge_rect, Qt.AlignmentFlag.AlignCenter, copied_text)
            painter.restore()

        painter.restore()

    def _paint_sticky_note(self, painter: QPainter, item: CardItem, card_rect: QRectF):
        p = item.palette
        is_zh = config.get("language") == "zh"

        # 1. Pastel Note Body
        note_path = QPainterPath()
        note_radius = 12.0
        note_path.addRoundedRect(card_rect, note_radius, note_radius)

        bg_grad = QLinearGradient(card_rect.topLeft(), card_rect.bottomLeft())
        bg_grad.setColorAt(0.0, p["bg_top"])
        bg_grad.setColorAt(1.0, p["bg_bot"])
        painter.fillPath(note_path, QBrush(bg_grad))
        painter.strokePath(note_path, QPen(p["border"], 0.9))

        # 2. Dog-ear Fold at Bottom-Right
        fold_size = 12.0
        br_x = card_rect.right()
        br_y = card_rect.bottom()

        fold_triangle = QPainterPath()
        fold_triangle.moveTo(br_x - fold_size, br_y)
        fold_triangle.lineTo(br_x, br_y - fold_size)
        fold_triangle.lineTo(br_x - fold_size, br_y - fold_size)
        fold_triangle.closeSubpath()
        painter.fillPath(fold_triangle, p["fold"])
        painter.strokePath(fold_triangle, QPen(p["border"], 0.8))

        # 3. Header: Pinned margin (便签X条 header text removed per user request)

        # Subtle separator line below header
        painter.setPen(QPen(p["border"], 0.6))
        painter.drawLine(
            QPointF(card_rect.left() + 6.0, card_rect.top() + 23.0),
            QPointF(card_rect.right() - 6.0, card_rect.top() + 23.0)
        )

        # 4. Snippets List Viewport
        list_rect = item.get_list_rect(card_rect)
        painter.save()
        clip_path = QPainterPath()
        clip_path.addRoundedRect(list_rect, 5.0, 5.0)
        painter.setClipPath(clip_path)

        for idx, snip in enumerate(item.snippets):
            row_y = list_rect.top() + idx * ROW_HEIGHT - item.scroll_y
            if row_y + ROW_HEIGHT < list_rect.top() - 2.0 or row_y > list_rect.bottom() + 2.0:
                continue

            row_rect = QRectF(list_rect.left(), row_y, list_rect.width(), ROW_HEIGHT)
            is_hover = (item.hovered and item.hovered_row_idx == idx)
            is_copied = (item.is_row_copied and item.copied_row_idx == idx)

            # Row background highlight
            if is_copied:
                cop_path = QPainterPath()
                cop_path.addRoundedRect(row_rect.adjusted(1, 1, -1, -1), 3.0, 3.0)
                painter.fillPath(cop_path, QColor(76, 175, 80, 50))
                painter.strokePath(cop_path, QPen(QColor(76, 175, 80, 180), 0.8))
            elif is_hover:
                hov_path = QPainterPath()
                hov_path.addRoundedRect(row_rect.adjusted(1, 1, -1, -1), 3.0, 3.0)
                painter.fillPath(hov_path, p.get("highlight", QColor(0, 0, 0, 14)))

            # Number (1..10 or 11..20)
            num_str = f"{idx + 1 + (item.card_index * 10)}."
            num_rect = QRectF(row_rect.left() + 2.0, row_y, 18.0, ROW_HEIGHT)
            num_font = QFont("Segoe UI", 8, QFont.Weight.Bold if is_copied else QFont.Weight.Normal)
            painter.setFont(num_font)
            painter.setPen(QColor(46, 125, 50) if is_copied else p["subtext"])
            painter.drawText(num_rect, Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft, num_str)

            # Text preview
            text_x = row_rect.left() + 20.0
            right_reserved = 50.0 if is_copied else 35.0
            text_w = max(24.0, row_rect.width() - 20.0 - right_reserved)
            text_rect = QRectF(text_x, row_y, text_w, ROW_HEIGHT)

            clean_text = " ".join(snip.text.split())
            text_font = QFont("Segoe UI", 8)
            painter.setFont(text_font)
            fm = QFontMetrics(text_font)
            elided = fm.elidedText(clean_text, Qt.TextElideMode.ElideRight, int(text_w))

            if is_copied:
                painter.setPen(QColor(30, 100, 40))
            elif snip.is_url:
                painter.setPen(QColor(30, 90, 180))
            else:
                painter.setPen(p["text"])
            painter.drawText(text_rect, Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignLeft, elided)

            # Right side: Copied state badge, or delete button on hover, or time ago
            if is_copied:
                cop_badge_w = 44.0
                cop_badge_rect = QRectF(row_rect.right() - cop_badge_w - 2.0, row_y + 3.0, cop_badge_w, ROW_HEIGHT - 6.0)
                cop_badge_path = QPainterPath()
                cop_badge_path.addRoundedRect(cop_badge_rect, 3.0, 3.0)
                painter.fillPath(cop_badge_path, QColor(46, 125, 50, 45))
                painter.strokePath(cop_badge_path, QPen(QColor(46, 125, 50, 180), 0.8))
                cop_font = QFont("Segoe UI", 7, QFont.Weight.Bold)
                painter.setFont(cop_font)
                painter.setPen(QColor(25, 120, 45))
                painter.drawText(cop_badge_rect, Qt.AlignmentFlag.AlignCenter, "已复制" if is_zh else "Copied")
            elif is_hover:
                del_rect = QRectF(row_rect.right() - 17.0, row_y + 3.0, 15.0, 15.0)
                is_del_hov = (item.hovered_del_row == idx)
                del_path = QPainterPath()
                del_path.addEllipse(del_rect)
                if is_del_hov:
                    painter.fillPath(del_path, QColor(235, 75, 75, 210))
                    painter.strokePath(del_path, QPen(QColor(200, 40, 40, 240), 0.8))
                    painter.setPen(QPen(QColor(255, 255, 255), 1.4, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
                else:
                    painter.fillPath(del_path, QColor(0, 0, 0, 20))
                    painter.strokePath(del_path, QPen(QColor(0, 0, 0, 30), 0.6))
                    painter.setPen(QPen(p["subtext"], 1.2, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))

                dcx, dcy = del_rect.center().x(), del_rect.center().y()
                dr = 2.6
                painter.drawLine(QPointF(dcx - dr, dcy - dr), QPointF(dcx + dr, dcy + dr))
                painter.drawLine(QPointF(dcx - dr, dcy + dr), QPointF(dcx + dr, dcy - dr))

                time_rect = QRectF(row_rect.right() - 45.0, row_y, 26.0, ROW_HEIGHT)
                time_font = QFont("Segoe UI", 7)
                painter.setFont(time_font)
                painter.setPen(p["subtext"])
                painter.drawText(time_rect, Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignRight, snip.time_ago_str())
            else:
                time_rect = QRectF(row_rect.right() - 34.0, row_y, 30.0, ROW_HEIGHT)
                time_font = QFont("Segoe UI", 7)
                painter.setFont(time_font)
                painter.setPen(p["subtext"])
                painter.drawText(time_rect, Qt.AlignmentFlag.AlignVCenter | Qt.AlignmentFlag.AlignRight, snip.time_ago_str())

        painter.restore()

        # 5. Scrollbar indicator
        if item.max_scroll_y > 0:
            visible_h = list_rect.height()
            total_content_h = len(item.snippets) * ROW_HEIGHT
            bar_track_h = visible_h - 8.0
            thumb_h = max(16.0, bar_track_h * (visible_h / total_content_h))
            scroll_ratio = item.scroll_y / item.max_scroll_y if item.max_scroll_y > 0 else 0.0
            thumb_y = list_rect.top() + 4.0 + scroll_ratio * (bar_track_h - thumb_h)
            thumb_rect = QRectF(card_rect.right() - 5.0, thumb_y, 2.5, thumb_h)

            thumb_path = QPainterPath()
            thumb_path.addRoundedRect(thumb_rect, 1.25, 1.25)
            painter.fillPath(thumb_path, QColor(0, 0, 0, 45 if item.hovered else 25))

    def _paint_screenshot_card(self, painter: QPainter, item: CardItem, card_rect: QRectF):
        card_path = QPainterPath()
        card_path.addRoundedRect(card_rect, FRAME_RADIUS, FRAME_RADIUS)

        # Glass fill
        glass_grad = QLinearGradient(card_rect.topLeft(), card_rect.bottomLeft())
        glass_grad.setColorAt(0.0, QColor(255, 255, 255, 235))
        glass_grad.setColorAt(1.0, QColor(245, 248, 252, 210))
        painter.fillPath(card_path, QBrush(glass_grad))

        # Specular border
        border_grad = QLinearGradient(card_rect.topLeft(), card_rect.bottomLeft())
        border_grad.setColorAt(0.0, QColor(255, 255, 255, 240))
        border_grad.setColorAt(0.5, QColor(255, 255, 255, 120))
        border_grad.setColorAt(1.0, QColor(210, 220, 235, 140))
        painter.strokePath(card_path, QPen(QBrush(border_grad), 1.0))
        painter.strokePath(card_path, QPen(QColor(0, 0, 0, 18), 0.5))

        # Inner Photo Thumbnail
        photo_rect = card_rect.adjusted(FRAME_INSET, FRAME_INSET, -FRAME_INSET, -FRAME_INSET)
        inner_path = QPainterPath()
        inner_radius = max(2.0, FRAME_RADIUS - FRAME_INSET)
        inner_path.addRoundedRect(photo_rect, inner_radius, inner_radius)

        painter.save()
        painter.setClipPath(inner_path)
        if item.thumb_pixmap and not item.thumb_pixmap.isNull():
            px = photo_rect.left() + (photo_rect.width() - item.photo_w) / 2.0
            py = photo_rect.top() + (photo_rect.height() - item.photo_h) / 2.0
            painter.drawPixmap(int(px), int(py), item.thumb_pixmap)
        else:
            painter.fillRect(photo_rect, QColor(230, 235, 242))
        painter.restore()

        painter.strokePath(inner_path, QPen(QColor(255, 255, 255, 55), 0.6))

    # MARK: Mouse Interactions
    def mouseMoveEvent(self, event: QMouseEvent):
        pos = event.position()
        item, part, row_idx, is_row_del = self.hit_test_card_and_row(pos)

        changed = False
        for it in self.line.items:
            should_hover = (it == item)
            if it.hovered != should_hover:
                it.hovered = should_hover
                changed = True
            if it.is_note:
                hov_row = row_idx if it == item else None
                hov_del = row_idx if (it == item and is_row_del) else None
                if it.hovered_row_idx != hov_row or it.hovered_del_row != hov_del:
                    it.hovered_row_idx = hov_row
                    it.hovered_del_row = hov_del
                    changed = True

        self._hovered_item_id = item.id if item else None
        self._hovered_part = part

        if part == "cross" or is_row_del or (item and item.is_note and row_idx is not None) or part == "card":
            self.setCursor(QCursor(Qt.CursorShape.PointingHandCursor))
        else:
            self.setCursor(QCursor(Qt.CursorShape.ArrowCursor))

        # Drag detection
        if self._press_down_pos and self._press_item_id and not self._did_long_press:
            diff = pos - self._press_down_pos
            if math.hypot(diff.x(), diff.y()) > 6.0:
                self._long_press_timer.stop()
                self._start_drag(self._press_item_id, self._press_row_idx)
                self._press_down_pos = None
                self._press_item_id = None
                self._press_row_idx = None
                return

        if changed:
            self.update()

    def mousePressEvent(self, event: QMouseEvent):
        if event.button() == Qt.MouseButton.LeftButton:
            pos = event.position()
            item, part, row_idx, is_row_del = self.hit_test_card_and_row(pos)

            if item and part == "cross":
                self.line.discard(item.id)
                return

            if item and item.is_note:
                if is_row_del and row_idx is not None and 0 <= row_idx < len(item.snippets):
                    snip_id = item.snippets[row_idx].id
                    self.line.remove_snippet(snip_id)
                    return
                elif row_idx is not None and 0 <= row_idx < len(item.snippets):
                    self._press_down_pos = pos
                    self._press_item_id = item.id
                    self._press_row_idx = row_idx
                    self._did_long_press = False
                    item.pressed = True
                    item.press_start_time = time.time()
                    self.update()
                    return

            if item and part == "card":
                self._press_down_pos = pos
                self._press_item_id = item.id
                self._press_row_idx = None
                self._did_long_press = False
                item.pressed = True
                item.press_start_time = time.time()
                self._long_press_timer.start()
                self.update()

        elif event.button() == Qt.MouseButton.RightButton:
            pos = event.position()
            item, _, row_idx, _ = self.hit_test_card_and_row(pos)
            if item:
                self._show_context_menu(item, event.globalPosition().toPoint(), row_idx)

    def mouseReleaseEvent(self, event: QMouseEvent):
        if event.button() == Qt.MouseButton.LeftButton:
            self._long_press_timer.stop()

            if self._press_item_id:
                item = self.line.get_item(self._press_item_id)
                if item:
                    item.pressed = False

                if not self._did_long_press and self._press_down_pos:
                    if item and item.is_note and self._press_row_idx is not None:
                        # Single click row -> Copy snippet
                        if 0 <= self._press_row_idx < len(item.snippets):
                            snip = item.snippets[self._press_row_idx]
                            self.line.copy_snippet(snip.id, item, self._press_row_idx)
                    else:
                        # Single click screenshot card -> Copy
                        self.line.copy(self._press_item_id)

            self._press_down_pos = None
            self._press_item_id = None
            self._press_row_idx = None
            self._did_long_press = False
            self.update()

    def mouseDoubleClickEvent(self, event: QMouseEvent):
        if event.button() == Qt.MouseButton.LeftButton:
            pos = event.position()
            item, part, row_idx, _ = self.hit_test_card_and_row(pos)
            if item and part == "card":
                self._long_press_timer.stop()
                self._press_down_pos = None
                self._press_item_id = None
                self._press_row_idx = None
                if item.is_note:
                    if row_idx is not None and 0 <= row_idx < len(item.snippets):
                        snip = item.snippets[row_idx]
                        if snip.is_url:
                            try:
                                os.startfile(snip.text.strip())
                            except Exception:
                                pass
                else:
                    self.line.open(item.id)

    def _on_long_press_timeout(self):
        if self._press_item_id and self._press_down_pos:
            self._did_long_press = True
            item = self.line.get_item(self._press_item_id)
            if item:
                item.pressed = False
            target_id = self._press_item_id
            self._press_item_id = None
            self._press_down_pos = None
            self._press_row_idx = None
            self.update()

            if item and not item.is_note:
                self.line.markup(target_id)
            elif item and item.is_note:
                if item.snippets and item.snippets[0].is_url:
                    try:
                        os.startfile(item.snippets[0].text.strip())
                    except Exception:
                        pass

    def _start_drag(self, item_id: str, row_idx: Optional[int] = None):
        item = self.line.get_item(item_id)
        if not item:
            return

        item.dragging = True
        self.line.dragging_id = item_id
        self.update()

        from PyQt6.QtCore import QMimeData
        drag = QDrag(self)
        mime = QMimeData()

        if item.is_note:
            if row_idx is not None and 0 <= row_idx < len(item.snippets):
                drag_text = item.snippets[row_idx].text
            elif item.snippets:
                drag_text = item.snippets[0].text
            else:
                drag_text = ""
            mime.setText(drag_text)
            mime.setData("text/plain", drag_text.encode("utf-8"))
        elif item.path and item.path.exists():
            mime.setUrls([QUrl.fromLocalFile(str(item.path))])
            mime.setText(str(item.path))
            img = QImage(str(item.path))
            if not img.isNull():
                mime.setImageData(img)
            if item.thumb_pixmap and not item.thumb_pixmap.isNull():
                drag.setPixmap(item.thumb_pixmap)
                drag.setHotSpot(QPointF(item.thumb_pixmap.width() / 2.0, item.thumb_pixmap.height() / 2.0).toPoint())

        drag.setMimeData(mime)
        drag.exec(Qt.DropAction.CopyAction | Qt.DropAction.MoveAction)

        item.dragging = False
        self.line.dragging_id = None
        self.update()

        QTimer.singleShot(600, self.line.prune)

    def _show_context_menu(self, item: CardItem, global_pos, row_idx: Optional[int] = None):
        menu = QMenu(self)
        is_zh = config.get("language") == "zh"

        if item.is_note:
            snip = None
            if row_idx is not None and 0 <= row_idx < len(item.snippets):
                snip = item.snippets[row_idx]
                short_text = snip.text[:14] + "..." if len(snip.text) > 14 else snip.text
                act_copy_row = menu.addAction(f"复制：\"{short_text}\"" if is_zh else f"Copy: \"{short_text}\"")
                if snip.is_url:
                    act_open_url = menu.addAction("在浏览器中打开链接" if is_zh else "Open link")
                else:
                    act_open_url = None
                act_del_row = menu.addAction("删除此条" if is_zh else "Delete snippet")
                menu.addSeparator()
            else:
                act_copy_row = None
                act_open_url = None
                act_del_row = None

            act_clear_page = menu.addAction("清空此页便签" if is_zh else "Clear this note card")
            act_clear_all = menu.addAction("清空所有便签" if is_zh else "Clear all note cards")

            chosen = menu.exec(global_pos)
            if not chosen:
                return
            if act_copy_row and chosen == act_copy_row and snip:
                self.line.copy_snippet(snip.id, item, row_idx)
            elif act_open_url and chosen == act_open_url and snip:
                try:
                    os.startfile(snip.text.strip())
                except Exception:
                    pass
            elif act_del_row and chosen == act_del_row and snip:
                self.line.remove_snippet(snip.id)
            elif chosen == act_clear_page:
                self.line.discard(item.id)
            elif chosen == act_clear_all:
                self.line.text_snippets.clear()
                self.line._rebuild_cards()
                self.line.save()
                self.line.items_changed.emit()

        else:
            act_copy = menu.addAction("复制" if is_zh else "Copy")
            act_open = menu.addAction("打开" if is_zh else "Open")
            act_edit = menu.addAction("编辑 / 标记" if is_zh else "Markup / Edit")
            act_reveal = menu.addAction("在文件资源管理器中显示" if is_zh else "Show in File Explorer")
            in_inbox = self.line.is_in_inbox(item.id)
            act_save_desktop = menu.addAction("保存到桌面" if is_zh else "Save to Desktop") if in_inbox else None
            menu.addSeparator()

            if in_inbox:
                act_discard = menu.addAction("丢弃" if is_zh else "Discard")
                act_trash = None
            else:
                act_discard = menu.addAction("取下" if is_zh else "Take down")
                act_trash = menu.addAction("移至回收站" if is_zh else "Move to Trash")

            chosen = menu.exec(global_pos)
            if not chosen:
                return
            if chosen == act_copy:
                self.line.copy(item.id)
            elif chosen == act_open:
                self.line.open(item.id)
            elif chosen == act_edit:
                self.line.markup(item.id)
            elif chosen == act_reveal:
                self.line.reveal_in_explorer(item.id)
            elif act_save_desktop and chosen == act_save_desktop:
                self.line.save_to_desktop(item.id)
            elif in_inbox and chosen == act_discard:
                self.line.discard(item.id)
            elif not in_inbox and chosen == act_discard:
                self.line.discard(item.id)
            elif not in_inbox and act_trash and chosen == act_trash:
                self.line.trash(item.id)
