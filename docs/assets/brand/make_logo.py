"""Generate the StackWatch logo (horizontal lockups) and square icon as SVG.

Mark: three stacked angular slabs (the stack) watched by two scan arcs,
with an alert point cut into the top slab. Colors are the Catppuccin
Mocha (dark) and Latte (light) tokens used by the Dautel Design System.
No Dautel mark is used.
"""
import base64, pathlib, sys

out = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else pathlib.Path(__file__).resolve().parent
ROOT = pathlib.Path(__file__).resolve().parents[3]
font = ROOT / "crates/stackwatch/assets/fonts/jetbrains-mono-latin-wght-normal.woff2"

MOCHA = dict(ink="#1e1e2e", text="#cdd6f4", quiet="#a6adc8", blue="#89b4fa",
             lav="#cba6f7", mint="#a6e3a1", danger="#f38ba8")
LATTE = dict(ink="#eff1f5", text="#4c4f69", quiet="#5c5f77", blue="#1e66f5",
             lav="#8839ef", mint="#40a02b", danger="#d20f39")


def slab(x0, x1, y, h=13, cut=6):
    # Angular slab: square left end, chamfered top-right corner.
    return f"M{x0} {y}H{x1 - cut}L{x1} {y + cut}V{y + h}H{x0}Z"


def mark(c, mid):
    """Mark in a 112 x 112 box. The alert point is cut out of the top slab."""
    return f"""
  <defs>
    <mask id="{mid}" maskUnits="userSpaceOnUse" x="0" y="0" width="112" height="112">
      <rect width="112" height="112" fill="#fff"/>
      <circle cx="80" cy="44" r="11" fill="#000"/>
    </mask>
  </defs>
  <path fill="{c['lav']}" d="{slab(16, 96, 82)}"/>
  <path fill="{c['blue']}" fill-opacity="0.78" d="{slab(24, 88, 63)}"/>
  <path fill="{c['blue']}" mask="url(#{mid})" d="{slab(32, 80, 44)}"/>
  <path d="M38 30a22 22 0 0 1 36 0" fill="none" stroke="{c['mint']}" stroke-width="5" stroke-linecap="round"/>
  <path d="M29 22a34 34 0 0 1 54 0" fill="none" stroke="{c['mint']}" stroke-width="3.5" stroke-linecap="round"/>
  <circle cx="80" cy="44" r="7" fill="{c['danger']}"/>"""


icon = f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 112 112" role="img" aria-labelledby="t d">
  <title id="t">StackWatch icon</title>
  <desc id="d">Three stacked slabs watched by two scan arcs, with a red alert point on the top slab, on a dark tile.</desc>
  <rect width="112" height="112" rx="24" fill="{MOCHA['ink']}"/>
  <g transform="translate(6 8) scale(0.893)">{mark(MOCHA, "sw-icon-cut")}
  </g>
</svg>
"""

b64 = base64.b64encode(font.read_bytes()).decode()


def logo(c, label):
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 584 136" role="img" aria-labelledby="t d">
  <title id="t">StackWatch logo</title>
  <desc id="d">The StackWatch mark, three stacked slabs watched by two scan arcs with a red alert point, beside the word StackWatch and the descriptor "software risk watch". For {label} backgrounds.</desc>
  <defs>
    <style>
      @font-face {{ font-family: "SW JetBrains Mono"; font-weight: 100 800; src: url(data:font/woff2;base64,{b64}) format("woff2"); }}
      .w {{ font-family: "SW JetBrains Mono", "JetBrains Mono", ui-monospace, Menlo, Consolas, monospace; }}
    </style>
  </defs>
  <g transform="translate(4 4) scale(1.143)">{mark(c, "sw-logo-cut")}
  </g>
  <text class="w" x="150" y="78" fill="{c['text']}" font-size="50" font-weight="760" letter-spacing="-1">Stack<tspan fill="{c['blue']}">Watch</tspan></text>
  <text class="w" x="153" y="108" fill="{c['quiet']}" font-size="15" font-weight="600" letter-spacing="4.2">SOFTWARE RISK WATCH</text>
</svg>
"""


(out / "stackwatch-icon.svg").write_text(icon)
(out / "stackwatch-logo.svg").write_text(logo(MOCHA, "dark"))
(out / "stackwatch-logo-light.svg").write_text(logo(LATTE, "light"))
print("written", out)
