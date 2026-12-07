"""Generate the Yejian PDF app icon: a symmetric open book with a vermilion 页 seal.

Usage: python3 scripts/make_icon.py crates/yejian-desktop/assets/fonts/YejianKai.ttf crates/yejian-desktop/assets
Writes icon.svg (master, glyph as outlines), icon-1024.png, icon.png (256), icon.ico.
"""
import subprocess, sys, pathlib
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from PIL import Image

kai, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)

# ---- 页 outline, centred in the seal -------------------------------------------------
font = TTFont(kai)
gs = font.getGlyphSet()
gname = font.getBestCmap()[ord("页")]
upm = font["head"].unitsPerEm
from fontTools.pens.boundsPen import BoundsPen
bp = BoundsPen(gs); gs[gname].draw(bp)
x0, y0, x1, y1 = bp.bounds
SEAL_CX, SEAL_CY, SEAL = 512, 700, 212          # seal centre and size
glyph_h = SEAL * 0.66
s = glyph_h / (y1 - y0)
gw = (x1 - x0) * s
tx = SEAL_CX - gw / 2 - x0 * s
ty = SEAL_CY + glyph_h / 2 + y0 * s              # flip y: y' = ty - y*s
pen = SVGPathPen(gs)
gs[gname].draw(TransformPen(pen, (s, 0, 0, -s, tx, ty)))
glyph_d = pen.getCommands()

# ---- geometry -------------------------------------------------------------------------
INK = "#3A2C24"
def page(sign, dy=0):
    """One page; sign=-1 left, +1 right. Mirrored exactly about x=512."""
    X = lambda x: x if sign < 0 else 1024 - x
    pts = dict(st=(512, 318 + dy), c1=(446, 270 + dy), c2=(330, 252 + dy), ot=(208, 272 + dy),
               ob=(208, 676 + dy), c3=(330, 656 + dy), c4=(446, 676 + dy), sb=(512, 720 + dy))
    m = {k: (X(x), y) for k, (x, y) in pts.items()}
    f = lambda p: f"{p[0]:.1f},{p[1]:.1f}"
    return (f"M{f(m['st'])} C{f(m['c1'])} {f(m['c2'])} {f(m['ot'])} L{f(m['ob'])} "
            f"C{f(m['c3'])} {f(m['c4'])} {f(m['sb'])} Z")

def lines(sign):
    X = lambda x: x if sign < 0 else 1024 - x
    out = []
    for i, (a, b) in enumerate([(268, 444), (268, 444), (268, 444), (268, 372)]):
        y = 354 + i * 56
        # follow the page's gentle curve: lines dip a little toward the spine
        out.append(f'<path d="M{X(a)},{y} Q{X((a + b) / 2)},{y - 6} {X(b)},{y + 10}" />')
    return "\n      ".join(out)

svg = f'''<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024" role="img" aria-label="Yejian PDF">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#FCF7EE"/>
      <stop offset="1" stop-color="#EEE2CC"/>
    </linearGradient>
    <linearGradient id="seal" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#D2503F"/>
      <stop offset="1" stop-color="#B23A2D"/>
    </linearGradient>
    <linearGradient id="paper" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#FFFEFA"/>
      <stop offset="1" stop-color="#F7F0E2"/>
    </linearGradient>
    <filter id="shadow" x="-20%" y="-20%" width="140%" height="140%">
      <feDropShadow dx="0" dy="14" stdDeviation="16" flood-color="#5A3A20" flood-opacity="0.18"/>
    </filter>
    <filter id="sealShadow" x="-30%" y="-30%" width="160%" height="160%">
      <feDropShadow dx="0" dy="10" stdDeviation="12" flood-color="#7A2018" flood-opacity="0.30"/>
    </filter>
  </defs>

  <!-- tile -->
  <rect x="64" y="64" width="896" height="896" rx="204" fill="url(#bg)"/>
  <rect x="64" y="64" width="896" height="896" rx="204" fill="none" stroke="#FFFFFF" stroke-opacity="0.7" stroke-width="4"/>

  <!-- book: page stack underneath, then the two open pages, mirrored about the spine -->
  <g filter="url(#shadow)" stroke="{INK}" stroke-linejoin="round" stroke-linecap="round">
    <path d="{page(-1, 22)}" fill="#E9DCC4" stroke-width="14"/>
    <path d="{page(+1, 22)}" fill="#E9DCC4" stroke-width="14"/>
    <path d="{page(-1)}" fill="url(#paper)" stroke-width="17"/>
    <path d="{page(+1)}" fill="url(#paper)" stroke-width="17"/>
  </g>
  <path d="M512,322 L512,716" stroke="{INK}" stroke-width="12" stroke-linecap="round"/>
  <g fill="none" stroke="{INK}" stroke-opacity="0.26" stroke-width="13" stroke-linecap="round">
      {lines(-1)}
      {lines(+1)}
  </g>

  <!-- seal pressed on the spine -->
  <g filter="url(#sealShadow)">
    <rect x="{SEAL_CX - SEAL / 2}" y="{SEAL_CY - SEAL / 2}" width="{SEAL}" height="{SEAL}" rx="40" fill="url(#seal)"/>
  </g>
  <rect x="{SEAL_CX - SEAL / 2 + 14}" y="{SEAL_CY - SEAL / 2 + 14}" width="{SEAL - 28}" height="{SEAL - 28}" rx="28" fill="none" stroke="#FBEDE6" stroke-opacity="0.55" stroke-width="5"/>
  <path d="{glyph_d}" fill="#FDF6EF"/>
</svg>
'''
(out / "icon.svg").write_text(svg, encoding="utf-8")
subprocess.run(["rsvg-convert", "-w", "1024", "-h", "1024", str(out / "icon.svg"), "-o", str(out / "icon-1024.png")], check=True)
big = Image.open(out / "icon-1024.png").convert("RGBA")
big.resize((256, 256), Image.LANCZOS).save(out / "icon.png")
big.save(out / "icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
print("ok", out)
