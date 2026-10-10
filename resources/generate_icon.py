from PIL import Image, ImageDraw
from pathlib import Path

out_dir = Path(r"D:\小项目\截图\tendedero-windows\resources")
out_dir.mkdir(parents=True, exist_ok=True)

size = 512
img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
draw = ImageDraw.Draw(img)

# Background rounded card (Dark slate / deep indigo glass)
# Radius 110
def draw_rounded_rect(draw, bbox, radius, fill, outline=None, width=1):
    draw.rounded_rectangle(bbox, radius=radius, fill=fill, outline=outline, width=width)

# Drop shadow for app icon
draw_rounded_rect(draw, (36, 44, 476, 484), 108, (0, 0, 0, 45))
draw_rounded_rect(draw, (32, 36, 480, 484), 108, (28, 32, 42, 255), outline=(255, 255, 255, 40), width=4)

# Draw subtle top specular light on icon
draw.arc((36, 38, 476, 260), start=180, end=0, fill=(255, 255, 255, 60), width=3)

# Clothesline rope (curved slightly across the top third)
# From (60, 160) to (452, 160) sagging to 195 in middle
rope_points = []
for x in range(50, 462, 4):
    f = (x - 50) / 412.0
    y = 155 + 4 * 28 * f * (1 - f)
    rope_points.append((x, y))

# Draw rope shadow then rope
for i in range(len(rope_points) - 1):
    p1 = (rope_points[i][0], rope_points[i][1] + 3)
    p2 = (rope_points[i+1][0], rope_points[i+1][1] + 3)
    draw.line([p1, p2], fill=(0, 0, 0, 120), width=5)

for i in range(len(rope_points) - 1):
    p1 = rope_points[i]
    p2 = rope_points[i+1]
    draw.line([p1, p2], fill=(190, 195, 205, 240), width=4)

# Clothespin 1 holding left photo (smaller)
# Left photo card:
# tilted -4 degrees
photo1 = Image.new("RGBA", (170, 210), (0, 0, 0, 0))
p1_draw = ImageDraw.Draw(photo1)
# White photo border
p1_draw.rounded_rectangle((0, 0, 169, 209), radius=16, fill=(245, 247, 250, 255), outline=(220, 225, 230, 255), width=2)
# Photo image content (sky/mountains)
p1_draw.rounded_rectangle((10, 10, 159, 150), radius=10, fill=(70, 130, 220, 255))
p1_draw.polygon([(10, 150), (60, 95), (110, 150)], fill=(45, 95, 175, 255))
p1_draw.polygon([(80, 150), (125, 110), (160, 150)], fill=(35, 75, 140, 255))
p1_draw.ellipse((120, 25, 145, 50), fill=(255, 225, 120, 255))
photo1_rot = photo1.rotate(6, expand=True, resample=Image.Resampling.BICUBIC)

# Right / Center photo card (Hero):
photo2 = Image.new("RGBA", (210, 250), (0, 0, 0, 0))
p2_draw = ImageDraw.Draw(photo2)
p2_draw.rounded_rectangle((0, 0, 209, 249), radius=20, fill=(255, 255, 255, 255), outline=(215, 220, 230, 255), width=2)
# Image content inside (sunset gradient)
p2_draw.rounded_rectangle((12, 12, 197, 185), radius=14, fill=(235, 105, 120, 255))
# Sunrise circle
p2_draw.ellipse((85, 60, 155, 130), fill=(255, 210, 100, 240))
# Wave/Landscape
p2_draw.polygon([(12, 185), (70, 140), (130, 185)], fill=(150, 60, 110, 255))
p2_draw.polygon([(90, 185), (150, 130), (197, 185)], fill=(100, 45, 95, 255))
photo2_rot = photo2.rotate(-3, expand=True, resample=Image.Resampling.BICUBIC)

# Paste photos onto icon with shadows
img.paste(photo1_rot, (95, 175), photo1_rot)
img.paste(photo2_rot, (215, 165), photo2_rot)

# Clips
def draw_clip(cx, cy):
    clip_w, clip_h = 16, 42
    bx = (cx - clip_w // 2, cy - 4, cx + clip_w // 2, cy + clip_h)
    draw.rounded_rectangle((bx[0]+1, bx[1]+3, bx[2]+1, bx[3]+3), radius=6, fill=(0, 0, 0, 90))
    draw.rounded_rectangle(bx, radius=6, fill=(225, 230, 238, 255), outline=(255, 255, 255, 220), width=2)
    # Clip slot
    draw.rounded_rectangle((cx - 4, cy + 10, cx + 4, cy + 14), radius=2, fill=(80, 85, 95, 255))

draw_clip(185, 172)
draw_clip(320, 170)

# Save high-res png
img.save(out_dir / "icon.png", format="PNG")

# Save multi-size ico
sizes = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]
img.save(out_dir / "icon.ico", format="ICO", sizes=sizes)
print("Icon generated successfully!")
