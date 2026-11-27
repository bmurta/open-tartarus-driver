# Generates the Tartarus driver icon (original design): a dark rounded tile
# with a 3x3 keypad grid; the top-middle key and a round "thumb pad" in the
# bottom-right cell are lit with a teal->blue gradient.
# Regenerates assets/icon.ico (+ icon_preview.png) — needs Pillow (pip install pillow).
# Usage (from tartarus_driver/): python assets/make_icon.py assets
# assets/icon.svg is the same design drawn by hand for configui's favicon;
# keep the two in sync if you change the colors or layout.
import sys
from PIL import Image, ImageDraw
out = sys.argv[1]

BG_TOP, BG_BOT = (44, 54, 70), (14, 18, 25)
EDGE = (70, 84, 104)
KEY = (214, 221, 231)
AC1, AC2 = (74, 240, 184), (31, 162, 255)  # accent gradient (teal -> blue)
F = 8  # supersampling factor

# Per-size layout (pixels): key size k, gap g. Hand-picked so every key edge
# lands on a whole pixel at small tray sizes.
LAYOUT = {16: (3, 1), 20: (4, 1), 24: (4, 2), 32: (6, 2), 40: (7, 3), 48: (9, 3), 64: (12, 3), 256: (44, 14)}

def lerp(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))

def gradient(size, c1, c2, diagonal):
    g = Image.new("RGB", (size, size))
    px = g.load()
    for y in range(size):
        for x in range(size):
            t = ((x + y) / (2 * (size - 1))) if diagonal else (y / (size - 1))
            px[x, y] = lerp(c1, c2, t)
    return g

def render(S):
    k, g = LAYOUT[S]
    grid = 3 * k + 2 * g
    o = (S - grid) // 2  # top-left of the grid, whole pixels
    W = S * F
    img = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    # Background tile with a subtle 1px edge (so it reads on dark taskbars).
    r_bg = max(2, round(S * 0.22)) * F
    tile = Image.new("L", (W, W), 0)
    ImageDraw.Draw(tile).rounded_rectangle([0, 0, W - 1, W - 1], radius=r_bg, fill=255)
    edge_rgb = Image.new("RGB", (W, W), EDGE)
    img.paste(edge_rgb, (0, 0), tile)
    inner = Image.new("L", (W, W), 0)
    e = F  # 1 output pixel
    ImageDraw.Draw(inner).rounded_rectangle([e, e, W - 1 - e, W - 1 - e], radius=max(F, r_bg - e), fill=255)
    img.paste(gradient(W, BG_TOP, BG_BOT, diagonal=False), (0, 0), inner)
    # Keys.
    keys = Image.new("L", (W, W), 0)
    accent = Image.new("L", (W, W), 0)
    dk, da = ImageDraw.Draw(keys), ImageDraw.Draw(accent)
    r_key = 0 if k <= 3 else max(1, round(k * 0.22))
    for row in range(3):
        for col in range(3):
            x0, y0 = (o + col * (k + g)) * F, (o + row * (k + g)) * F
            x1, y1 = x0 + k * F - 1, y0 + k * F - 1
            if (row, col) == (2, 2):  # thumb pad: a circle in the bottom-right cell
                pad = 0 if k <= 4 else F * max(0, round(k * 0.04))
                da.ellipse([x0 + pad, y0 + pad, x1 - pad, y1 - pad], fill=255)
            elif (row, col) == (0, 1):  # lit key (top middle)
                da.rounded_rectangle([x0, y0, x1, y1], radius=r_key * F, fill=255)
            else:
                dk.rounded_rectangle([x0, y0, x1, y1], radius=r_key * F, fill=255)
    img.paste(Image.new("RGB", (W, W), KEY), (0, 0), keys)
    img.paste(gradient(W, AC1, AC2, diagonal=True), (0, 0), accent)
    return img.resize((S, S), Image.LANCZOS)

frames = {S: render(S) for S in LAYOUT}
frames[256].save(f"{out}/icon.ico", format="ICO", sizes=[(s, s) for s in LAYOUT],
                 append_images=[frames[s] for s in LAYOUT if s != 256])
# Preview sheet: each size at 1x plus 16/32 enlarged 8x/4x (nearest) on light & dark strips.
sheet = Image.new("RGBA", (900, 420), (0, 0, 0, 0))
d = ImageDraw.Draw(sheet)
d.rectangle([0, 0, 900, 210], fill=(32, 32, 32)); d.rectangle([0, 210, 900, 420], fill=(243, 243, 243))
for band, y in ((0, 20), (1, 230)):
    x = 20
    for s in (16, 20, 24, 32, 48, 64):
        sheet.alpha_composite(frames[s], (x, y)); x += s + 20
    sheet.alpha_composite(frames[16].resize((128, 128), Image.NEAREST), (x, y)); x += 148
    sheet.alpha_composite(frames[32].resize((128, 128), Image.NEAREST), (x, y)); x += 148
    sheet.alpha_composite(frames[256].resize((160, 160), Image.LANCZOS), (x, y))
sheet.save(f"{out}/icon_preview.png")
print("ok", sorted(LAYOUT))
