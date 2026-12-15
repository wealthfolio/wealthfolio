#!/usr/bin/env python3
"""Generates the native app's theme tokens from the web app's theme definitions.

One source for every theme: apps/frontend/src/themes/definitions/<id>.css
becomes App/Themes/GeneratedThemes.swift. Classic is the base, as on the web:
a theme inherits Classic's value for any role it leaves out.

What is read
- Colour roles, in light and dark, including the chart palette.
- The card's corner radius, border and shadow.
- The page's top-to-bottom tone, where a theme sets one on `body`.
- The font and the appearance mode a theme suggests (`@font`, `@mode`).

What is decided here, not on the web
- PORTED: the themes the native app draws. The others are listed by name only,
  so a profile saved on one of them can say so.
- GLASS: themes whose cards are glassy in the native app, with GLASS_RADIUS
  corners.
- NATIVE: values the native app keeps different from the web's, with why.

Usage: generate-themes.py [--check] [--out PATH]
`--check` writes nothing and fails when the committed file is stale.
"""

from __future__ import annotations

import argparse
import math
import re
import sys
from pathlib import Path

APPLE_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = APPLE_DIR.parent.parent
FRONTEND_SRC = REPO_ROOT / "apps" / "frontend" / "src"
DEFINITIONS = FRONTEND_SRC / "themes" / "definitions"
GLOBALS = FRONTEND_SRC / "globals.css"
DEFAULT_OUT = APPLE_DIR / "App" / "Themes" / "GeneratedThemes.swift"

BASE = "classic"
# The web picker's order (`themeOrder` in apps/frontend/scripts/theme-generate.mjs).
ORDER = ["signature", "classic", "ember", "cupertino", "newspaper", "cyber", "terminal", "poster"]
PORTED = ["signature", "classic", "ember"]
GLASS = {"signature", "cupertino"}
GLASS_RADIUS = 26
# (theme, mode, Swift name) -> hex. Signature's segmented thumb is the page
# colour on the web, lit by an inset highlight the native thumb does not draw;
# white keeps it apart from its track.
NATIVE = {("signature", "light", "thumb"): 0xFFFFFF}

# Swift name -> web role. `pageTop` and `pageBottom` come from `body`'s
# gradient, or from `background`.
COLORS = [
    ("card", "card"),
    ("foreground", "foreground"),
    ("mutedForeground", "muted-foreground"),
    ("border", "border"),
    ("secondary", "secondary"),
    ("muted", "muted"),
    ("accent", "accent"),
    ("popover", "popover"),
    ("primary", "primary"),
    ("primaryForeground", "primary-foreground"),
    ("success", "success"),
    ("destructive", "destructive"),
    ("warning", "warning"),
    ("info", "info"),
    ("lossBlue", "loss-blue"),
    ("netWorth", "net-worth"),
    ("spending", "spending-accent"),
    ("spendingDeep", "spending-deep"),
    ("spendingMid", "spending-mid"),
    ("thumb", "segmented-thumb"),
    ("chartStone", "chart-stone"),
]
CHART = [f"chart-{n}" for n in range(1, 10)]

COMMENT = re.compile(r"/\*.*?\*/", re.S)
VAR = re.compile(r"var\(\s*(--[\w-]+)\s*\)")
GRADIENT = re.compile(r"linear-gradient\(\s*180deg\s*,\s*(#[0-9a-fA-F]{6})\s+0%\s*,\s*(#[0-9a-fA-F]{6})\s+100%\s*\)")


def fail(message: str) -> None:
    sys.exit(f"generate-themes: {message}")


def rules(css: str) -> list[tuple[str, dict[str, str]]]:
    """Top-level rules as (selector, declarations). Definitions do not nest."""
    out = []
    for selector, body in re.findall(r"([^{}]+)\{([^{}]*)\}", COMMENT.sub("", css)):
        declarations = {}
        for declaration in body.split(";"):
            name, colon, value = declaration.partition(":")
            if colon:
                declarations[name.strip()] = " ".join(value.split())
        out.append((" ".join(selector.split()), declarations))
    return out


def header(css: str, tag: str) -> str | None:
    match = re.search(rf"/\*\s*@{tag}\s+(.+?)\s*\*/", css)
    return match.group(1) if match else None


def palette() -> dict[str, str]:
    """The shared colour steps (`--color-blue-600`) themes refer to."""
    found = re.findall(r"(--color-[a-z]+-\d+):\s*(#[0-9a-fA-F]{6});", GLOBALS.read_text())
    return dict(found)


class Theme:
    def __init__(self, theme_id: str) -> None:
        css = (DEFINITIONS / f"{theme_id}.css").read_text()
        self.id = theme_id
        self.name = header(css, "name") or fail(f"{theme_id}.css names no theme")
        self.font = header(css, "font")
        self.mode = header(css, "mode")
        self.light: dict[str, str] = {}
        self.dark: dict[str, str] = {}
        self.page: dict[str, tuple[int, int]] = {}
        for selector, declarations in rules(css):
            if selector == ":root":
                self.light.update(declarations)
            elif selector == ".dark":
                self.dark.update(declarations)
            elif selector in (":root body", ".dark body") and "background-image" in declarations:
                match = GRADIENT.fullmatch(declarations["background-image"])
                if not match:
                    fail(f"{theme_id}: unsupported page background {declarations['background-image']!r}")
                mode = "light" if selector == ":root body" else "dark"
                self.page[mode] = (int(match.group(1)[1:], 16), int(match.group(2)[1:], 16))


def cascade(theme: Theme, base: Theme, shared: dict[str, str]) -> dict[str, dict[str, str]]:
    """Each mode's declarations, in the order the web's selectors apply them:
    Classic, Classic dark, the theme, the theme's dark."""
    light = {**shared, **base.light, **theme.light}
    dark = {**shared, **base.light, **base.dark, **theme.light, **theme.dark}
    return {"light": light, "dark": dark}


def resolve(name: str, values: dict[str, str], seen: tuple[str, ...] = ()) -> str:
    if name in seen:
        fail(f"{name} refers to itself")
    if name not in values:
        fail(f"{name} is not defined")
    return VAR.sub(lambda match: resolve(match.group(1), values, (*seen, name)), values[name])


def channel(value: float) -> int:
    return max(0, min(255, round(value * 255)))


def numbers(arguments: str) -> tuple[list[str], str | None]:
    body, slash, alpha = arguments.partition("/")
    parts = [part for part in re.split(r"[\s,]+", body.strip()) if part]
    if not slash and len(parts) == 4:
        return parts[:3], parts[3]
    return parts, alpha.strip() if slash else None


def unit(value: str | None) -> float:
    if value is None:
        return 1.0
    return float(value[:-1]) / 100 if value.endswith("%") else float(value)


def oklch(lightness: float, chroma: float, hue: float) -> tuple[float, float, float]:
    a = chroma * math.cos(math.radians(hue))
    b = chroma * math.sin(math.radians(hue))
    l_ = (lightness + 0.3963377774 * a + 0.2158037573 * b) ** 3
    m_ = (lightness - 0.1055613458 * a - 0.0638541728 * b) ** 3
    s_ = (lightness - 0.0894841775 * a - 1.2914855480 * b) ** 3
    linear = (
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_,
    )
    # A colour a little outside sRGB is clipped, as the browser shows it within
    # a rounding step; further out would need the browser's gamut mapping.
    if min(linear) < -0.003 or max(linear) > 1.003:
        fail(f"oklch({lightness} {chroma} {hue}) is outside sRGB")
    return tuple(  # type: ignore[return-value]
        12.92 * c if c <= 0.0031308 else 1.055 * max(c, 0) ** (1 / 2.4) - 0.055 for c in linear
    )


def hsl(hue: float, saturation: float, lightness: float) -> tuple[float, float, float]:
    def part(n: float) -> float:
        k = (n + hue / 30) % 12
        a = saturation * min(lightness, 1 - lightness)
        return lightness - a * max(-1, min(k - 3, 9 - k, 1))

    return part(0), part(8), part(4)


def color(value: str) -> tuple[int, float]:
    """A CSS colour as (0xRRGGBB, alpha)."""
    value = value.strip()
    if value == "transparent":
        return 0, 0.0
    if re.fullmatch(r"#[0-9a-fA-F]{6}", value):
        return int(value[1:], 16), 1.0
    match = re.fullmatch(r"(hsla?|rgba?|oklch)\((.*)\)", value)
    if not match:
        fail(f"unsupported colour {value!r}")
    kind, (parts, alpha) = match.group(1), numbers(match.group(2))
    if len(parts) != 3:
        fail(f"unsupported colour {value!r}")
    if kind.startswith("rgb"):
        red, green, blue = (float(part) / 255 for part in parts)
    elif kind.startswith("hsl"):
        red, green, blue = hsl(float(parts[0].removesuffix("deg")), unit(parts[1]), unit(parts[2]))
    else:
        red, green, blue = oklch(unit(parts[0]), float(parts[1]), float(parts[2]))
    return channel(red) << 16 | channel(green) << 8 | channel(blue), unit(alpha)


def opaque(value: str, what: str) -> int:
    rgb, alpha = color(value)
    if alpha != 1:
        fail(f"{what} is not opaque: {value!r}")
    return rgb


def points(length: str) -> float:
    """A CSS length in points, at the web's 16-pixel root size."""
    if length == "0":
        return 0
    match = re.fullmatch(r"(-?[\d.]+)(rem|px)", length)
    if not match:
        fail(f"unsupported length {length!r}")
    return float(match.group(1)) * (16 if match.group(2) == "rem" else 1)


def shadows(value: str, what: str) -> list[tuple[int, float, float, float]]:
    """A box shadow's outer layers as (rgb, alpha, radius, y). A layer with no
    blur is a ring, which the card's border draws; inset layers are light on
    the surface, which only glass cards have."""
    out = []
    for layer in re.split(r",(?![^()]*\))", value):
        layer = layer.strip()
        if layer.startswith("inset") or layer in ("none", "0 0 #0000"):
            continue
        match = re.fullmatch(r"(\S+) (\S+) (\S+)(?: (\S+))? ((?:rgba?|hsla?)\(.*\))", layer)
        if not match:
            fail(f"{what}: unsupported shadow {layer!r}")
        x, y, blur = (points(part) for part in match.group(1, 2, 3))
        if x != 0:
            fail(f"{what}: a shadow moved sideways is unsupported: {layer!r}")
        if blur == 0:
            continue
        rgb, alpha = color(match.group(5))
        # SwiftUI's radius is about half the CSS blur.
        out.append((rgb, alpha, blur / 2, y))
    return out


def swift_number(value: float) -> str:
    return f"{value:g}"


def dynamic(light: int, dark: int) -> str:
    return f"Color(light: 0x{light:06X}, dark: 0x{dark:06X})"


def shadow_list(layers: list[tuple[int, float, float, float]]) -> str:
    items = [
        f"Shadow(rgb: 0x{rgb:06X}, opacity: {swift_number(alpha)}, radius: {swift_number(radius)}, y: {swift_number(y)})"
        for rgb, alpha, radius, y in layers
    ]
    return "[" + ", ".join(items) + "]"


def emit(theme: Theme, base: Theme, shared: dict[str, str]) -> str:
    modes = cascade(theme, base, shared)

    def role(name: str, mode: str) -> str:
        return resolve(f"--{name}", modes[mode])

    def pair(swift: str, name: str) -> str:
        values = [
            NATIVE.get((theme.id, mode, swift), None) or opaque(role(name, mode), f"{theme.id} --{name} ({mode})")
            for mode in ("light", "dark")
        ]
        return dynamic(*values)

    page = {
        mode: theme.page.get(mode) or (opaque(role("background", mode), f"{theme.id} --background"),) * 2
        for mode in ("light", "dark")
    }
    lines = [
        f'        id: "{theme.id}",',
        f'        name: "{theme.name}",',
        f"        suggestedFont: {f'"{theme.font}"' if theme.font else 'nil'},",
        f"        designedFor: {f'"{theme.mode}"' if theme.mode else 'nil'},",
        f"        pageTop: {dynamic(page['light'][0], page['dark'][0])},",
        f"        pageBottom: {dynamic(page['light'][1], page['dark'][1])},",
    ]
    lines += [f"        {swift}: {pair(swift, name)}," for swift, name in COLORS]
    # The Investments chart follows gains unless the theme gives it a colour.
    investments = [modes[mode]["--investments"] for mode in ("light", "dark")]
    if all(value == "var(--gain)" for value in investments):
        lines.append("        investments: nil,")
    elif any(value == "var(--gain)" for value in investments):
        fail(f"{theme.id}: --investments follows gains in one mode only")
    else:
        lines.append(f"        investments: {pair('investments', 'investments')},")
    lines.append("        chart: [")
    lines += [f"            {pair(name, name)}," for name in CHART]
    lines.append("        ],")

    glass = theme.id in GLASS
    radius = GLASS_RADIUS if glass else points(role("card-radius", "light"))
    border = [color(role("card-border", mode)) for mode in ("light", "dark")]
    if any(alpha not in (0, 1) for _, alpha in border) or border[0][1] != border[1][1]:
        fail(f"{theme.id}: unsupported --card-border")
    lines += [
        f"        cardSurface: .{'glass' if glass else 'solid'},",
        f"        cardRadius: {swift_number(radius)},",
        f"        cardBorder: {dynamic(border[0][0], border[1][0]) if border[0][1] else 'nil'},",
        f"        cardShadow: {shadow_list(shadows(role('card-shadow', 'light'), theme.id))},",
        f"        cardShadowDark: {shadow_list(shadows(role('card-shadow', 'dark'), theme.id))}",
    ]
    return f"    static let {theme.id} = ThemeTokens(\n" + "\n".join(lines) + "\n    )\n"


def generate() -> str:
    shared = palette()
    base = Theme(BASE)
    found = sorted(path.stem for path in DEFINITIONS.glob("*.css"))
    if sorted(ORDER) != found:
        fail(f"ORDER lists {sorted(ORDER)}, the definitions are {found}")
    themes = {theme_id: Theme(theme_id) for theme_id in ORDER}
    ported = [theme_id for theme_id in ORDER if theme_id in PORTED]
    out = [
        "// Generated by scripts/generate-themes.py from",
        "// apps/frontend/src/themes/definitions. Do not edit.",
        "import SwiftUI",
        "",
        "extension ThemeTokens {",
    ]
    out += [emit(themes[theme_id], base, shared) for theme_id in ported]
    out.append("    /// The themes this app draws, in the web picker's order.")
    out.append(f"    static let all = [{', '.join(ported)}]")
    out.append("")
    out.append("    /// The web's themes this app does not draw yet. A profile saved on one")
    out.append("    /// shows the default theme and keeps its choice.")
    out.append("    static let notPorted: [(id: String, name: String)] = [")
    out += [f'        ("{theme_id}", "{themes[theme_id].name}"),' for theme_id in ORDER if theme_id not in PORTED]
    out.append("    ]")
    out.append("}")
    return "\n".join(out) + "\n"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    arguments = parser.parse_args()
    generated = generate()
    if arguments.check:
        if not arguments.out.exists() or arguments.out.read_text() != generated:
            fail(f"{arguments.out.relative_to(REPO_ROOT)} is stale: run apps/apple/scripts/generate-themes.py")
        return
    arguments.out.parent.mkdir(parents=True, exist_ok=True)
    arguments.out.write_text(generated)
    print(f"Wrote {arguments.out.relative_to(REPO_ROOT)}")


if __name__ == "__main__":
    main()
