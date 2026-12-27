"""Render the 4-slide Rust Studio Instagram post (1080x1350 PNG).

Minimal black/white with one rust-orange accent. No external deps beyond Pillow.
Run: python make_slides.py
"""

from PIL import Image, ImageDraw, ImageFont

W, H = 1080, 1350
BG = (11, 11, 12)
WHITE = (255, 255, 255)
ORANGE = (196, 85, 45)

BOLD = "C:/Windows/Fonts/arialbd.ttf"
REG = "C:/Windows/Fonts/arial.ttf"


def bold(size):
    return ImageFont.truetype(BOLD, size)


def regular(size):
    return ImageFont.truetype(REG, size)


def base():
    img = Image.new("RGB", (W, H), BG)
    draw = ImageDraw.Draw(img)
    draw.rectangle([96, 96, 120, 120], fill=ORANGE)
    return img, draw


def center(draw, text, font, y):
    width = draw.textlength(text, font=font)
    draw.text(((W - width) / 2, y), text, font=font, fill=WHITE)


def save(img, name):
    img.save(f"D:/PROJECTS/ANDROID STUDIO RUST PORT/assets/marketing/instagram/{name}")
    print("wrote", name)


# 1 - cover
img, d = base()
d.rectangle([440, 520, 640, 522], fill=WHITE)
center(d, "Rust Studio", bold(118), 560)
center(d, "I D E", regular(34), 730)
save(img, "slide-1.png")

# 2 - written in Rust
img, d = base()
d.text((96, 520), "Written", font=bold(140), fill=WHITE)
d.text((96, 680), "in Rust", font=bold(140), fill=WHITE)
d.rectangle([96, 880, 296, 882], fill=WHITE)
d.text((96, 920), "Rust + egui", font=regular(36), fill=WHITE)
save(img, "slide-2.png")

# 3 - plugins are processes
img, d = base()
center(d, "Plugins are", bold(110), 540)
center(d, "processes", bold(110), 680)
d.rectangle([440, 850, 640, 852], fill=WHITE)
center(d, "LSP · DAP · CLI", regular(34), 890)
save(img, "slide-3.png")

# 4 - end card
img, d = base()
d.rectangle([526, 520, 554, 548], fill=ORANGE)
d.rectangle([440, 640, 640, 642], fill=WHITE)
center(d, "Rust Studio", bold(48), 1040)
save(img, "slide-4.png")
