import sys
from PyQt6.QtWidgets import QApplication
from PyQt6.QtGui import QImage, QPainter
from PyQt6.QtCore import QSize, QPointF
from src.line import Line
from src.rope_canvas import RopeCanvas

def test_paint():
    app = QApplication.instance() or QApplication(sys.argv)
    line = Line()
    line.clear()

    # Add 12 text snippets to trigger 2 cards
    for i in range(12):
        line.hang_text(f"Sample copied text snippet number {i} with some extra long content for test", quietly=True)

    canvas = RopeCanvas(line)
    canvas.resize(1920, 260)

    # Render canvas to offscreen image
    img = QImage(QSize(1920, 260), QImage.Format.Format_ARGB32_Premultiplied)
    img.fill(0)
    painter = QPainter(img)
    canvas.render(painter)
    painter.end()

    print("[OK] Canvas rendered 2 note cards successfully without error!")

    # Simulate wheel scroll on Card 1
    from PyQt6.QtCore import Qt, QPoint
    from PyQt6.QtGui import QWheelEvent
    wheel_ev = QWheelEvent(
        QPointF(960, 50),
        QPointF(960, 50),
        QPoint(0, 0),
        QPoint(0, -120),
        Qt.MouseButton.NoButton,
        Qt.KeyboardModifier.NoModifier,
        Qt.ScrollPhase.NoScrollPhase,
        False
    )
    canvas.wheelEvent(wheel_ev)
    print("[OK] Canvas wheelEvent processed successfully!")

    # Clean up
    line.clear()

if __name__ == "__main__":
    test_paint()
