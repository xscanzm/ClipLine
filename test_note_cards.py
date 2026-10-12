import sys
from PyQt6.QtWidgets import QApplication
from PyQt6.QtCore import QPointF, QRectF
from src.line import Line, PAGE_CAPACITY, MAX_TEXT_SNIPPETS
from src.card_item import CardItem, TextSnippet, ROW_HEIGHT, HEADER_HEIGHT

def test_note_cards_flow():
    app = QApplication.instance() or QApplication(sys.argv)
    line = Line()
    line.screenshots.clear()
    line.text_snippets.clear()
    line._rebuild_cards()

    print("[Test] Initial state: items =", len(line.items))
    assert len(line.items) == 0, "Initial items should be empty"

    # 1. Add 1 text snippet
    c1 = line.hang_text("Snippet 1", quietly=True)
    assert len(line.items) == 1, "Should have 1 card"
    assert line.items[0].is_note, "Card should be note"
    assert len(line.items[0].snippets) == 1, "Card 1 should have 1 snippet"
    print("[OK] 1 snippet -> 1 note card with 1 item passed")

    # 2. Add up to 10 snippets
    for i in range(2, 11):
        line.hang_text(f"Snippet {i}", quietly=True)
    assert len(line.text_snippets) == 10
    assert len(line.items) == 1, "10 snippets should still be exactly 1 card"
    assert len(line.items[0].snippets) == 10, "Card 1 should contain 10 snippets"
    assert line.items[0].snippets[0].text == "Snippet 10", "Latest snippet should be at index 0"
    print("[OK] 10 snippets -> 1 note card with 10 items passed")

    # 3. Add 11th snippet -> Should create 2nd card
    line.hang_text("Snippet 11", quietly=True)
    assert len(line.text_snippets) == 11
    assert len(line.items) == 2, "11 snippets should create 2 cards"
    assert line.items[0].card_index == 0
    assert len(line.items[0].snippets) == 10, "Card 1 should have 10 snippets"
    assert line.items[1].card_index == 1
    assert len(line.items[1].snippets) == 1, "Card 2 should have 1 snippet"
    assert line.items[0].snippets[0].text == "Snippet 11"
    print("[OK] 11 snippets -> 2 note cards (10 + 1) passed")

    # 4. Add up to 20 snippets -> Max 2 cards, 10 + 10
    for i in range(12, 21):
        line.hang_text(f"Snippet {i}", quietly=True)
    assert len(line.text_snippets) == 20
    assert len(line.items) == 2, "20 snippets should be 2 cards"
    assert len(line.items[0].snippets) == 10, "Card 1 has 10"
    assert len(line.items[1].snippets) == 10, "Card 2 has 10"
    print("[OK] 20 snippets -> 2 note cards (10 + 10) passed")

    # 5. Add 21st snippet -> Max 20 snippets total
    line.hang_text("Snippet 21", quietly=True)
    assert len(line.text_snippets) == 20, "Should clamp to max 20 snippets"
    assert len(line.items) == 2, "Still 2 cards"
    assert line.items[0].snippets[0].text == "Snippet 21"
    print("[OK] 21 snippets -> clamped to 20 snippets across 2 cards passed")

    # 6. Deduplication test
    line.hang_text("Snippet 5", quietly=True)
    assert len(line.text_snippets) == 20
    assert line.items[0].snippets[0].text == "Snippet 5", "Existing text should move to index 0"
    print("[OK] Deduplication and move-to-top passed")

    # 7. Dynamic height test on note card (1..5 items = 144px, 6..10 items = 144 + (n-5)*22)
    card = line.items[0]
    assert len(card.snippets) == 10
    assert card.card_h == 254.0, f"10 snippets should have height 254.0, got {card.card_h}"
    assert card.max_scroll_y == 0.0, f"10 snippets dynamically fits viewport without scrolling, got {card.max_scroll_y}"
    print("[OK] Note card dynamic height 254px and 0 max_scroll_y for 10 items passed")

    # 8. Hit testing test
    card.scroll_y = 0.0
    card.target_scroll_y = 0.0
    card_rect = QRectF(100.0, 50.0, card.card_w, card.card_h)
    list_rect = card.get_list_rect(card_rect)
    # Row 0 point (middle of row 0)
    pt_row0 = QPointF(list_rect.left() + 50.0, list_rect.top() + 10.0)
    row_idx, is_del = card.hit_test_row(pt_row0, card_rect)
    assert row_idx == 0 and not is_del, f"Hit test row 0 failed, got {row_idx}, {is_del}"
    # Delete button on row 0 (right edge)
    pt_del0 = QPointF(list_rect.right() - 15.0, list_rect.top() + 10.0)
    row_idx, is_del = card.hit_test_row(pt_del0, card_rect)
    assert row_idx == 0 and is_del, f"Hit test row 0 delete failed, got {row_idx}, {is_del}"
    print("[OK] Row hit testing and delete button hit testing passed")

    # 9. Copy snippet test
    snip_to_copy = card.snippets[0]
    line.copy_snippet(snip_to_copy.id, card, 0)
    assert card.copied_row_idx == 0
    assert card.is_row_copied
    print("[OK] Copy snippet feedback badge passed")

    # 10. Delete snippets until 10 remain -> Card 2 automatically collapses
    while len(line.text_snippets) > 10:
        line.remove_snippet(line.text_snippets[-1].id)
    assert len(line.text_snippets) == 10
    assert len(line.items) == 1, "When 10 items remain, Card 2 should collapse to 1 card"
    print("[OK] Dynamic card collapse (Card 2 collapses when <=10 items) passed")

    # 11. Test Note Card in center when only text snippets exist
    from src.rope_canvas import get_card_positions
    pos = get_card_positions(line.items, 1920.0)
    assert len(pos) == 1
    # When text-only, single note card center should be exactly in middle (width / 2 = 960)
    assert abs(pos[0] - 960.0) < 1.0, f"Expected note card in middle (960.0), got {pos[0]}"
    print("[OK] Note card dynamically centered in middle when text-only passed")

    # 12. Test Screenshot limit (MAX_SCREENSHOTS = 10) & Note Card on the right of screenshots
    from PIL import Image
    from pathlib import Path
    dummy_imgs = []
    for s in range(15):
        p = Path(f"test_shot_{s}.png")
        img = Image.new("RGB", (100, 100), (s * 15, 100, 150))
        img.save(p)
        dummy_imgs.append(p)
        line.hang(p, quietly=True)

    assert len(line.screenshots) == 10, f"Expected 10 screenshots max, got {len(line.screenshots)}"
    # Verify items: 10 screenshots on left + 1 note card on right = 11 items
    assert len(line.items) == 11
    assert not line.items[0].is_note, "Items on left must be screenshots"
    assert line.items[-1].is_note, "Items on right must be note card"

    # Verify positions: Note card is to the right of all screenshots
    pos_with_shots = get_card_positions(line.items, 1920.0)
    assert pos_with_shots[-1] > pos_with_shots[-2], f"Note card should be to the right of screenshots: {pos_with_shots[-1]} vs {pos_with_shots[-2]}"
    print("[OK] Screenshot limit of 10 and Note Card dynamically to the right of screenshots passed!")

    # Clean up dummy images
    for p in dummy_imgs:
        if p.exists():
            p.unlink()

    # Clean up test
    line.screenshots.clear()
    line.clear()
    assert len(line.items) == 0
    print("\n[SUCCESS] ALL NOTE CARD & SCREENSHOT LIMIT UNIT TESTS PASSED SUCCESSFULLY!")

def test_note_card_drop_and_recovery():
    """Verify that dropping card 1 transfers remaining snippets to a new card 1,
    and dropping all cards allows subsequent copied text to display normally."""
    app = QApplication.instance() or QApplication(sys.argv)
    line = Line()
    line.clear()

    # 1. Add 15 text snippets -> 2 cards (Card 1 has 10, Card 2 has 5)
    for i in range(1, 16):
        line.hang_text(f"Snippet {i}", quietly=True)
    assert len(line.text_snippets) == 15
    active_cards = [item for item in line.items if not item.falling]
    assert len(active_cards) == 2
    old_card_1 = line._note_card_1
    old_card_2 = line._note_card_2
    assert len(old_card_1.snippets) == 10
    assert len(old_card_2.snippets) == 5

    # 2. Drop Card 1
    line.drop(old_card_1)
    # The old card 1 should be falling and in _falling_notes
    assert old_card_1.falling is True
    assert old_card_1 in line._falling_notes
    # Remaining 5 snippets should now belong to the new card 1!
    assert len(line.text_snippets) == 5
    new_card_1 = line._note_card_1
    assert new_card_1 is not old_card_1
    assert new_card_1.falling is False
    assert len(new_card_1.snippets) == 5
    # Card 2 should now be empty and inactive
    assert len(line._note_card_2.snippets) == 0

    active_cards = [item for item in line.items if not item.falling]
    assert len(active_cards) == 1
    assert active_cards[0] is new_card_1
    print("[OK] Dropping Card 1 transferred Card 2 snippets to newly resurrected Card 1 passed")

    # 3. Drop the new Card 1 (closing all cards)
    line.drop(new_card_1)
    assert new_card_1.falling is True
    assert new_card_1 in line._falling_notes
    assert len(line.text_snippets) == 0
    active_cards = [item for item in line.items if not item.falling]
    assert len(active_cards) == 0
    print("[OK] Dropping remaining Card 1 cleared all text snippets passed")

    # 4. Copy new text -> Should immediately display a fresh, visible Card 1!
    resurrected = line.hang_text("Resurrected Snippet", quietly=True)
    assert resurrected is not None
    assert resurrected.falling is False
    assert not resurrected.snippets == []
    assert resurrected.snippets[0].text == "Resurrected Snippet"
    active_cards = [item for item in line.items if not item.falling]
    assert len(active_cards) == 1
    assert active_cards[0].snippets[0].text == "Resurrected Snippet"
    print("[OK] Copying new text after dropping all cards successfully resurrects visible note card passed")

    # 5. Test finalize falling note cleanup
    assert len(line._falling_notes) >= 2
    for fc in list(line._falling_notes):
        line._finalize_falling_note(fc)
    assert len(line._falling_notes) == 0
    assert len(line.items) == 1
    assert line.items[0] is line._note_card_1

    line.clear()
    print("[SUCCESS] NOTE CARD DROP AND RECOVERY TEST PASSED!")

if __name__ == "__main__":
    test_note_cards_flow()
    test_note_card_drop_and_recovery()
