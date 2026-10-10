import sys
import time
from pathlib import Path

root_dir = Path(__file__).resolve().parent
sys.path.insert(0, str(root_dir))

from PyQt6.QtWidgets import QApplication
from src.app import TendederoApp
from src.card_item import CardItem
from src.rope_canvas import get_scroll_bounds

def test_sticky_notes_feature():
    print("=== Testing Sticky Notes & Horizontal Scroll ===")

    app = QApplication(sys.argv)
    tendedero = TendederoApp()

    # Clear any previous items for testing
    tendedero.line.items.clear()

    # 1. Hang 5 different sticky notes
    sample_texts = [
        "https://github.com/alejandrobujan/tendedero",
        "Python 3.11 with PyQt6 and Win32 API",
        "会议纪要：下周一下午两点讨论新功能上线",
        "SELECT * FROM users WHERE active = 1;",
        "这是一段普通的测试备忘录内容，用于验证便签多行排版和省略号展示效果。"
    ]

    for t in sample_texts:
        item = tendedero.line.hang_text(t, quietly=True)
        assert item is not None
        assert item.is_text
        print(f"Added sticky note: {item.palette['name']} | Preview: {item.text[:25]}...")

    assert len(tendedero.line.items) == 5, f"Expected 5 items, got {len(tendedero.line.items)}"

    # 2. Verify reverse chronological order (latest is index 0)
    assert tendedero.line.items[0].text == sample_texts[-1]
    print("Reverse chronological order verified: latest item is at index 0!")

    # 3. Test Deduplication
    tendedero.line.hang_text(sample_texts[1], quietly=True)
    assert len(tendedero.line.items) == 5, "Deduplication failed: item count increased"
    assert tendedero.line.items[0].text == sample_texts[1], "Existing item not bumped to front"
    print("Deduplication verified: existing note bumped to front!")

    # 4. Test Single Click Copy
    note_id = tendedero.line.items[0].id
    tendedero.line.copy(note_id)
    assert tendedero.line.items[0].is_copied
    cb_text = app.clipboard().text()
    assert cb_text == sample_texts[1]
    print(f"Single click copy verified: '{cb_text}' in clipboard, is_copied badge active!")

    # 5. Test Scroll bounds calculation
    min_s, max_s = get_scroll_bounds(20, 1920.0)
    assert min_s < 0.0
    print(f"Horizontal scroll bounds for 20 items on 1920px: [{min_s:.1f}, {max_s:.1f}]")

    # 6. Test capacity trimming (add 20 more items)
    for i in range(20):
        tendedero.line.hang_text(f"Bulk note #{i}", quietly=True)

    assert tendedero.line.live_count <= 20, f"Live capacity exceeded: {tendedero.line.live_count}"
    print(f"Capacity cap verified: exactly {tendedero.line.live_count} live items on line!")

    # 7. Test serialization
    tendedero.line.save()
    serialized = tendedero.line.items[0].to_dict()
    assert serialized["type"] == "text"
    assert "text" in serialized
    print("Serialization verified!")

    print("\nALL STICKY NOTES TESTS PASSED!")
    tendedero._quit()

if __name__ == "__main__":
    test_sticky_notes_feature()
