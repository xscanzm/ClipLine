import os
import sys
import time
from pathlib import Path
from PIL import Image, ImageDraw

root_dir = Path(__file__).resolve().parent
sys.path.insert(0, str(root_dir))

from PyQt6.QtWidgets import QApplication
from src.app import TendederoApp
from src.card_item import CardItem
from src.line import Line
from src.sound_player import sound_player

def test_full_pipeline():
    print("Testing Tendedero Windows pipeline...")

    # Create dummy screenshot
    test_img_path = root_dir / "test_screenshot.png"
    img = Image.new("RGBA", (800, 600), (45, 120, 220, 255))
    draw = ImageDraw.Draw(img)
    draw.text((50, 50), "Hello Tendedero Windows!", fill=(255, 255, 255, 255))
    img.save(test_img_path)

    app = QApplication.instance() or QApplication(sys.argv)
    tendedero_app = TendederoApp()

    # Hang test image
    item = tendedero_app.line.hang(test_img_path, quietly=False)
    assert item is not None, "Item should be hung successfully"
    print(f"Card successfully hung: {item.id}, tilt={item.tilt:.2f} deg")

    # Verify thumbnail
    assert item.thumb_pixmap is not None, "Thumbnail pixmap should be created"
    print(f"Thumbnail dimensions: {item.thumb_pixmap.width()}x{item.thumb_pixmap.height()}")

    # Test copy
    tendedero_app.line.copy(item.id)
    assert item.is_copied, "Item should have is_copied set"
    print("Copy action verified!")

    # Test sound player
    sound_player.play_tink()
    sound_player.play_pop()
    print("Sound effects played successfully!")

    # Test drop
    tendedero_app.line.drop(item.id, quietly=False)
    assert item.falling, "Item should be falling"
    print("Drop action verified!")

    # Clean up dummy image
    if test_img_path.exists():
        test_img_path.unlink()

    print("All pipeline tests PASSED!")
    tendedero_app.panel.close()
    tendedero_app.tray.hide()

if __name__ == "__main__":
    test_full_pipeline()
