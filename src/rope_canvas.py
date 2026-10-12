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

PANEL_HEIGHT = 360.0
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
        if item.falling and getattr(item, "anchor_x", None) is not None:
            anchor_x = item.anchor_x
        else:
            anchor_x = positions[idx] if 0 <= idx < len(positions) else width / 2.0
            if not item.falling:
                item.anchor_x = anchor_x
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

    def get_shot_check_rect(self, item: CardItem, card_rect: QRectF) -> QRectF:
        return QRectF(card_rect.right() - 23.0, card_rect.top() + 5.0, 18.0, 18.0)

    def get_note_header_buttons(self, item: CardItem, card_rect: QRectF) -> Tuple[QRectF, QRectF]:
        if not item.is_note:
            return QRectF(), QRectF()
        if not item.multi_select_mode:
            btn_w = 46.0
            btn1 = QRectF(card_rect.right() - 22.0 - btn_w, card_rect.top() + 3.5, btn_w, 17.0)
            return btn1, QRectF()
        else:
            btn_w = 34.0
            btn_quit = QRectF(card_rect.right() - 22.0 - btn_w, card_rect.top() + 3.5, btn_w, 17.0)
            btn_all = QRectF(btn_quit.left() - btn_w - 4.0, card_rect.top() + 3.5, btn_w, 17.0)
            return btn_all, btn_quit

    def get_note_capsule_rects(self, item: CardItem, card_rect: QRectF) -> Tuple[QRectF, QRectF, QRectF]:
        if not item.is_note or not item.selected_snippet_ids:
            return QRectF(), QRectF(), QRectF()
        h = 28.0
        w_copy = 114.0
        w_close = 24.0
        total_w = w_copy + w_close + 6.0
        x = card_rect.center().x() - total_w / 2.0
        y = card_rect.bottom() + 8.0
        total_rect = QRectF(x, y, total_w, h)
        copy_rect = QRectF(x, y, w_copy, h)
        close_rect = QRectF(x + total_w - w_close, y, w_close, h)
        return total_rect, copy_rect, close_rect

    def get_shot_capsule_rects(self, width: float) -> Tuple[QRectF, QRectF, QRectF, QRectF]:
        selected_shots = self.line.get_selected_screenshots()
        if not selected_shots:
            return QRectF(), QRectF(), QRectF(), QRectF()
        h = 32.0
        count = len(selected_shots)
        w_copy = 118.0
        w_stitch = 88.0
        w_close = 28.0
        total_w = w_copy + w_stitch + w_close + 12.0
        x = (width - total_w) / 2.0
        y = 312.0
        total_rect = QRectF(x, y, total_w, h)
        copy_rect = QRectF(x, y, w_copy, h)
        stitch_rect = QRectF(x + w_copy + 6.0, y, w_stitch, h)
        close_rect = QRectF(x + total_w - w_close, y, w_close, h)
        return total_rect, copy_rect, stitch_rect, close_rect

    def hit_test_card_and_row(self, pt: QPointF) -> Tuple[Optional[CardItem], Optional[str], Optional[int], bool]:
        """
        Returns: (item, part, row_idx, is_row_del)
        part:
          - "shot_capsule_copy", "shot_capsule_stitch", "shot_capsule_close", "shot_capsule"
          - "note_capsule_copy", "note_capsule_close", "note_capsule"
          - "note_btn_select", "note_btn_all", "note_btn_exit"
          - "shot_check"
          - "cross"
          - "card"
        """
        width = float(self.width())

        # 1. Global Screenshot Capsule
        tot_shot, copy_shot, stitch_shot, close_shot = self.get_shot_capsule_rects(width)
        if tot_shot.isValid() and tot_shot.contains(pt):
            if copy_shot.contains(pt):
                return None, "shot_capsule_copy", None, False
            elif stitch_shot.contains(pt):
                return None, "shot_capsule_stitch", None, False
            elif close_shot.contains(pt):
                return None, "shot_capsule_close", None, False
            return None, "shot_capsule", None, False

        # 2. Cards
        for it in reversed(self.line.items):
            if it.falling:
                continue
            transform, card_rect, cross_rect, anchor = self.get_card_transform_and_rect(it, width)
            inv, invertible = transform.inverted()
            if not invertible:
                continue
            local_pt = inv.map(pt)

            # Note card floating capsule
            if it.is_note and it.selected_snippet_ids:
                tot_nc, copy_nc, close_nc = self.get_note_capsule_rects(it, card_rect)
                if tot_nc.isValid() and tot_nc.contains(local_pt):
                    if copy_nc.contains(local_pt):
                        return it, "note_capsule_copy", None, False
                    elif close_nc.contains(local_pt):
                        return it, "note_capsule_close", None, False
                    return it, "note_capsule", None, False

            # Note header buttons
            if it.is_note:
                btn1, btn2 = self.get_note_header_buttons(it, card_rect)
                if btn1.isValid() and btn1.contains(local_pt):
                    return it, ("note_btn_all" if it.multi_select_mode else "note_btn_select"), None, False
                if btn2.isValid() and btn2.contains(local_pt):
                    return it, "note_btn_exit", None, False

            # Screenshot check circle
            if not it.is_note:
                chk_rect = self.get_shot_check_rect(it, card_rect)
                has_any_selected = bool(self.line.get_selected_screenshots())
                if (it.hovered or it.selected or has_any_selected) and chk_rect.contains(local_pt):
                    return it, "shot_check", None, False

            # Cross discard
            if cross_rect.contains(local_pt) and (it.hovered or it.is_note):
                return it, "cross", None, False

            # Card body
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

        # 4. Paint Global Screenshot Capsule if any screenshots are selected
        self._paint_shot_capsule(painter, width)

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

        # E. Checkbox on Screenshot Card (Top-Right)
        if not item.is_note and not item.falling:
            has_any_selected = bool(self.line.get_selected_screenshots())
            if item.hovered or item.selected or has_any_selected:
                chk_rect = self.get_shot_check_rect(item, card_rect)
                chk_path = QPainterPath()
                chk_path.addEllipse(chk_rect)
                if item.selected:
                    painter.fillPath(chk_path, QColor(66, 133, 244))
                    painter.strokePath(chk_path, QPen(QColor(255, 255, 255), 1.2))
                    painter.setPen(QPen(QColor(255, 255, 255), 1.5, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
                    cx, cy = chk_rect.center().x(), chk_rect.center().y()
                    painter.drawLine(QPointF(cx - 3.5, cy), QPointF(cx - 0.8, cy + 2.8))
                    painter.drawLine(QPointF(cx - 0.8, cy + 2.8), QPointF(cx + 4.0, cy - 2.8))
                else:
                    painter.fillPath(chk_path, QColor(255, 255, 255, 220))
                    painter.strokePath(chk_path, QPen(QColor(120, 130, 145, 180), 1.1))

        # F. Note Card Multi-select Floating Capsule (below note card)
        if item.is_note and item.selected_snippet_ids:
            tot_nc, copy_nc, close_nc = self.get_note_capsule_rects(item, card_rect)
            if tot_nc.isValid():
                self._paint_note_capsule(painter, item, tot_nc, copy_nc, close_nc)

        # G. Copied Feedback Badge ("✓ 已复制")
        elif item.is_copied or item.is_row_copied:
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

    def _paint_note_capsule(self, painter: QPainter, item: CardItem, tot: QRectF, copy_rect: QRectF, close_rect: QRectF):
        count = len(item.selected_snippet_ids)
        painter.save()

        # Shadow
        shadow_rect = tot.adjusted(0, 1.8, 0, 1.8)
        shadow_path = QPainterPath()
        shadow_path.addRoundedRect(shadow_rect, tot.height() / 2.0, tot.height() / 2.0)
        painter.fillPath(shadow_path, QColor(0, 0, 0, 42))

        # Body
        cap_path = QPainterPath()
        cap_path.addRoundedRect(tot, tot.height() / 2.0, tot.height() / 2.0)
        painter.fillPath(cap_path, QColor(255, 255, 255, 252))
        painter.strokePath(cap_path, QPen(QColor(0, 0, 0, 30), 0.8))

        # Copy button
        is_copy_hov = (self._hovered_part == "note_capsule_copy" and self._hovered_item_id == item.id)
        if is_copy_hov:
            cp_path = QPainterPath()
            cp_path.addRoundedRect(copy_rect.adjusted(2, 2, -2, -2), (tot.height() - 4) / 2.0, (tot.height() - 4) / 2.0)
            painter.fillPath(cp_path, QColor(66, 133, 244, 25))

        copy_font = QFont("Segoe UI", 8, QFont.Weight.DemiBold)
        painter.setFont(copy_font)
        painter.setPen(QColor(25, 110, 230) if is_copy_hov else QColor(35, 45, 60))
        painter.drawText(copy_rect, Qt.AlignmentFlag.AlignCenter, f"📋 复制所选 ({count})")

        # Separator
        sep_x = copy_rect.right() + 2.0
        painter.setPen(QPen(QColor(0, 0, 0, 30), 0.8))
        painter.drawLine(QPointF(sep_x, tot.top() + 5.0), QPointF(sep_x, tot.bottom() - 5.0))

        # Close button
        is_close_hov = (self._hovered_part == "note_capsule_close" and self._hovered_item_id == item.id)
        if is_close_hov:
            cl_path = QPainterPath()
            cl_path.addEllipse(close_rect.adjusted(2, 2, -2, -2))
            painter.fillPath(cl_path, QColor(220, 60, 60, 35))

        cx, cy = close_rect.center().x(), close_rect.center().y()
        r = 3.2
        painter.setPen(QPen(QColor(210, 50, 50) if is_close_hov else QColor(130, 135, 145), 1.4, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
        painter.drawLine(QPointF(cx - r, cy - r), QPointF(cx + r, cy + r))
        painter.drawLine(QPointF(cx - r, cy + r), QPointF(cx + r, cy - r))

        painter.restore()

    def _paint_shot_capsule(self, painter: QPainter, width: float):
        tot, copy_rect, stitch_rect, close_rect = self.get_shot_capsule_rects(width)
        if not tot.isValid():
            return

        selected_count = len(self.line.get_selected_screenshots())
        painter.save()

        # Capsule Shadow
        shadow_rect = tot.adjusted(0, 2.5, 0, 2.5)
        shadow_path = QPainterPath()
        shadow_path.addRoundedRect(shadow_rect, tot.height() / 2.0, tot.height() / 2.0)
        painter.fillPath(shadow_path, QColor(0, 0, 0, 40))

        # Capsule Background
        cap_path = QPainterPath()
        cap_path.addRoundedRect(tot, tot.height() / 2.0, tot.height() / 2.0)
        painter.fillPath(cap_path, QColor(255, 255, 255, 250))
        painter.strokePath(cap_path, QPen(QColor(0, 0, 0, 30), 0.9))

        # 1. Copy Button
        is_copy_hov = (self._hovered_part == "shot_capsule_copy")
        if is_copy_hov:
            cp_path = QPainterPath()
            cp_path.addRoundedRect(copy_rect.adjusted(2, 2, -2, -2), (tot.height() - 4) / 2.0, (tot.height() - 4) / 2.0)
            painter.fillPath(cp_path, QColor(66, 133, 244, 25))

        copy_font = QFont("Segoe UI", 8, QFont.Weight.DemiBold)
        painter.setFont(copy_font)
        painter.setPen(QColor(25, 105, 225) if is_copy_hov else QColor(35, 45, 60))
        painter.drawText(copy_rect, Qt.AlignmentFlag.AlignCenter, f"📋 批量复制 ({selected_count})")

        # Separator 1
        sep1_x = copy_rect.right() + 3.0
        painter.setPen(QPen(QColor(0, 0, 0, 30), 1.0))
        painter.drawLine(QPointF(sep1_x, tot.top() + 6.0), QPointF(sep1_x, tot.bottom() - 6.0))

        # 2. Stitch Button
        is_stitch_hov = (self._hovered_part == "shot_capsule_stitch")
        if is_stitch_hov:
            st_path = QPainterPath()
            st_path.addRoundedRect(stitch_rect.adjusted(2, 2, -2, -2), (tot.height() - 4) / 2.0, (tot.height() - 4) / 2.0)
            painter.fillPath(st_path, QColor(66, 133, 244, 25))

        painter.setPen(QColor(25, 105, 225) if is_stitch_hov else QColor(50, 60, 75))
        painter.drawText(stitch_rect, Qt.AlignmentFlag.AlignCenter, "🖼️ 拼长图")

        # Separator 2
        sep2_x = stitch_rect.right() + 3.0
        painter.setPen(QPen(QColor(0, 0, 0, 30), 1.0))
        painter.drawLine(QPointF(sep2_x, tot.top() + 6.0), QPointF(sep2_x, tot.bottom() - 6.0))

        # 3. Close Button
        is_close_hov = (self._hovered_part == "shot_capsule_close")
        if is_close_hov:
            cl_path = QPainterPath()
            cl_path.addEllipse(close_rect.adjusted(3, 3, -3, -3))
            painter.fillPath(cl_path, QColor(220, 60, 60, 35))

        cx, cy = close_rect.center().x(), close_rect.center().y()
        r = 3.6
        painter.setPen(QPen(QColor(210, 50, 50) if is_close_hov else QColor(130, 135, 145), 1.5, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
        painter.drawLine(QPointF(cx - r, cy - r), QPointF(cx + r, cy + r))
        painter.drawLine(QPointF(cx - r, cy + r), QPointF(cx + r, cy - r))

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

        # 3. Header: Pinned margin & Multi-select header buttons
        btn1, btn2 = self.get_note_header_buttons(item, card_rect)
        if btn1.isValid():
            btn1_path = QPainterPath()
            btn1_path.addRoundedRect(btn1, 3.5, 3.5)
            is_b1_hov = (self._hovered_part in ("note_btn_select", "note_btn_all") and self._hovered_item_id == item.id)
            painter.fillPath(btn1_path, QColor(0, 0, 0, 22 if is_b1_hov else 10))
            painter.strokePath(btn1_path, QPen(p["border"], 0.7))
            btn1_font = QFont("Segoe UI", 7, QFont.Weight.Medium)
            painter.setFont(btn1_font)
            painter.setPen(p["text"])
            painter.drawText(btn1, Qt.AlignmentFlag.AlignCenter, "☑ 多选" if not item.multi_select_mode else "全选")

        if btn2.isValid():
            btn2_path = QPainterPath()
            btn2_path.addRoundedRect(btn2, 3.5, 3.5)
            is_b2_hov = (self._hovered_part == "note_btn_exit" and self._hovered_item_id == item.id)
            painter.fillPath(btn2_path, QColor(220, 50, 50, 30 if is_b2_hov else 12))
            painter.strokePath(btn2_path, QPen(QColor(220, 50, 50, 160 if is_b2_hov else 80), 0.7))
            btn2_font = QFont("Segoe UI", 7, QFont.Weight.Medium)
            painter.setFont(btn2_font)
            painter.setPen(QColor(200, 40, 40) if is_b2_hov else p["text"])
            painter.drawText(btn2, Qt.AlignmentFlag.AlignCenter, "退出")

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
            is_selected = (snip.id in item.selected_snippet_ids)
            is_hover = (item.hovered and item.hovered_row_idx == idx)
            is_copied = (item.is_row_copied and item.copied_row_idx == idx)

            # Row background highlight
            if is_copied:
                cop_path = QPainterPath()
                cop_path.addRoundedRect(row_rect.adjusted(1, 1, -1, -1), 3.0, 3.0)
                painter.fillPath(cop_path, QColor(76, 175, 80, 50))
                painter.strokePath(cop_path, QPen(QColor(76, 175, 80, 180), 0.8))
            elif is_selected:
                sel_path = QPainterPath()
                sel_path.addRoundedRect(row_rect.adjusted(1, 1, -1, -1), 3.0, 3.0)
                painter.fillPath(sel_path, QColor(66, 133, 244, 45))
                painter.strokePath(sel_path, QPen(QColor(66, 133, 244, 180), 0.9))
            elif is_hover:
                hov_path = QPainterPath()
                hov_path.addRoundedRect(row_rect.adjusted(1, 1, -1, -1), 3.0, 3.0)
                painter.fillPath(hov_path, p.get("highlight", QColor(0, 0, 0, 14)))

            # Number (1..10 or 11..20) or Selection Checkbox
            num_rect = QRectF(row_rect.left() + 2.0, row_y, 18.0, ROW_HEIGHT)
            if is_selected:
                chk_box = QRectF(row_rect.left() + 3.0, row_y + 4.5, 13.0, 13.0)
                chk_path = QPainterPath()
                chk_path.addRoundedRect(chk_box, 2.5, 2.5)
                painter.fillPath(chk_path, QColor(66, 133, 244))
                painter.setPen(QPen(QColor(255, 255, 255), 1.3, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap))
                cx, cy = chk_box.center().x(), chk_box.center().y()
                painter.drawLine(QPointF(cx - 3.2, cy), QPointF(cx - 0.8, cy + 2.5))
                painter.drawLine(QPointF(cx - 0.8, cy + 2.5), QPointF(cx + 3.4, cy - 2.5))
            elif item.multi_select_mode:
                chk_box = QRectF(row_rect.left() + 3.0, row_y + 4.5, 13.0, 13.0)
                chk_path = QPainterPath()
                chk_path.addRoundedRect(chk_box, 2.5, 2.5)
                painter.strokePath(chk_path, QPen(p["subtext"], 1.0))
            else:
                num_str = f"{idx + 1 + (item.card_index * 10)}."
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

        # Specular border or Selected border
        if item.selected:
            painter.strokePath(card_path, QPen(QColor(66, 133, 244), 2.2))
        else:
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

        cursor_parts = (
            "cross", "shot_check", "shot_capsule_copy", "shot_capsule_stitch", "shot_capsule_close",
            "note_capsule_copy", "note_capsule_close", "note_btn_select", "note_btn_all", "note_btn_exit"
        )
        if part in cursor_parts or is_row_del or (item and item.is_note and row_idx is not None) or part == "card":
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

    def keyPressEvent(self, event):
        modifiers = event.modifiers()
        is_ctrl = bool(modifiers & Qt.KeyboardModifier.ControlModifier)
        if is_ctrl and event.key() == Qt.Key.Key_C:
            for it in self.line.items:
                if it.is_note and it.selected_snippet_ids:
                    self.line.copy_selected_snippets(it)
                    self.update()
                    return
            if self.line.get_selected_screenshots():
                self.line.copy_selected_screenshots()
                self.update()
                return
        elif event.key() == Qt.Key.Key_Escape:
            self.line.clear_all_selections()
            self.update()
            return
        super().keyPressEvent(event)

    def mousePressEvent(self, event: QMouseEvent):
        if event.button() == Qt.MouseButton.LeftButton:
            pos = event.position()
            modifiers = event.modifiers()
            is_ctrl = bool(modifiers & Qt.KeyboardModifier.ControlModifier)
            is_shift = bool(modifiers & Qt.KeyboardModifier.ShiftModifier)

            item, part, row_idx, is_row_del = self.hit_test_card_and_row(pos)

            # 1. Global Screenshot Capsule clicks
            if part == "shot_capsule_copy":
                self.line.copy_selected_screenshots()
                self.update()
                return
            elif part == "shot_capsule_stitch":
                self.line.stitch_and_copy_selected_screenshots()
                self.update()
                return
            elif part == "shot_capsule_close":
                self.line.clear_all_selections()
                self.update()
                return

            # 2. Note Capsule clicks
            if item and part == "note_capsule_copy":
                self.line.copy_selected_snippets(item)
                self.update()
                return
            elif item and part == "note_capsule_close":
                item.clear_snippet_selection()
                self.update()
                return

            # 3. Note Header Buttons
            if item and part == "note_btn_select":
                item.multi_select_mode = True
                self.update()
                return
            elif item and part == "note_btn_all":
                item.select_all_snippets()
                self.update()
                return
            elif item and part == "note_btn_exit":
                item.clear_snippet_selection()
                self.update()
                return

            # 4. Cross discard
            if item and part == "cross":
                self.line.discard(item.id)
                return

            # 5. Screenshot Check Circle click
            if item and part == "shot_check":
                item.selected = not item.selected
                self.update()
                return

            # 6. Note row click
            if item and item.is_note:
                if is_row_del and row_idx is not None and 0 <= row_idx < len(item.snippets):
                    snip_id = item.snippets[row_idx].id
                    self.line.remove_snippet(snip_id)
                    return
                elif row_idx is not None and 0 <= row_idx < len(item.snippets):
                    snip = item.snippets[row_idx]
                    if is_ctrl or item.multi_select_mode:
                        item.toggle_select_snippet(snip.id)
                        item.last_selected_row_idx = row_idx
                        self.update()
                        return
                    elif is_shift:
                        if item.last_selected_row_idx is not None:
                            item.select_range_snippets(item.last_selected_row_idx, row_idx)
                        else:
                            item.toggle_select_snippet(snip.id)
                        item.last_selected_row_idx = row_idx
                        self.update()
                        return
                    else:
                        self._press_down_pos = pos
                        self._press_item_id = item.id
                        self._press_row_idx = row_idx
                        self._did_long_press = False
                        item.pressed = True
                        item.press_start_time = time.time()
                        self.update()
                        return

            # 7. Screenshot card click
            if item and not item.is_note and part == "card":
                if is_ctrl:
                    item.selected = not item.selected
                    self.update()
                    return
                elif is_shift:
                    shots = [it for it in self.line.items if not it.is_note]
                    curr_idx = shots.index(item) if item in shots else 0
                    prev_selected = [i for i, it in enumerate(shots) if it.selected]
                    start_i = prev_selected[-1] if prev_selected else 0
                    low, high = min(start_i, curr_idx), max(start_i, curr_idx)
                    for i in range(low, high + 1):
                        shots[i].selected = True
                    self.update()
                    return
                else:
                    self._press_down_pos = pos
                    self._press_item_id = item.id
                    self._press_row_idx = None
                    self._did_long_press = False
                    item.pressed = True
                    item.press_start_time = time.time()
                    self._long_press_timer.start()
                    self.update()
                    return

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
