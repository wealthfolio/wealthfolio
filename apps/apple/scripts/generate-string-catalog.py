#!/usr/bin/env python3
"""Generates the app's String Catalog from the web app's locale files.

One source for every string: apps/frontend/src/i18n/locales/<locale>/<ns>.json
(plus apps/apple/Localization/native/<locale>.json for the few strings only the
native app uses) becomes App/Resources/Localizable.xcstrings.

Conversions
- Keys keep the web form `namespace:dotted.path` (native strings: `native:…`).
- i18next plurals (`key_one`, `key_few`, … `key_other`) become one key with
  plural variations, so Arabic gets its six categories.
- `{{name}}` placeholders become positional specifiers numbered in the order
  they first appear in English: `%1$@`, or `%1$lld` for `count`. Translations
  may reorder them. Swift formats with `String.localizedStringWithFormat`.
- i18next nesting (`$t(...)`) and formatting suffixes (`{{x, number}}`) are not
  supported; such keys are skipped with a warning.

Usage: generate-string-catalog.py [--namespaces ns1,ns2] [--out PATH]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

APPLE_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = APPLE_DIR.parent.parent
WEB_LOCALES = REPO_ROOT / "apps" / "frontend" / "src" / "i18n" / "locales"
NATIVE_LOCALES = APPLE_DIR / "Localization" / "native"
DEFAULT_OUT = APPLE_DIR / "App" / "Resources" / "Localizable.xcstrings"
SOURCE_LANGUAGE = "en"
# The namespaces the native screens read. Others stay out of the bundle.
DEFAULT_NAMESPACES = [
    "common",
    "dashboard",
    "spending",
    "goals",
    "holdings",
    "asset",
    "account",
    "activity",
    "performance",
    "insights",
    "settings",
    "taxonomies",
    "onboarding",
    "ui",
]
PLURAL_CATEGORIES = ("zero", "one", "two", "few", "many", "other")
PLACEHOLDER = re.compile(r"\{\{\s*([A-Za-z0-9_.]+)\s*\}\}")
UNSUPPORTED = re.compile(r"\$t\(|\{\{[^}]*,[^}]*\}\}")


def flatten(prefix: str, node: object, out: dict[str, str]) -> None:
    if isinstance(node, dict):
        for key, value in node.items():
            flatten(f"{prefix}.{key}" if prefix else key, value, out)
    elif isinstance(node, str):
        out[prefix] = node


def load_locale(locale: str, namespaces: list[str]) -> dict[str, str]:
    strings: dict[str, str] = {}
    for namespace in namespaces:
        path = WEB_LOCALES / locale / f"{namespace}.json"
        if not path.exists():
            continue
        flat: dict[str, str] = {}
        flatten("", json.loads(path.read_text(encoding="utf-8")), flat)
        strings.update({f"{namespace}:{key}": value for key, value in flat.items()})
    native = NATIVE_LOCALES / f"{locale}.json"
    if native.exists():
        flat = {}
        flatten("", json.loads(native.read_text(encoding="utf-8")), flat)
        strings.update({f"native:{key}": value for key, value in flat.items()})
    return strings


def plural_bases(source: dict[str, str]) -> set[str]:
    """Keys the source language pluralizes (`key_one` and `key_other`).

    A lone `_other` suffix is an ordinary key, such as `account:type_other`.
    """
    return {
        key[: -len("_other")]
        for key in source
        if key.endswith("_other") and key[: -len("_other")] + "_one" in source
    }


def split_plural(key: str, bases: set[str]) -> tuple[str, str | None]:
    base, _, suffix = key.rpartition("_")
    if base in bases and suffix in PLURAL_CATEGORIES:
        return base, suffix
    return key, None


def group(strings: dict[str, str], bases: set[str]) -> dict[str, dict[str | None, str]]:
    grouped: dict[str, dict[str | None, str]] = {}
    for key, value in strings.items():
        base, category = split_plural(key, bases)
        grouped.setdefault(base, {})[category] = value
    return grouped


def placeholder_order(forms: dict[str | None, str]) -> list[str]:
    order: list[str] = []
    for category in (None, *PLURAL_CATEGORIES):
        text = forms.get(category)
        if text is None:
            continue
        for name in PLACEHOLDER.findall(text):
            if name not in order:
                order.append(name)
    return order


def to_format(text: str, order: list[str]) -> str:
    text = text.replace("%", "%%")

    def replace(match: re.Match[str]) -> str:
        name = match.group(1)
        index = order.index(name) + 1 if name in order else len(order) + 1
        return f"%{index}$lld" if name == "count" else f"%{index}$@"

    return PLACEHOLDER.sub(replace, text)


def unit(value: str) -> dict:
    return {"stringUnit": {"state": "translated", "value": value}}


def localization(forms: dict[str | None, str], order: list[str]) -> dict | None:
    if None in forms and len(forms) == 1:
        return unit(to_format(forms[None], order))
    plural = {
        category: unit(to_format(forms[category], order))
        for category in PLURAL_CATEGORIES
        if category in forms
    }
    if "other" not in plural:
        return None
    return {"variations": {"plural": plural}}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--namespaces", default=",".join(DEFAULT_NAMESPACES))
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    args = parser.parse_args()
    namespaces = [ns.strip() for ns in args.namespaces.split(",") if ns.strip()]

    locales = sorted(p.name for p in WEB_LOCALES.iterdir() if p.is_dir())
    if SOURCE_LANGUAGE not in locales:
        print(f"error: no '{SOURCE_LANGUAGE}' locale in {WEB_LOCALES}", file=sys.stderr)
        return 1
    loaded = {locale: load_locale(locale, namespaces) for locale in locales}
    bases = plural_bases(loaded[SOURCE_LANGUAGE])
    grouped = {locale: group(strings, bases) for locale, strings in loaded.items()}
    source = grouped[SOURCE_LANGUAGE]

    catalog: dict = {"sourceLanguage": SOURCE_LANGUAGE, "strings": {}, "version": "1.0"}
    skipped = 0
    for key in sorted(source):
        if any(UNSUPPORTED.search(text) for text in source[key].values()):
            skipped += 1
            continue
        order = placeholder_order(source[key])
        # Xcode needs the number in a plural string, and L10n.plural passes it
        # as `count`: plurals keyed on another value are left out.
        if key in bases and "count" not in order:
            skipped += 1
            continue
        localizations = {}
        for locale in locales:
            forms = grouped[locale].get(key)
            if not forms:
                continue
            entry = localization(forms, order)
            if entry is not None:
                localizations[locale] = entry
        if SOURCE_LANGUAGE not in localizations:
            skipped += 1
            continue
        catalog["strings"][key] = {
            # Keys are looked up at run time; Xcode must not mark them stale.
            "extractionState": "manual",
            "localizations": localizations,
        }

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(
        json.dumps(catalog, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    print(
        f"Wrote {len(catalog['strings'])} keys for {len(locales)} locales to {args.out}"
        + (f" ({skipped} unsupported keys skipped)" if skipped else "")
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
