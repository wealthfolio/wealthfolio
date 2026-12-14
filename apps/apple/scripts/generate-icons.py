#!/usr/bin/env python3
"""Generate the app's Phosphor icons as template vector images.

Each icon is the web app's duotone glyph: the shapes the web draws inline in
packages/ui/src/components/ui/icons.tsx where it has one, otherwise the
duotone weight from @phosphor-icons/react (installed by `pnpm install`). Spending categories
take the Lucide outlines the web draws them with.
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

# asset name -> ("web", key in icons.tsx), ("ph", Phosphor icon name[, weight])
# or ("lucide", Lucide icon name)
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
    "ph-sidebar": ("lucide", "panel-left-open"),
    "ph-caret-down": ("ph", "CaretDown", "bold"),
    "ph-list-filter": ("lucide", "list-filter"),
    "ph-list-collapse": ("lucide", "list-collapse"),
    "ph-group": ("lucide", "group"),
    "ph-cloud-off": ("web", "CloudOff"),
    "ph-dots-three": ("lucide", "ellipsis"),
    "ph-pin": ("lucide", "pin"),
    "ph-pin-off": ("lucide", "pin-off"),
    # Profiles: chooser and menu.
    "ph-lock": ("ph", "Lock"),
    "ph-profile": ("ph", "User"),
    "ph-user": ("lucide", "user"),
    "ph-users": ("lucide", "users"),
    "ph-caret-up-down": ("lucide", "chevrons-up-down"),
    "ph-lock-outline": ("lucide", "lock"),
    # Launcher, in the Lucide outlines the web draws it with.
    "ph-plus-outline": ("lucide", "plus"),
    "ph-refresh": ("lucide", "refresh-ccw"),
    "ph-sun": ("lucide", "sun"),
    "ph-moon": ("lucide", "moon"),
    "ph-monitor": ("lucide", "monitor"),
    "ph-clock": ("lucide", "clock"),
    "ph-bitcoin": ("lucide", "bitcoin"),
    # Dashboards: period arrows and calendar, actions, cards.
    "ph-calendar": ("ph", "CalendarDots"),
    "ph-dots-three-vertical": ("ph", "DotsThreeOutlineVertical"),
    "ph-briefcase": ("ph", "Briefcase"),
    "ph-clock-counter-clockwise": ("ph", "ClockCounterClockwise"),
    "ph-arrow-up-right": ("ph", "ArrowUpRight", "bold"),
    "ph-arrow-down-left": ("ph", "ArrowDownLeft", "bold"),
    "ph-arrows-left-right": ("ph", "ArrowsLeftRight"),
    "ph-chart-bar": ("ph", "ChartBar"),
    "ph-credit-card": ("ph", "CreditCard"),
    "ph-check-circle": ("ph", "CheckCircle"),
    "ph-flow": ("ph", "FlowArrow"),
    "ph-link": ("ph", "LinkSimple"),
    "ph-squares": ("ph", "SquaresFour"),
    # Pointing forward: mirrored in right-to-left languages.
    "ph-caret-right": ("ph", "CaretRight", "bold"),
    "ph-arrow-right": ("ph", "ArrowRight", "bold"),
    "ph-caret-left": ("ph", "CaretLeft", "bold"),
}

MIRRORED = {"ph-caret-left", "ph-caret-right", "ph-arrow-right"}

# Spending category icons by the name the database stores
# (features/spending/lib/category-icons.ts). `category-Tag` stands in for
# an unknown one.
CATEGORY_ICONS = {
    "AlertCircle": ("lucide", "circle-alert"),
    "Award": ("lucide", "award"),
    "Banknote": ("lucide", "banknote"),
    "Briefcase": ("lucide", "briefcase"),
    "Building": ("lucide", "building-2"),
    "Calendar": ("lucide", "calendar-days"),
    "Car": ("ph", "CarProfile"),
    "Code": ("lucide", "code"),
    "Coffee": ("lucide", "coffee"),
    "CreditCard": ("lucide", "credit-card"),
    "DollarSign": ("lucide", "dollar-sign"),
    "Dumbbell": ("lucide", "dumbbell"),
    "Eye": ("ph", "Eye"),
    "FileText": ("lucide", "file-text"),
    "Film": ("lucide", "film"),
    "Fuel": ("lucide", "fuel"),
    "Gamepad2": ("lucide", "gamepad-2"),
    "Gift": ("lucide", "gift"),
    "Globe": ("lucide", "globe"),
    "GraduationCap": ("lucide", "graduation-cap"),
    "Heart": ("lucide", "heart"),
    "Home": ("ph", "House"),
    "Laptop": ("lucide", "laptop"),
    "Lightbulb": ("lucide", "lightbulb"),
    "MoreHorizontal": ("lucide", "ellipsis"),
    "Palette": ("lucide", "palette"),
    "ParkingCircle": ("lucide", "circle-parking"),
    "Percent": ("lucide", "percent"),
    "PiggyBank": ("lucide", "piggy-bank"),
    "Pill": ("lucide", "pill"),
    "Plane": ("lucide", "plane"),
    "Receipt": ("lucide", "receipt"),
    "RotateCcw": ("lucide", "rotate-ccw"),
    "Shield": ("lucide", "shield"),
    "Shirt": ("lucide", "shirt"),
    "ShoppingBag": ("lucide", "shopping-bag"),
    "ShoppingCart": ("lucide", "shopping-cart"),
    "Smartphone": ("lucide", "smartphone"),
    "Smile": ("lucide", "smile"),
    "Sofa": ("lucide", "sofa"),
    "Stethoscope": ("lucide", "stethoscope"),
    "Tag": ("ph", "Tag"),
    "Target": ("lucide", "target"),
    "Train": ("lucide", "tram-front"),
    "TrendingUp": ("lucide", "trending-up"),
    "Truck": ("lucide", "truck"),
    "Tv": ("lucide", "tv"),
    "User": ("lucide", "user"),
    "UtensilsCrossed": ("lucide", "utensils-crossed"),
    "Wifi": ("lucide", "wifi"),
    "Wine": ("lucide", "wine"),
    "Wrench": ("lucide", "wrench"),
}
ICONS |= {f"category-{name}": icon for name, icon in CATEGORY_ICONS.items()}

ELEMENT = re.compile(r'createElement\(\s*"(\w+)",\s*\{(.*?)\}\s*\)', re.S)
PROP = re.compile(r'(\w+):\s*"([^"]*)"')


LUCIDE_NODE = re.compile(r'\[\s*"(\w+)",\s*\{(.*?)\}\s*\]', re.S)
LUCIDE_ALIAS = re.compile(r"export \{ default \} from '\./([\w-]+)\.mjs'")
LUCIDE_PROP = re.compile(r'"?([\w-]+)"?:\s*"([^"]*)"')


def installed(package: str, folder: str) -> Path:
    store = package.replace("/", "+")
    for base in (ROOT, ROOT.parents[2]):  # this checkout, or the main one for a worktree
        hits = glob.glob(str(base / f"node_modules/.pnpm/{store}@*/node_modules/{package}/{folder}"))
        if hits:
            return Path(sorted(hits)[-1])
    raise SystemExit(f"{package} not found: run pnpm install")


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


def from_lucide(icons: Path, name: str) -> str:
    """The outline on Phosphor's 256-unit canvas, so both sets share a size."""
    source = (icons / f"{name}.mjs").read_text()
    if alias := LUCIDE_ALIAS.search(source):
        return from_lucide(icons, alias.group(1))
    nodes = LUCIDE_NODE.findall(source)
    if not nodes:
        raise SystemExit(f"no shapes in {name}")
    shapes = "".join(
        "<{} {}/>".format(tag, " ".join(f'{k}="{v}"' for k, v in LUCIDE_PROP.findall(props) if k != "key"))
        for tag, props in nodes
    )
    scale = 256 / 24
    return (
        f'<g transform="scale({scale:.4f})" fill="none" stroke="#000000" stroke-width="2" '
        f'stroke-linecap="round" stroke-linejoin="round">{shapes}</g>'
    )


def from_web(key: str) -> str:
    source = WEB_ICONS.read_text()
    match = re.search(r"\n  " + key + r": \(\{.*?<svg.*?>(.*?)</svg>", source, re.S)
    if not match:
        raise SystemExit(f"no inline svg for {key}")
    body = re.sub(r"></(path|circle|rect|line|polyline)>", "/>", match.group(1))
    return re.sub(r"\s+", " ", body).strip()


def main() -> None:
    defs = installed("@phosphor-icons/react", "dist/defs")
    lucide = installed("lucide-react", "dist/esm/icons")
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    (OUT / "Contents.json").write_text(
        json.dumps({"info": {"author": "xcode", "version": 1}, "properties": {"provides-namespace": False}}, indent=2)
        + "\n"
    )
    for asset, (kind, key, *weight) in ICONS.items():
        if kind == "web":
            shapes = from_web(key)
        elif kind == "lucide":
            shapes = from_lucide(lucide, key)
        else:
            shapes = from_phosphor(defs, key, *weight)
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
