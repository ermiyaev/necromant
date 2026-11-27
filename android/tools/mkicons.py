"""Lucide SVG -> Android VectorDrawable.

  python tools/mkicons.py            # все иконки из MAP
  python tools/mkicons.py lock check # только перечисленные android-имена

SVG кешируются в tools/lucide/, XML пишется в app/src/main/res/drawable/.
Исходники: lucide-static (ISC), 24x24, stroke 2, round caps.
"""
import re
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CACHE = ROOT / "lucide"
OUT = ROOT.parent / "app" / "src" / "main" / "res" / "drawable"

MAP = {
    "ic_lock": "lock",
    "ic_lock_open": "lock-open",
    "ic_reset": "undo-2",
    "ic_rotate": "rotate-cw",
    "ic_chevron_left": "chevron-left",
    "ic_chevron_right": "chevron-right",
    "ic_swap": "arrow-left-right",
    "ic_minus": "minus",
    "ic_plus": "plus",
    "ic_save_image": "image-down",
    "ic_save_pdf": "file-down",
    "ic_settings": "sliders-horizontal",
    "ic_printer": "printer",
    "ic_scan": "scan-line",
    "ic_share": "share-2",
    "ic_photo": "image",
    "ic_file": "file-text",
    "ic_check": "check",
}

TEMPLATE = """<?xml version="1.0" encoding="utf-8"?>
<!-- Lucide (lucide-static, ISC) — lucide.dev. Тонируется на месте использования. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="24dp"
    android:height="24dp"
    android:viewportWidth="24"
    android:viewportHeight="24">
{paths}
</vector>
"""

PATH = """    <path
        android:fillColor="#00000000"
        android:pathData="{d}"
        android:strokeColor="#FF000000"
        android:strokeLineCap="{cap}"
        android:strokeLineJoin="{join}"
        android:strokeWidth="{w}" />"""


def num(v):
    f = float(v)
    s = f"{f:.4f}".rstrip("0").rstrip(".")
    return s or "0"


def attrs(tag):
    return dict(re.findall(r'([\w:-]+)="([^"]*)"', tag))


def el_path(name, a):
    """Переводит примитив SVG в pathData, не требующий трансформаций."""
    if name == "path":
        return a.get("d")
    if name == "line":
        return f'M{num(a["x1"])},{num(a["y1"])} L{num(a["x2"])},{num(a["y2"])}'
    if name in ("polyline", "polygon"):
        pts = [p for p in re.split(r"[\s,]+", a["points"].strip()) if p]
        xy = list(zip(pts[0::2], pts[1::2]))
        d = "M" + " L".join(f"{num(x)},{num(y)}" for x, y in xy)
        return d + (" Z" if name == "polygon" else "")
    if name == "circle":
        cx, cy, r = num(a["cx"]), num(a["cy"]), num(a["r"])
        return (f"M{num(float(cx) - float(r))},{cy} "
                f"a{r},{r} 0 1 0 {num(2 * float(r))},0 "
                f"a{r},{r} 0 1 0 -{num(2 * float(r))},0")
    if name == "ellipse":
        cx, cy = float(a["cx"]), float(a["cy"])
        rx, ry = float(a["rx"]), float(a["ry"])
        return (f"M{num(cx - rx)},{num(cy)} a{num(rx)},{num(ry)} 0 1 0 {num(2 * rx)},0 "
                f"a{num(rx)},{num(ry)} 0 1 0 -{num(2 * rx)},0")
    if name == "rect":
        x, y = float(a["x"]), float(a["y"])
        w, h = float(a["width"]), float(a["height"])
        rx = float(a.get("rx") or a.get("ry") or 0)
        ry = float(a.get("ry") or a.get("rx") or 0)
        if rx == 0 and ry == 0:
            return f"M{num(x)},{num(y)} h{num(w)} v{num(h)} h-{num(w)} Z"
        return (
            f"M{num(x + rx)},{num(y)} H{num(x + w - rx)} "
            f"A{num(rx)},{num(ry)} 0 0 1 {num(x + w)},{num(y + ry)} "
            f"V{num(y + h - ry)} A{num(rx)},{num(ry)} 0 0 1 {num(x + w - rx)},{num(y + h)} "
            f"H{num(x + rx)} A{num(rx)},{num(ry)} 0 0 1 {num(x)},{num(y + h - ry)} "
            f"V{num(y + ry)} A{num(rx)},{num(ry)} 0 0 1 {num(x + rx)},{num(y)} Z"
        )
    return None


def convert(svg):
    head = attrs(re.search(r"<svg[^>]*>", svg).group(0))
    w = head.get("stroke-width", "2")
    cap = head.get("stroke-linecap", "round")
    join = head.get("stroke-linejoin", "round")
    paths = []
    for m in re.finditer(r"<(path|circle|line|rect|polyline|polygon|ellipse)\b([^>]*)>", svg):
        name, rest = m.group(1), m.group(2)
        a = attrs(rest)
        d = el_path(name, a)
        if d:
            paths.append(PATH.format(d=d, cap=cap, join=join, w=a.get("stroke-width", w)))
    return TEMPLATE.format(paths="\n\n".join(paths))


def fetch(slug):
    CACHE.mkdir(exist_ok=True)
    f = CACHE / f"{slug}.svg"
    if not f.exists():
        url = f"https://unpkg.com/lucide-static@latest/icons/{slug}.svg"
        f.write_bytes(urllib.request.urlopen(url, timeout=30).read())
    return f.read_text("utf-8")


def main(argv):
    names = argv or list(MAP)
    for android in names:
        slug = MAP[android]
        OUT.mkdir(parents=True, exist_ok=True)
        (OUT / f"{android}.xml").write_text(convert(fetch(slug)), "utf-8")
        print(f"{android}.xml <- {slug}")


if __name__ == "__main__":
    main(sys.argv[1:])
