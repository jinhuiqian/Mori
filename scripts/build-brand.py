# SPDX-License-Identifier: GPL-3.0-only
"""Rebuild the Mori obsidian emerald-glance brand icon across Windows and Android. Requires Pillow."""
from __future__ import annotations
import io
import json
import math
from pathlib import Path
import struct
from PIL import Image, ImageChops, ImageDraw, ImageFilter, PngImagePlugin

ROOT = Path(__file__).resolve().parents[1]
ORIGIN = "Mori flagship brand mark: matte charcoal-obsidian squircle with cool emerald-silver bottom edge reflection and living upward-right glancing OLED white capsule eyes."
EXPORTS: list[str] = []

# Canonical eye geometry in 0..100 coordinates (living curious upward-right glance)
LEFT_EYE = (34.8, 35.0, 46.8, 60.4)    # cx=40.8, cy=47.7, w=12.0, h=25.4
RIGHT_EYE = (59.2, 31.4, 72.2, 60.0)   # cx=65.7, cy=45.7, w=13.0, h=28.6
SMALL_LEFT_EYE = (33.0, 33.2, 47.2, 62.2)
SMALL_RIGHT_EYE = (57.8, 29.4, 73.0, 61.8)


def write(path: str, text: str):
    file = ROOT / path
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(text + "\n", encoding="utf-8", newline="\n")
    EXPORTS.append(path)


def capsule_svg(box, fill="#FFFFFF"):
    x0, y0, x1, y1 = box
    w, h = x1 - x0, y1 - y0
    r = w / 2.0
    return f'<rect x="{x0:.2f}" y="{y0:.2f}" width="{w:.2f}" height="{h:.2f}" rx="{r:.2f}" ry="{r:.2f}" fill="{fill}"/>'


def capsule_android_path(box):
    x0, y0, x1, y1 = box
    w = x1 - x0
    r = w / 2.0
    cy0 = y0 + r
    cy1 = y1 - r
    return (
        f"M {x0:.2f},{cy0:.2f} "
        f"A {r:.2f},{r:.2f} 0 0 1 {x1:.2f},{cy0:.2f} "
        f"L {x1:.2f},{cy1:.2f} "
        f"A {r:.2f},{r:.2f} 0 0 1 {x0:.2f},{cy1:.2f} Z"
    )


def svg(mark_only=False, mono=None):
    eyes = capsule_svg(LEFT_EYE, mono or "#FFFFFF") + capsule_svg(RIGHT_EYE, mono or "#FFFFFF")
    if mark_only and mono:
        return (
            '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">'
            f"<title>Mori</title><desc>{ORIGIN}</desc>{eyes}</svg>"
        )
    return f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<title>Mori</title><desc>{ORIGIN}</desc>
<defs>
<linearGradient id="moriBg" x1="0.5" y1="0" x2="0.5" y2="1">
  <stop offset="0%" stop-color="#282B35"/>
  <stop offset="52%" stop-color="#14161D"/>
  <stop offset="100%" stop-color="#090A0E"/>
</linearGradient>
<radialGradient id="moriSheen" cx="0.5" cy="0.14" r="0.55">
  <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.12"/>
  <stop offset="100%" stop-color="#FFFFFF" stop-opacity="0"/>
</radialGradient>
<radialGradient id="moriEmerald" cx="0.5" cy="0.99" r="0.46">
  <stop offset="0%" stop-color="#7FF2CE" stop-opacity="0.34"/>
  <stop offset="52%" stop-color="#52E0A8" stop-opacity="0.10"/>
  <stop offset="100%" stop-color="#52E0A8" stop-opacity="0"/>
</radialGradient>
<linearGradient id="moriRim" x1="0.5" y1="0" x2="0.5" y2="1">
  <stop offset="0%" stop-color="#FFFFFF" stop-opacity="0.50"/>
  <stop offset="48%" stop-color="#FFFFFF" stop-opacity="0.12"/>
  <stop offset="84%" stop-color="#7AF0CA" stop-opacity="0.32"/>
  <stop offset="100%" stop-color="#A8F7DF" stop-opacity="0.72"/>
</linearGradient>
<filter id="oledBloom" x="-30%" y="-30%" width="160%" height="160%">
  <feGaussianBlur stdDeviation="2.2" result="blur"/>
  <feMerge><feMergeNode in="blur"/><feMergeNode in="SourceGraphic"/></feMerge>
</filter>
</defs>
<rect x="2" y="2" width="96" height="96" rx="23.5" fill="url(#moriBg)"/>
<rect x="2" y="2" width="96" height="96" rx="23.5" fill="url(#moriSheen)"/>
<rect x="2" y="2" width="96" height="96" rx="23.5" fill="url(#moriEmerald)"/>
<rect x="2.75" y="2.75" width="94.5" height="94.5" rx="22.8" fill="none" stroke="url(#moriRim)" stroke-width="1.5"/>
<g filter="url(#oledBloom)">{eyes}</g>
</svg>'''


def _radial_glow(n: int, cx: float, cy: float, rx: float, ry: float, color: tuple[int, int, int], max_alpha: float) -> Image.Image:
    # Render at modest internal grid then upscale smoothly for speed & silky gradients
    grid = min(n, 256)
    img = Image.new("RGBA", (grid, grid), (0, 0, 0, 0))
    px = img.load()
    gcx, gcy = cx * grid, cy * grid
    grx, gry = max(1.0, rx * grid), max(1.0, ry * grid)
    r_c, g_c, b_c = color
    for y in range(grid):
        dy = (y - gcy) / gry
        dy2 = dy * dy
        if dy2 >= 1.0:
            continue
        for x in range(grid):
            dx = (x - gcx) / grx
            d2 = dx * dx + dy2
            if d2 >= 1.0:
                continue
            t = 1.0 - math.sqrt(d2)
            a = int(round(max_alpha * (t * t * (3.0 - 2.0 * t)) * 255))
            if a > 0:
                px[x, y] = (r_c, g_c, b_c, a)
    if grid != n:
        img = img.resize((n, n), Image.Resampling.BICUBIC)
    return img


def _vertical_gradient(n: int, stops: list[tuple[float, tuple[int, int, int, int]]]) -> Image.Image:
    strip = Image.new("RGBA", (1, n), (0, 0, 0, 0))
    px = strip.load()
    for y in range(n):
        t = y / max(1, n - 1)
        for i in range(len(stops) - 1):
            p0, c0 = stops[i]
            p1, c1 = stops[i + 1]
            if p0 <= t <= p1:
                u = (t - p0) / max(1e-6, p1 - p0)
                px[0, y] = tuple(int(round(c0[k] + (c1[k] - c0[k]) * u)) for k in range(4))
                break
    return strip.resize((n, n), Image.Resampling.BILINEAR)


def _squircle_mask(n: int, inset: float, radius_ratio: float) -> Image.Image:
    mask = Image.new("L", (n, n), 0)
    d = ImageDraw.Draw(mask)
    m = inset * n
    d.rounded_rectangle((m, m, n - m, n - m), radius=radius_ratio * n, fill=255)
    return mask


def _draw_eyes(n: int, left_box, right_box, mono: str | None = None) -> Image.Image:
    layer = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    scale = n / 100.0
    eyes_mask = Image.new("L", (n, n), 0)
    md = ImageDraw.Draw(eyes_mask)
    for x0, y0, x1, y1 in (left_box, right_box):
        bx0, by0, bx1, by1 = x0 * scale, y0 * scale, x1 * scale, y1 * scale
        md.rounded_rectangle((bx0, by0, bx1, by1), radius=(bx1 - bx0) / 2.0, fill=255)

    if mono:
        solid = Image.new("RGBA", (n, n), mono)
        solid.putalpha(eyes_mask)
        return solid

    # Wide subtle cool-white halo
    wide_blur = eyes_mask.filter(ImageFilter.GaussianBlur(radius=max(1.0, n * 0.048)))
    wide = Image.new("RGBA", (n, n), (196, 244, 230, 255))
    wide.putalpha(wide_blur.point(lambda a: int(round(a * 0.16))))
    layer.alpha_composite(wide)

    # Tight crisp OLED bloom
    tight_blur = eyes_mask.filter(ImageFilter.GaussianBlur(radius=max(0.8, n * 0.022)))
    tight = Image.new("RGBA", (n, n), (255, 255, 255, 255))
    tight.putalpha(tight_blur.point(lambda a: int(round(a * 0.36))))
    layer.alpha_composite(tight)

    # Pure luminous OLED white capsules
    pure = Image.new("RGBA", (n, n), (255, 255, 255, 255))
    pure.putalpha(eyes_mask)
    layer.alpha_composite(pure)
    return layer


def raster(size: int, kind: str = "app", mono: str | None = None, bright_rim: bool = False) -> Image.Image:
    scale = 4 if size <= 256 else 2
    n = size * scale
    small = size <= 24
    l_eye = SMALL_LEFT_EYE if small else LEFT_EYE
    r_eye = SMALL_RIGHT_EYE if small else RIGHT_EYE

    if kind == "mono_eyes":
        im = _draw_eyes(n, l_eye, r_eye, mono=mono or "#FFFFFF")
        return im.resize((size, size), Image.Resampling.LANCZOS)

    # Full obsidian squircle with cool emerald bottom reflection + glancing OLED eyes
    outer_mask = _squircle_mask(n, inset=0.02, radius_ratio=0.235)
    body = _vertical_gradient(n, [
        (0.00, (0x2A, 0x2D, 0x37, 255)),
        (0.45, (0x16, 0x18, 0x20, 255)),
        (0.82, (0x0C, 0x0D, 0x12, 255)),
        (1.00, (0x08, 0x0A, 0x0E, 255)),
    ])

    # Subtle studio top sheen
    sheen = _radial_glow(n, 0.50, 0.13, 0.54, 0.36, (255, 255, 255), 0.14)
    body.alpha_composite(sheen)

    # Signature cool emerald-silver bottom ambient mist (Concept 2 DNA!)
    emerald_mist = _radial_glow(n, 0.50, 0.96, 0.42, 0.25, (124, 242, 206), 0.32 if not bright_rim else 0.38)
    body.alpha_composite(emerald_mist)
    emerald_core = _radial_glow(n, 0.50, 0.985, 0.24, 0.10, (196, 255, 238), 0.36 if not bright_rim else 0.44)
    body.alpha_composite(emerald_core)

    # Clip body to squircle
    result = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    body.putalpha(outer_mask)
    result.alpha_composite(body)

    # Specular metallic top hairline rim + glowing cool emerald bottom catchlight rim
    rim_thick = 0.020 if small else (0.013 if size <= 48 else 0.0085)
    inner_mask = _squircle_mask(n, inset=0.02 + rim_thick, radius_ratio=max(0.18, 0.235 - rim_thick * 0.92))
    ring_mask = ImageChops.subtract(outer_mask, inner_mask)

    rim_grad = _vertical_gradient(n, [
        (0.00, (255, 255, 255, 142 if bright_rim else 112)),
        (0.28, (255, 255, 255, 48 if bright_rim else 34)),
        (0.68, (180, 210, 205, 36 if bright_rim else 24)),
        (0.90, (124, 236, 200, 146 if bright_rim else 118)),
        (1.00, (194, 255, 236, 232 if bright_rim else 212)),
    ])
    # Concentrate the bottom emerald catchlight near center bottom like real studio glass
    rim_glow = _radial_glow(n, 0.50, 0.98, 0.34, 0.14, (215, 255, 242), 0.55)
    rim_grad.alpha_composite(rim_glow)
    rim_alpha = ImageChops.multiply(rim_grad.getchannel("A"), ring_mask)
    rim_grad.putalpha(rim_alpha)
    result.alpha_composite(rim_grad)

    # Living curious upward-right glancing OLED eyes (Concept 3 DNA!)
    result.alpha_composite(_draw_eyes(n, l_eye, r_eye, mono=None))

    return result.resize((size, size), Image.Resampling.LANCZOS)


def adaptive_foreground(size: int = 432) -> Image.Image:
    # Fill Android's visible 72 of 108 dp with the same face, up to its rim.
    # Include the transparent 2% margins of the source in the scale.
    result = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    inner = round(size * 72 / (108 * .96))
    offset = (size - inner) // 2
    result.alpha_composite(raster(inner), (offset, offset))
    return result


def png_bytes(im: Image.Image) -> bytes:
    meta = PngImagePlugin.PngInfo()
    meta.add_text("Source", ORIGIN)
    meta.add_text("Description", "Mori flagship brand icon")
    stream = io.BytesIO()
    im.save(stream, format="PNG", pnginfo=meta)
    return stream.getvalue()


def save_png(path: str, im: Image.Image):
    p = ROOT / path
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(png_bytes(im))
    EXPORTS.append(path)


def ico(path: str, bright_rim: bool = False):
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    blobs = [png_bytes(raster(n, "app", bright_rim=bright_rim)) for n in sizes]
    offset = 6 + 16 * len(sizes)
    directory = bytearray(struct.pack("<HHH", 0, 1, len(sizes)))
    for n, blob in zip(sizes, blobs):
        directory.extend(struct.pack("<BBBBHHII", n if n < 256 else 0, n if n < 256 else 0, 0, 0, 1, 32, len(blob), offset))
        offset += len(blob)
    file = ROOT / path
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_bytes(bytes(directory) + b"".join(blobs))
    EXPORTS.append(path)


def vector(adaptive: bool = False, mono: bool = False) -> str:
    if not mono:
        resource = "mori_adaptive_foreground" if adaptive else "mori_logo"
        return '<bitmap xmlns:android="http://schemas.android.com/apk/res/android" android:src="@drawable/' + resource + '" android:gravity="fill" android:filter="true"/>'
    v = 108 if adaptive else 100
    body = (
        f'<path android:fillColor="#FFFFFF" android:pathData="{capsule_android_path(LEFT_EYE)}"/>'
        f'<path android:fillColor="#FFFFFF" android:pathData="{capsule_android_path(RIGHT_EYE)}"/>'
    )
    if adaptive:
        body = f'<group android:translateX="18" android:translateY="18" android:scaleX="0.72" android:scaleY="0.72">{body}</group>'
    return f'<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="{v}dp" android:height="{v}dp" android:viewportWidth="{v}" android:viewportHeight="{v}">{body}</vector>'


def build():
    write("assets/brand/icon.svg", svg())
    write("assets/brand/mark.svg", svg())
    write("assets/brand/mark-monochrome.svg", svg(True, "currentColor"))
    for n in [16, 20, 24, 32, 40, 48, 64, 72, 96, 128, 144, 192, 256, 512, 1024]:
        save_png(f"assets/brand/mori-{n}.png", raster(n))

    ico("assets/brand/mori.ico")
    for suffix, bright in [("light", False), ("dark", True)]:
        ico(f"assets/brand/tray-{suffix}.ico", bright_rim=bright)
        write(f"assets/brand/mark-{suffix}.svg", svg(True, "#14161D" if suffix == "light" else "#FFFFFF"))

    res = "apps/android/app/src/main/res"
    for name, adaptive, mono in [
        ("foreground", True, False),
        ("monochrome", True, True),
        ("mark", False, False),
        ("status", False, True),
    ]:
        write(f"assets/brand/{name}.xml", vector(adaptive, mono))

    save_png(f"{res}/drawable-nodpi/mori_adaptive_foreground.png", adaptive_foreground())
    write(f"{res}/drawable/ic_launcher_foreground.xml", vector(True))
    write(f"{res}/drawable/ic_launcher_monochrome.xml", vector(True, True))
    write(
        f"{res}/drawable/ic_launcher_background.xml",
        '<shape xmlns:android="http://schemas.android.com/apk/res/android" android:shape="rectangle">'
        '<gradient android:angle="270" android:startColor="#262933" android:centerColor="#13151B" android:endColor="#0A0D10"/>'
        "</shape>",
    )
    for name in ["mori_mark", "mori_notification", "mori_status"]:
        write(f"{res}/drawable/{name}.xml", vector(mono=name != "mori_mark"))

    save_png(f"{res}/drawable-nodpi/mori_app_icon.png", raster(192))
    save_png(f"{res}/drawable/mori_logo.png", raster(192))
    for density, factor in [("mdpi", 1), ("hdpi", 1.5), ("xhdpi", 2), ("xxhdpi", 3), ("xxxhdpi", 4)]:
        for name in ["ic_launcher", "mori_launcher"]:
            save_png(f"{res}/mipmap-{density}/{name}.png", raster(round(48 * factor)))
        save_png(
            f"{res}/drawable-{density}/mori_notification_small.png",
            raster(round(24 * factor), "mono_eyes", "#FFFFFF"),
        )
        save_png(
            f"assets/brand/status-{round(24 * factor)}.png",
            raster(round(24 * factor), "mono_eyes", "#FFFFFF"),
        )

    ico("assets/brand/mori-icon.ico")
    write(
        "assets/brand/exports.json",
        json.dumps({"brand": "Mori", "origin": ORIGIN, "files": EXPORTS.copy()}, ensure_ascii=False, indent=2),
    )

if __name__ == "__main__":
    import argparse
    import tempfile

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="Replace the native exports in this checkout")
    if parser.parse_args().write:
        build()
    else:
        source = ROOT
        with tempfile.TemporaryDirectory() as directory:
            ROOT = Path(directory)
            build()
            changed = [path for path in EXPORTS if (ROOT / path).read_bytes() != (source / path).read_bytes()]
            if changed:
                raise SystemExit("Different brand exports: " + ", ".join(changed))
            print(f"Verified {len(EXPORTS) - 1} native brand exports and their index.")
