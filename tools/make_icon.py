"""Generates assets/icon.ico (a small notepad). Run: python tools/make_icon.py"""
from PIL import Image, ImageDraw

S = 1024  # supersampled canvas


def draw() -> Image.Image:
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    # Page with a vertical blue gradient, clipped to a rounded rectangle.
    grad = Image.new("RGBA", (S, S))
    gp = grad.load()
    top, bot = (96, 205, 255), (24, 120, 220)
    for y in range(S):
        t = y / (S - 1)
        c = tuple(int(top[i] + (bot[i] - top[i]) * t) for i in range(3)) + (255,)
        for x in range(S):
            gp[x, y] = c
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle((150, 150, S - 150, S - 70), radius=110, fill=255)
    img.paste(grad, (0, 0), mask)
    d = ImageDraw.Draw(img)
    # Text lines.
    for i, w in enumerate((560, 560, 560, 360)):
        y = 420 + i * 118
        d.rounded_rectangle((250, y, 250 + w, y + 54), radius=27, fill=(255, 255, 255, 235))
    # Binding rings.
    for i in range(4):
        x = 270 + i * 160
        d.rounded_rectangle((x, 90, x + 76, 250), radius=38, fill=(16, 70, 140, 255))
        d.rounded_rectangle((x + 20, 110, x + 56, 200), radius=18, fill=(190, 230, 255, 255))
    return img


if __name__ == "__main__":
    big = draw()
    sizes = [16, 24, 32, 48, 64, 128, 256]
    imgs = [big.resize((s, s), Image.LANCZOS) for s in sizes]
    imgs[-1].save("assets/icon.ico", format="ICO", sizes=[(s, s) for s in sizes], append_images=imgs[:-1])
    big.resize((256, 256), Image.LANCZOS).save("assets/icon.png")
    print("ok")
