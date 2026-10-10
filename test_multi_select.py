import sys
from pathlib import Path
from PIL import Image
from PyQt6.QtWidgets import QApplication
from PyQt6.QtCore import QPointF, Qt
from PyQt6.QtGui import QMouseEvent

from src.line import Line
from src.card_item import CardItem, TextSnippet
from src.rope_canvas import RopeCanvas
from src.image_stitcher import stitch_images_vertically, copy_stitched_image_to_clipboard

def test_multi_select_and_stitch():
    app = QApplication.instance() or QApplication(sys.argv)
    line = Line()
    line.screenshots.clear()
    line.text_snippets.clear()
    line._rebuild_cards()

    # 1. Test Note Multi-selection & Copy
    line.hang_text("Alpha Text", quietly=True)
    line.hang_text("Beta Text", quietly=True)
    line.hang_text("Gamma Text", quietly=True)
    assert len(line.items) == 1
    note_card = line.items[0]
    assert len(note_card.snippets) == 3

    # Toggle selection on row 0 and row 2
    snip0 = note_card.snippets[0]
    snip2 = note_card.snippets[2]
    note_card.toggle_select_snippet(snip0.id)
    note_card.toggle_select_snippet(snip2.id)
    assert len(note_card.selected_snippet_ids) == 2

    # Copy selected snippets (combined with newline)
    count = line.copy_selected_snippets(note_card)
    assert count == 2
    assert len(note_card.selected_snippet_ids) == 0, "Should clear selection after copying"
    print("[OK] Note multi-select and combine with newline copy passed!")

    # Test select all and range selection
    note_card.select_all_snippets()
    assert len(note_card.selected_snippet_ids) == 3
    note_card.clear_snippet_selection()
    assert len(note_card.selected_snippet_ids) == 0

    note_card.select_range_snippets(0, 1)
    assert len(note_card.selected_snippet_ids) == 2
    note_card.clear_snippet_selection()
    print("[OK] Note select all, clear, and range selection passed!")

    # 2. Test Screenshot Multi-selection & Stitched Image
    # Create 3 dummy test images
    dummy_paths = []
    for i in range(3):
        p = Path(f"dummy_shot_{i}.png")
        im = Image.new("RGB", (200, 120), (50 + i * 40, 100 + i * 20, 180))
        im.save(p)
        dummy_paths.append(p)
        line.hang(p, quietly=True)

    assert len(line.screenshots) == 3
    # Select shot 0 and shot 1
    line.screenshots[0].selected = True
    line.screenshots[1].selected = True
    selected_shots = line.get_selected_screenshots()
    assert len(selected_shots) == 2

    # Test Image Stitcher function directly
    stitched = stitch_images_vertically(dummy_paths)
    assert stitched is not None
    assert stitched.width == 1080
    assert stitched.height > 200
    print("[OK] Image stitcher vertically produced canvas passed!")

    # Test copy_selected_screenshots (native multi-file drop)
    copied_count = line.copy_selected_screenshots()
    assert copied_count == 2
    assert len(line.get_selected_screenshots()) == 0, "Selected status should be cleared after copy"
    print("[OK] Screenshot multi-select copy passed!")

    # Test stitch_and_copy_selected_screenshots
    line.screenshots[0].selected = True
    line.screenshots[2].selected = True
    stitch_success = line.stitch_and_copy_selected_screenshots()
    assert stitch_success is True
    assert len(line.get_selected_screenshots()) == 0
    print("[OK] Screenshot stitch and copy to clipboard passed!")

    # 3. Test Canvas Hit Testing on Floating Capsule
    canvas = RopeCanvas(line)
    canvas.resize(1920, 360)
    # When 2 screenshots selected
    line.screenshots[0].selected = True
    line.screenshots[1].selected = True
    tot, cp, st, cl = canvas.get_shot_capsule_rects(1920.0)
    assert tot.isValid()
    assert cp.isValid()
    assert st.isValid()
    assert cl.isValid()

    # Hit test on copy button
    pt_cp = QPointF(cp.center().x(), cp.center().y())
    it, part, _, _ = canvas.hit_test_card_and_row(pt_cp)
    assert part == "shot_capsule_copy"

    # Hit test on stitch button
    pt_st = QPointF(st.center().x(), st.center().y())
    it, part, _, _ = canvas.hit_test_card_and_row(pt_st)
    assert part == "shot_capsule_stitch"

    # Hit test on close button
    pt_cl = QPointF(cl.center().x(), cl.center().y())
    it, part, _, _ = canvas.hit_test_card_and_row(pt_cl)
    assert part == "shot_capsule_close"
    print("[OK] Canvas capsule hit testing passed!")

    # Clean up dummy images
    for p in dummy_paths:
        if p.exists():
            p.unlink()
    line.clear_all_selections()
    line.clear()
    print("\n[SUCCESS] ALL MULTI-SELECT & IMAGE STITCH TESTS PASSED SUCCESSFULLY!")

if __name__ == "__main__":
    test_multi_select_and_stitch()
