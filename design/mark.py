# /// script
# requires-python = ">=3.12"
# dependencies = ["pillow>=11"]
# ///
"""The product mark, and every icon file derived from it: `uv run design/mark.py`.

One disc on the felt, split along the diagonal that faces the light: the top-left half white,
the other half black, the two sides of every move. Colors come from tokens.json.
"""
import json
import math
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
board = json.loads((ROOT / "design/tokens.json").read_text(encoding="utf-8"))["board"]
FELT_LIT, FELT_SHADE = board["light"]["feltLit"], board["light"]["feltShade"]
WHITE, BLACK = board["disc"]["white"]["mid"], board["disc"]["black"]["mid"]
SHADOW_ALPHA = 0.28

# Geometry as fractions of the canvas. A tile is the mark on its own (favicon, Windows icon);
# a launcher icon is masked by the system, so its disc sits inside Android's 66/108 safe zone.
TILE = {"radius": 0.31, "corner": 0.225, "drop": 0.03}
LAUNCHER = {"radius": 20 / 108, "corner": 0.0, "drop": 0.03}


def halves(cx, cy, r):
    """SVG path data of the white and the black half, split along the light-facing diagonal."""
    d = r / math.sqrt(2)
    a, b = f"{cx + d:.3f},{cy - d:.3f}", f"{cx - d:.3f},{cy + d:.3f}"
    return f"M{a} A{r:.3f},{r:.3f} 0 0,0 {b} Z", f"M{a} A{r:.3f},{r:.3f} 0 0,1 {b} Z"


def circle(cx, cy, r):
    return f"M{cx - r:.3f},{cy:.3f} a{r:.3f},{r:.3f} 0 1,0 {2 * r:.3f},0 a{r:.3f},{r:.3f} 0 1,0 {-2 * r:.3f},0 Z"


def svg(size, g):
    r, c = g["radius"] * size, size / 2
    white, black = halves(c, c, r)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}">'
        f'<defs><linearGradient id="f" x1="0" y1="0" x2="1" y2="1">'
        f'<stop offset="0" stop-color="{FELT_LIT}"/><stop offset="1" stop-color="{FELT_SHADE}"/></linearGradient></defs>'
        f'<rect width="{size}" height="{size}" rx="{g["corner"] * size:g}" fill="url(#f)"/>'
        f'<path d="{circle(c, c + g["drop"] * size, r)}" fill="#000" fill-opacity="{SHADOW_ALPHA}"/>'
        f'<path d="{white}" fill="{WHITE}"/><path d="{black}" fill="{BLACK}"/></svg>\n'
    )


def raster(size, g, scale=8):
    """The mark drawn at `size` pixels, supersampled."""
    s = size * scale
    down = Image.linear_gradient("L").resize((s, s))
    felt = Image.blend(down, down.transpose(Image.Transpose.TRANSPOSE), 0.5)  # (x + y) / 2
    lit, shade = Image.new("RGB", (s, s), FELT_LIT), Image.new("RGB", (s, s), FELT_SHADE)
    tile = Image.composite(shade, lit, felt).convert("RGBA")
    mask = Image.new("L", (s, s), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, s - 1, s - 1), radius=g["corner"] * s, fill=255)
    out = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    out.paste(tile, mask=mask)
    r, c, drop = g["radius"] * s, s / 2, g["drop"] * s
    shadow = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    ImageDraw.Draw(shadow).ellipse((c - r, c - r + drop, c + r, c + r + drop), fill=(0, 0, 0, round(255 * SHADOW_ALPHA)))
    out = Image.alpha_composite(out, shadow)
    draw = ImageDraw.Draw(out)
    box = (c - r, c - r, c + r, c + r)
    draw.pieslice(box, 135, 315, fill=WHITE)
    draw.pieslice(box, 315, 495, fill=BLACK)
    return out.resize((size, size), Image.Resampling.LANCZOS)


def vector(body, size=108):
    return (
        '<vector xmlns:android="http://schemas.android.com/apk/res/android" '
        'xmlns:aapt="http://schemas.android.com/aapt" '
        f'android:width="{size}dp" android:height="{size}dp" '
        f'android:viewportWidth="{size}" android:viewportHeight="{size}">\n{body}</vector>\n'
    )


def android(res):
    n, g = 108, LAUNCHER
    r, c = g["radius"] * n, n / 2
    white, black = halves(c, c, r)
    background = vector(
        f'    <path android:pathData="M0,0h{n}v{n}h-{n}z">\n'
        '        <aapt:attr name="android:fillColor">\n'
        f'            <gradient android:type="linear" android:startX="0" android:startY="0" android:endX="{n}" android:endY="{n}" '
        f'android:startColor="{FELT_LIT}" android:endColor="{FELT_SHADE}"/>\n'
        "        </aapt:attr>\n    </path>\n"
    )
    foreground = vector(
        f'    <path android:fillColor="#000000" android:fillAlpha="{SHADOW_ALPHA}" android:pathData="{circle(c, c + g["drop"] * n, r)}"/>\n'
        f'    <path android:fillColor="{WHITE}" android:pathData="{white}"/>\n'
        f'    <path android:fillColor="{BLACK}" android:pathData="{black}"/>\n'
    )
    # Themed icons keep only the shape: the white half filled, the disc's outline around it.
    monochrome = vector(
        f'    <path android:fillColor="#FFFFFF" android:pathData="{white}"/>\n'
        f'    <path android:strokeColor="#FFFFFF" android:strokeWidth="3" android:pathData="{circle(c, c, r - 1.5)}"/>\n'
    )
    adaptive = (
        '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
        '    <background android:drawable="@drawable/ic_launcher_background"/>\n'
        '    <foreground android:drawable="@drawable/ic_launcher_foreground"/>\n'
        '    <monochrome android:drawable="@drawable/ic_launcher_monochrome"/>\n'
        "</adaptive-icon>\n"
    )
    for name, text in [
        ("drawable/ic_launcher_background.xml", background),
        ("drawable/ic_launcher_foreground.xml", foreground),
        ("drawable/ic_launcher_monochrome.xml", monochrome),
        ("mipmap-anydpi-v26/ic_launcher.xml", adaptive),
    ]:
        write(res / name, text)


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.replace("\n", "\r\n").encode())


def main():
    write(ROOT / "design/mark.svg", svg(512, TILE))
    write(ROOT / "web/public/favicon.svg", svg(512, TILE))
    raster(32, TILE).save(ROOT / "web/public/favicon-32.png")
    # Apple masks the touch icon itself: full bleed.
    raster(180, {**TILE, "corner": 0.0}).save(ROOT / "web/public/apple-touch-icon.png")
    sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
    images = [raster(s, TILE) for s in sizes]
    images[-1].save(ROOT / "windows/Assets/Verum.ico", sizes=[(s, s) for s in sizes], append_images=images[:-1])
    android(ROOT / "android/app/src/main/res")


if __name__ == "__main__":
    main()
