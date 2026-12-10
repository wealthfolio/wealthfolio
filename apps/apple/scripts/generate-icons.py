#!/usr/bin/env python3
"""Generate the app's Phosphor icons as template vector images.

Each icon is the web app's duotone glyph: the shapes the web draws inline in
packages/ui/src/components/ui/icons.tsx where it has one, otherwise the
duotone weight from @phosphor-icons/react (installed by `pnpm install`).
The 20% layer keeps its opacity, so a template image tinted by SwiftUI keeps
the two tones.

    python3 apps/apple/scripts/generate-icons.py
"""

import glob
import json
import re
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
WEB_ICONS = ROOT / "packages/ui/src/components/ui/icons.tsx"
OUT = ROOT / "apps/apple/App/Resources/Assets.xcassets/Phosphor"

# asset name -> ("web", key in icons.tsx) or ("ph", Phosphor icon name[, weight])
ICONS = {
    # Tab bar, as the web navigation draws it.
    "ph-dashboard": ("web", "Dashboard"),
    "ph-insights": ("web", "Insight"),
    "ph-holdings": ("web", "Holdings"),
    "ph-activities": ("web", "Activity"),
    "ph-more": ("web", "CirclesFour"),
    # Dashboard pages, as portfolio-page.tsx draws them.
    "ph-trend-up": ("ph", "TrendUp"),
    "ph-wallet": ("ph", "Wallet"),
    "ph-hand-coins": ("ph", "HandCoins"),
    # Insights pages.
    "ph-chart-pie": ("ph", "ChartPieSlice"),
    # More menu.
    "ph-goals": ("web", "Goals"),
    "ph-assistant": ("ph", "Sparkle"),
    "ph-connect": ("web", "CloudSync2"),
    "ph-settings": ("web", "Settings"),
    "ph-addons": ("web", "Addons"),
    # Activity types.
    "ph-plus": ("ph", "Plus", "bold"),
    "ph-minus": ("ph", "Minus", "bold"),
    "ph-currency-dollar": ("ph", "CurrencyDollar"),
    "ph-percent": ("ph", "Percent"),
    "ph-arrow-down": ("ph", "ArrowDown", "bold"),
    "ph-arrow-up": ("ph", "ArrowUp", "bold"),
    "ph-receipt": ("ph", "Receipt"),
    "ph-bank": ("ph", "Bank"),
    "ph-arrows-split": ("ph", "ArrowsSplit"),
    "ph-circle": ("ph", "Circle"),
    # Actions and states.
    "ph-pencil": ("ph", "PencilSimple"),
    "ph-trash": ("ph", "Trash"),
    "ph-dots-three-circle": ("ph", "DotsThreeCircle"),
    "ph-list-bullets": ("ph", "ListBullets"),
    "ph-magnifying-glass": ("web", "Search2"),
    "ph-check": ("ph", "Check", "bold"),
    "ph-x": ("ph", "X", "bold"),
    "ph-eye": ("ph", "Eye"),
    "ph-eye-slash": ("ph", "EyeSlash"),
    "ph-warning": ("ph", "Warning"),
    "ph-warning-circle": ("ph", "WarningCircle"),
    "ph-arrows-clockwise": ("ph", "ArrowsClockwise"),
    "ph-hourglass": ("ph", "Hourglass"),
    "ph-tray": ("ph", "Tray"),
    "ph-info": ("ph", "Info"),
    # Desktop layout: sidebar toggle, account groups, holdings filter.
    "ph-sidebar": ("ph", "SidebarSimple"),
    "ph-caret-down": ("ph", "CaretDown", "bold"),
    "ph-funnel": ("ph", "FunnelSimple"),
    "ph-stack": ("ph", "Stack"),
    # Profile chooser: a locked profile.
    "ph-lock": ("ph", "Lock"),
    # Pointing forward: mirrored in right-to-left languages.
    "ph-caret-right": ("ph", "CaretRight", "bold"),
    "ph-arrow-right": ("ph", "ArrowRight", "bold"),
}

MIRRORED = {"ph-caret-right", "ph-arrow-right"}

ELEMENT = re.compile(r'createElement\(\s*"(\w+)",\s*\{(.*?)\}\s*\)', re.S)
PROP = re.compile(r'(\w+):\s*"([^"]*)"')


def phosphor_defs() -> Path:
    for base in (ROOT, ROOT.parents[2]):  # this checkout, or the main one for a worktree
        hits = glob.glob(
            str(base / "node_modules/.pnpm/@phosphor-icons+react@*/node_modules/@phosphor-icons/react/dist/defs")
        )
        if hits:
            return Path(sorted(hits)[-1])
    raise SystemExit("@phosphor-icons/react not found: run pnpm install")


WEIGHTS = ["bold", "duotone", "fill", "light", "regular", "thin"]


def from_phosphor(defs: Path, name: str, weight: str = "duotone") -> str:
    source = (defs / f"{name}.es.js").read_text()
    start = source.index(f'"{weight}"')
    following = WEIGHTS[WEIGHTS.index(weight) + 1 :]
    ends = [source.find(f'"{w}"', start) for w in following]
    end = min([e for e in ends if e != -1], default=len(source))
    shapes = []
    for tag, props in ELEMENT.findall(source[start:end]):
        if tag == "Fragment":
            continue
        attrs = " ".join(f'{k}="{v}"' for k, v in PROP.findall(props))
        shapes.append(f"<{tag} {attrs}/>")
    if not shapes:
        raise SystemExit(f"no {weight} shapes in {name}")
    return "".join(shapes)


def from_web(key: str) -> str:
    source = WEB_ICONS.read_text()
    match = re.search(r"\n  " + key + r": \(\{.*?<svg.*?>(.*?)</svg>", source, re.S)
    if not match:
        raise SystemExit(f"no inline svg for {key}")
    body = re.sub(r"></(path|circle|rect|line|polyline)>", "/>", match.group(1))
    return re.sub(r"\s+", " ", body).strip()


def main() -> None:
    defs = phosphor_defs()
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    (OUT / "Contents.json").write_text(
        json.dumps({"info": {"author": "xcode", "version": 1}, "properties": {"provides-namespace": False}}, indent=2)
        + "\n"
    )
    for asset, (kind, key, *weight) in ICONS.items():
        shapes = from_web(key) if kind == "web" else from_phosphor(defs, key, *weight)
        image = {"filename": f"{asset}.svg", "idiom": "universal"}
        if asset in MIRRORED:
            image["language-direction"] = "left-to-right"
        folder = OUT / f"{asset}.imageset"
        folder.mkdir()
        (folder / f"{asset}.svg").write_text(
            '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" '
            f'viewBox="0 0 256 256" fill="#000000">{shapes}</svg>\n'
        )
        (folder / "Contents.json").write_text(
            json.dumps(
                {
                    "images": [image],
                    "info": {"author": "xcode", "version": 1},
                    "properties": {"preserves-vector-representation": True, "template-rendering-intent": "template"},
                },
                indent=2,
            )
            + "\n"
        )
    print(f"Wrote {len(ICONS)} icons to {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
