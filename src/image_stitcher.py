import tempfile
import time
from pathlib import Path
from typing import List, Optional
from PIL import Image, ImageDraw, ImageOps
from PyQt6.QtCore import QUrl
from PyQt6.QtGui import QImage
from PyQt6.QtWidgets import QApplication

def stitch_images_vertically(
    image_paths: List[Path],
    target_width: int = 1080,
    gap: int = 20,
    padding: int = 24,
    corner_radius: int = 12,
    bg_color: tuple = (248, 250, 252)
) -> Optional[Image.Image]:
    """
    Stitches multiple screenshots vertically into a clean, modern long image
    with rounded corners, subtle shadows/borders, and balanced margins.
    """
    valid_paths = [Path(p) for p in image_paths if Path(p).exists()]
    if not valid_paths:
        return None

    loaded_images = []
    for p in valid_paths:
        try:
            im = Image.open(p).convert("RGBA")
            loaded_images.append(im)
        except Exception as e:
            print(f"[ImageStitcher] Failed to load {p}: {e}")

    if not loaded_images:
        return None

    # Calculate resized dimensions for each image to match inner width
    inner_width = target_width - padding * 2
    resized_images = []
    total_inner_height = 0

    for im in loaded_images:
        w, h = im.size
        if w > 0:
            scale = inner_width / float(w)
            new_h = max(1, int(h * scale))
        else:
            new_h = 100
        
        # High-quality resize
        resized = im.resize((inner_width, new_h), Image.Resampling.LANCZOS)

        # Apply rounded corners mask
        if corner_radius > 0:
            mask = Image.new("L", (inner_width, new_h), 0)
            draw_mask = ImageDraw.Draw(mask)
            draw_mask.rounded_rectangle((0, 0, inner_width - 1, new_h - 1), corner_radius, fill=255)
            
            # Create a card with rounded border
            card = Image.new("RGBA", (inner_width, new_h), (0, 0, 0, 0))
            card.paste(resized, (0, 0), mask)
            
            # Subtle border around each picture
            draw_card = ImageDraw.Draw(card)
            draw_card.rounded_rectangle((0, 0, inner_width - 1, new_h - 1), corner_radius, outline=(218, 224, 233, 200), width=1)
            resized_images.append(card)
        else:
            resized_images.append(resized)

        total_inner_height += new_h

    total_inner_height += gap * (len(resized_images) - 1)
    canvas_height = total_inner_height + padding * 2

    # Create composite canvas
    canvas = Image.new("RGB", (target_width, canvas_height), bg_color)

    # Paste each card
    curr_y = padding
    for card in resized_images:
        canvas.paste(card, (padding, curr_y), card)
        curr_y += card.size[1] + gap

    return canvas

def copy_stitched_image_to_clipboard(image_paths: List[Path]) -> bool:
    """Stitches images and copies the result as an image and file URL to the clipboard."""
    stitched = stitch_images_vertically(image_paths)
    if not stitched:
        return False

    # Save to a temporary file for file drop / URL support
    tmp_dir = Path(tempfile.gettempdir()) / "ClipLine"
    tmp_dir.mkdir(parents=True, exist_ok=True)
    out_path = tmp_dir / f"ClipLine_stitch_{int(time.time() * 1000)}.png"
    stitched.save(out_path, format="PNG")

    # Convert PIL Image to QImage
    data = stitched.convert("RGBA").tobytes("raw", "RGBA")
    qimg = QImage(data, stitched.width, stitched.height, QImage.Format.Format_RGBA8888)

    from PyQt6.QtCore import QMimeData
    mime = QMimeData()
    mime.setImageData(qimg)
    mime.setUrls([QUrl.fromLocalFile(str(out_path))])
    mime.setText(str(out_path))

    setattr(QApplication.instance(), "_is_self_copy", True)
    QApplication.clipboard().setMimeData(mime)
    from PyQt6.QtCore import QTimer
    QTimer.singleShot(500, lambda: setattr(QApplication.instance(), "_is_self_copy", False))

    return True
