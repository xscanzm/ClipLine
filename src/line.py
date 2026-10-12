import os
import random
import shutil
import subprocess
import time
from pathlib import Path
from typing import Any, Callable, List, Optional, Union
from PyQt6.QtCore import QObject, QTimer, QUrl, pyqtSignal
from PyQt6.QtGui import QClipboard, QImage
from PyQt6.QtWidgets import QApplication

from .card_item import CardItem, TextSnippet
from .config import config, get_inbox_dir
from .image_stitcher import copy_stitched_image_to_clipboard
from .markup_helper import markup_helper
from .recycle_bin import send_to_recycle_bin
from .sound_player import sound_player

MAX_SCREENSHOTS = 10
MAX_TEXT_SNIPPETS = 20
PAGE_CAPACITY = 10

class Line(QObject):
    items_changed = pyqtSignal()
    item_copied = pyqtSignal(str)

    def __init__(self):
        super().__init__()
        self.screenshots: List[CardItem] = []
        self.text_snippets: List[TextSnippet] = []

        # Generated cards on rope: Screenshots on left + Note cards on right
        self.items: List[CardItem] = []
        self.max_items: int = 20
        self.revealed: bool = False
        self.dragging_id: Optional[str] = None
        self.pressed_id: Optional[str] = None

        # Persistent note cards to maintain physics and scroll state
        self._note_card_1 = CardItem(item_type="note", card_index=0)
        self._note_card_2 = CardItem(item_type="note", card_index=1)
        self._falling_notes: List[CardItem] = []

        # Wind / Breeze timer
        self._gust_timer = QTimer(self)
        self._gust_timer.setSingleShot(True)
        self._gust_timer.timeout.connect(self._on_gust)
        self._schedule_gust()

        self.restore()

    @property
    def live_count(self) -> int:
        return sum(1 for it in self.items if not it.falling)

    def get_item(self, item_id: Any) -> Optional[CardItem]:
        actual_id = item_id.id if isinstance(item_id, CardItem) else item_id
        for it in self.items:
            if it.id == actual_id:
                return it
        return None

    def _rebuild_cards(self):
        """Assembles the visible cards on the clothesline: Screenshots on left, Note Cards on right"""
        cards: List[CardItem] = []

        # 1. Screenshots on the left
        cards.extend(self.screenshots)

        # 2. Note Cards fixed on the right
        total_snips = len(self.text_snippets)
        if total_snips > 0:
            # Card #1 contains snippets 0..9 (latest 10)
            self._note_card_1.snippets = self.text_snippets[0:min(PAGE_CAPACITY, total_snips)]
            cards.append(self._note_card_1)

            if total_snips > PAGE_CAPACITY:
                # Card #2 contains snippets 10..19 (older 10)
                self._note_card_2.snippets = self.text_snippets[PAGE_CAPACITY:min(MAX_TEXT_SNIPPETS, total_snips)]
                cards.append(self._note_card_2)
            else:
                self._note_card_2.snippets = []
        else:
            self._note_card_1.snippets = []
            self._note_card_2.snippets = []

        # 3. Include falling note cards currently in drop animation
        for fn in self._falling_notes:
            if fn not in cards:
                cards.append(fn)

        self.items = cards

    # MARK: Text Snippets Handling
    def hang_text(self, text: str, quietly: bool = False) -> Optional[CardItem]:
        cleaned = text.strip()
        if not cleaned:
            return None

        # Ensure note cards are active and not stuck in falling state
        if self._note_card_1.falling:
            self._note_card_1 = CardItem(item_type="note", card_index=0)
        if self._note_card_2.falling:
            self._note_card_2 = CardItem(item_type="note", card_index=1)

        # Deduplication: if exact text exists, move to index 0
        existing_idx = None
        for idx, snip in enumerate(self.text_snippets):
            if snip.text == cleaned:
                existing_idx = idx
                break

        if existing_idx is not None:
            existing = self.text_snippets.pop(existing_idx)
            existing.time = time.time()
            self.text_snippets.insert(0, existing)
        else:
            new_snip = TextSnippet(cleaned)
            self.text_snippets.insert(0, new_snip)

        # Trim to max 20 snippets
        if len(self.text_snippets) > MAX_TEXT_SNIPPETS:
            self.text_snippets = self.text_snippets[:MAX_TEXT_SNIPPETS]

        self._rebuild_cards()
        self._note_card_1.nudge(3.0)
        self.save()

        if not quietly:
            sound_player.play_tink()

        self.items_changed.emit()
        return self._note_card_1

    def remove_snippet(self, snippet_id: str):
        self.text_snippets = [s for s in self.text_snippets if s.id != snippet_id]
        self._rebuild_cards()
        self.save()
        self.items_changed.emit()

    def copy_snippet(self, snippet_id: str, card_item: CardItem, row_idx: int):
        target = None
        for s in self.text_snippets:
            if s.id == snippet_id:
                target = s
                break
        if not target:
            return

        setattr(QApplication.instance(), "_is_self_copy", True)
        QApplication.clipboard().setText(target.text)
        QTimer.singleShot(500, lambda: setattr(QApplication.instance(), "_is_self_copy", False))

        sound_player.play_tink()
        card_item.copied_row_idx = row_idx
        card_item.copied_row_time = time.time()
        card_item.nudge(2.5)
        self.item_copied.emit(card_item.id)

    def copy_selected_snippets(self, card_item: CardItem) -> int:
        if not card_item.is_note or not card_item.selected_snippet_ids:
            return 0

        # Maintain visual top-to-bottom order
        selected_texts = [
            s.text for s in card_item.snippets
            if s.id in card_item.selected_snippet_ids
        ]
        if not selected_texts:
            return 0

        combined = "\n".join(selected_texts)
        setattr(QApplication.instance(), "_is_self_copy", True)
        QApplication.clipboard().setText(combined)
        QTimer.singleShot(500, lambda: setattr(QApplication.instance(), "_is_self_copy", False))

        sound_player.play_tink()
        count = len(selected_texts)
        card_item.clear_snippet_selection()
        card_item.copied_row_idx = 0
        card_item.copied_row_time = time.time()
        card_item.nudge(2.5)
        self.item_copied.emit(card_item.id)
        self.items_changed.emit()
        return count

    def get_selected_screenshots(self) -> List[CardItem]:
        return [it for it in self.screenshots if it.selected and not it.falling]

    def copy_selected_screenshots(self) -> int:
        selected_items = self.get_selected_screenshots()
        if not selected_items:
            return 0

        paths = [it.path for it in selected_items if it.path and it.path.exists()]
        if not paths:
            return 0

        from PyQt6.QtCore import QMimeData
        mime = QMimeData()
        urls = [QUrl.fromLocalFile(str(p)) for p in paths]
        mime.setUrls(urls)
        mime.setText("\n".join(str(p) for p in paths))
        if paths:
            img = QImage(str(paths[0]))
            if not img.isNull():
                mime.setImageData(img)

        setattr(QApplication.instance(), "_is_self_copy", True)
        QApplication.clipboard().setMimeData(mime)
        QTimer.singleShot(500, lambda: setattr(QApplication.instance(), "_is_self_copy", False))

        sound_player.play_tink()
        count = len(selected_items)
        for it in selected_items:
            it.selected = False
            it.copied_time = time.time()
            it.nudge(2.5)

        self.items_changed.emit()
        return count

    def stitch_and_copy_selected_screenshots(self) -> bool:
        selected_items = self.get_selected_screenshots()
        if not selected_items:
            return False

        paths = [it.path for it in selected_items if it.path and it.path.exists()]
        if not paths:
            return False

        success = copy_stitched_image_to_clipboard(paths)
        if success:
            sound_player.play_tink()
            for it in selected_items:
                it.selected = False
                it.copied_time = time.time()
                it.nudge(2.5)
            self.items_changed.emit()
            return True
        return False

    def clear_all_selections(self):
        for it in self.screenshots:
            it.selected = False
        self._note_card_1.clear_snippet_selection()
        self._note_card_2.clear_snippet_selection()
        self.items_changed.emit()

    # MARK: Screenshot Cards Handling
    def hang(self, path: Path, quietly: bool = False) -> Optional[CardItem]:
        path = Path(path).resolve()
        if not path.exists():
            return None

        for it in self.screenshots:
            if it.path == path and not it.falling:
                return it

        item = CardItem(path=path, item_type="screenshot")
        if not item.thumb_pixmap:
            return None

        self.screenshots.insert(0, item)

        # Enforce screenshot limit on the line (default 10)
        max_screenshots = config.get("max_screenshots", MAX_SCREENSHOTS)
        while len(self.screenshots) > max_screenshots:
            self.screenshots.pop()

        self._rebuild_cards()

        self.save()
        if not quietly:
            sound_player.play_tink()

        self.items_changed.emit()
        return item

    def drop(self, item_id: Any, quietly: bool = False):
        actual_id = item_id.id if isinstance(item_id, CardItem) else item_id
        item = self.get_item(actual_id)
        if not item or item.falling:
            return

        item.falling = True
        item.fall_progress = 0.0

        if not quietly:
            sound_player.play_pop()

        # Handle note cards drop immediately to preserve data consistency
        if actual_id == self._note_card_1.id:
            falling_card = self._note_card_1
            self._falling_notes.append(falling_card)
            # Remove first PAGE_CAPACITY snippets
            self.text_snippets = self.text_snippets[PAGE_CAPACITY:]
            # Recreate note card 1 as a brand new fresh instance
            self._note_card_1 = CardItem(item_type="note", card_index=0)
            self._rebuild_cards()
            self.save()
            self.items_changed.emit()
            QTimer.singleShot(600, lambda: self._finalize_falling_note(falling_card))
            return

        elif actual_id == self._note_card_2.id:
            falling_card = self._note_card_2
            self._falling_notes.append(falling_card)
            # Keep only first PAGE_CAPACITY snippets
            self.text_snippets = self.text_snippets[:PAGE_CAPACITY]
            # Recreate note card 2 as a brand new fresh instance
            self._note_card_2 = CardItem(item_type="note", card_index=1)
            self._rebuild_cards()
            self.save()
            self.items_changed.emit()
            QTimer.singleShot(600, lambda: self._finalize_falling_note(falling_card))
            return

        # Screenshot drop
        self.save()
        self.items_changed.emit()
        QTimer.singleShot(600, lambda: self._finalize_drop(actual_id))

    def _finalize_falling_note(self, card: CardItem):
        if card in self._falling_notes:
            self._falling_notes.remove(card)
        self._rebuild_cards()
        self.items_changed.emit()

    def _finalize_drop(self, item_id: str):
        self.screenshots = [it for it in self.screenshots if it.id != item_id]
        self._rebuild_cards()
        self.save()
        self.items_changed.emit()

    def discard(self, item_id: Any, quietly: bool = False):
        actual_id = item_id.id if isinstance(item_id, CardItem) else item_id
        item = self.get_item(actual_id)
        if not item:
            return

        if item.is_note:
            self.drop(actual_id, quietly=quietly)
        elif self.is_in_inbox(actual_id):
            self.trash(actual_id, quietly=quietly)
        else:
            self.drop(actual_id, quietly=quietly)

    def clear(self):
        self.text_snippets.clear()
        self._note_card_1 = CardItem(item_type="note", card_index=0)
        self._note_card_2 = CardItem(item_type="note", card_index=1)
        self._falling_notes.clear()
        live_screenshots = [it for it in self.screenshots if not it.falling]
        for n, it in enumerate(live_screenshots):
            delay_ms = int(n * 60)
            target_id = it.id
            is_quiet = n > 0
            QTimer.singleShot(delay_ms, lambda tid=target_id, q=is_quiet: self.discard(tid, quietly=q))
        self._rebuild_cards()
        self.save()
        self.items_changed.emit()

    def copy(self, item_id: str):
        item = self.get_item(item_id)
        if not item:
            return

        if item.is_note:
            if item.snippets:
                self.copy_snippet(item.snippets[0].id, item, 0)
            return

        if item.path and item.path.exists():
            from PyQt6.QtCore import QMimeData
            mime = QMimeData()
            mime.setUrls([QUrl.fromLocalFile(str(item.path))])
            mime.setText(str(item.path))
            img = QImage(str(item.path))
            if not img.isNull():
                mime.setImageData(img)

            setattr(QApplication.instance(), "_is_self_copy", True)
            QApplication.clipboard().setMimeData(mime)
            QTimer.singleShot(500, lambda: setattr(QApplication.instance(), "_is_self_copy", False))
            sound_player.play_tink()
            item.copied_time = time.time()
            item.nudge(3.0)
            self.item_copied.emit(item_id)

    def open(self, item_id: str):
        item = self.get_item(item_id)
        if not item:
            return
        if item.path and item.path.exists():
            try:
                os.startfile(str(item.path))
            except Exception as e:
                print(f"[Line] Error opening file: {e}")

    def markup(self, item_id: str):
        item = self.get_item(item_id)
        if item and not item.is_note and item.path and item.path.exists():
            markup_helper.edit(item.path, on_saved=self.reload_thumbnail)

    def reload_thumbnail(self, path: Path):
        for it in self.screenshots:
            if it.path == path and not it.falling:
                it.load_thumbnail()
                self.items_changed.emit()

    def reveal_in_explorer(self, item_id: str):
        item = self.get_item(item_id)
        if item and not item.is_note and item.path and item.path.exists():
            try:
                subprocess.Popen(f'explorer.exe /select,"{item.path}"')
            except Exception as e:
                print(f"[Line] Error revealing in explorer: {e}")

    def save_to_desktop(self, item_id: str):
        item = self.get_item(item_id)
        if not item or item.is_note:
            return
        desktop = Path.home() / "Desktop"
        if item.path and item.path.exists():
            target = self._unique_destination(desktop, item.path.name)
            try:
                shutil.move(str(item.path), str(target))
                self.drop(item_id, quietly=True)
            except Exception as e:
                print(f"[Line] Error moving to desktop: {e}")

    def _unique_destination(self, folder: Path, filename: str) -> Path:
        base = Path(filename).stem
        ext = Path(filename).suffix
        candidate = folder / filename
        n = 2
        while candidate.exists():
            candidate = folder / f"{base} ({n}){ext}"
            n += 1
        return candidate

    def trash(self, item_id: str, quietly: bool = False) -> bool:
        item = self.get_item(item_id)
        if not item or item.is_note or not item.path or not item.path.exists():
            return False

        success = send_to_recycle_bin(item.path)
        if success:
            if not quietly:
                sound_player.play_trash()
            self.drop(item_id, quietly=True)
            return True
        return False

    def is_in_inbox(self, item_id: str) -> bool:
        item = self.get_item(item_id)
        if not item or item.is_note or not item.path:
            return False
        inbox_dir = get_inbox_dir().resolve()
        try:
            return item.path.resolve().is_relative_to(inbox_dir)
        except AttributeError:
            return str(item.path.resolve()).startswith(str(inbox_dir))

    def prune(self):
        to_drop = []
        for it in self.screenshots:
            if not it.falling and it.path and not it.path.exists():
                to_drop.append(it.id)
        for tid in to_drop:
            self.drop(tid, quietly=True)

    def _schedule_gust(self):
        interval_ms = int(random.uniform(7.0, 16.0) * 1000)
        self._gust_timer.start(interval_ms)

    def _on_gust(self):
        if self.items and not self.dragging_id:
            gust_strength = random.uniform(1.8, 3.4)
            for it in self.items:
                if not it.falling:
                    delay = int(random.uniform(0, 300))
                    QTimer.singleShot(delay, lambda item=it, s=gust_strength: item.nudge(s))
        self._schedule_gust()

    def save(self):
        data = {
            "screenshots": [str(it.path) for it in self.screenshots if not it.falling and it.path],
            "snippets": [s.to_dict() for s in self.text_snippets]
        }
        config.set("stored_v2", data)

    def restore(self):
        data = config.get("stored_v2")
        if isinstance(data, dict):
            for path_str in data.get("screenshots", []):
                p = Path(path_str)
                if p.exists():
                    it = CardItem(path=p, item_type="screenshot")
                    if it.thumb_pixmap:
                        self.screenshots.append(it)
            for snip_dict in data.get("snippets", []):
                s = TextSnippet.from_dict(snip_dict)
                if s.text:
                    self.text_snippets.append(s)
        else:
            # Legacy string paths
            for p_str in config.stored_items:
                if isinstance(p_str, str):
                    p = Path(p_str)
                    if p.exists():
                        it = CardItem(path=p, item_type="screenshot")
                        if it.thumb_pixmap:
                            self.screenshots.append(it)

        max_screenshots = config.get("max_screenshots", MAX_SCREENSHOTS)
        self.screenshots = self.screenshots[:max_screenshots]
        self._rebuild_cards()
