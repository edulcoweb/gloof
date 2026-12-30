"""Writes crates/loof-core/assets/former-shipped-values.json: for each Theme gloof ships, the values
its earlier versions shipped and the current one no longer does, key by key.

The core reads it once, to tell a value an earlier gloof put in a user's document from a value the
user chose: the first is offered again by the update, the second stays theirs. Run it from the root
of the repository after changing a shipped Theme in crates/loof-core/src/themes.rs, and commit the
result with that change.
"""

import json
import re
import subprocess
import sys

SOURCE = "crates/loof-core/src/themes.rs"
TARGET = "crates/loof-core/assets/former-shipped-values.json"

CONST = re.compile(r"const ([A-Z0-9_]+): &\[\(&str, &str\)\] = &\[(.*?)\n\];", re.S)
PAIR = re.compile(r'\(\s*"([^"]+)"\s*,\s*"([^"]*)"\s*,?\s*\)', re.S)
PRESET = re.compile(r"BundledThemePreset \{(.*?)\n    \}", re.S)
FIELD_ID = re.compile(r'\bid: (?:"([^"]+)"|([A-Z_]+))')
FIELD_COLORS = re.compile(r"\bcolors: ([A-Z0-9_]+)")
BASE_ID = re.compile(r'const BASE_THEME_ID: &str = "([^"]+)";')


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True,
                          encoding="utf-8").stdout


def presets(text):
    """`{theme id: {key: value}}` of one version of the source."""
    consts = {name: dict(PAIR.findall(body)) for name, body in CONST.findall(text)}
    base = BASE_ID.search(text)
    names = {"BASE_THEME_ID": base.group(1) if base else "gloof"}
    out = {}
    for body in PRESET.findall(text):
        ident, colors = FIELD_ID.search(body), FIELD_COLORS.search(body)
        if not ident or not colors or colors.group(1) not in consts:
            continue
        theme = ident.group(1) or names.get(ident.group(2))
        if theme:
            out[theme] = consts[colors.group(1)]
    return out


# Format 17: the icon treatment of Applications became the treatment of each object. An
# earlier version is read as the core migrates a document, so that its values stay recognized.
ICON_TREATMENT_KEYS = [
    ("icons.enabled", "app-icons.enabled"),
    ("icons.tint-color", "app-icons.tint-color"),
    ("icons.tint", "app-icons.tint"),
    ("icons.saturation", "app-icons.saturation"),
    ("icons.brightness", "app-icons.brightness"),
    ("icons.contrast", "app-icons.contrast"),
    ("icons.grayscale", "app-icons.grayscale"),
    ("adaptive-icon-contrast.enabled", "adaptive-icon-contrast.enabled"),
]


def as_format_17(values):
    """`values` as `migrate_icon_treatment_to_objects` (crates/loof-core/src/themes.rs) leaves it."""
    values = dict(values)
    for module_key, object_key in ICON_TREATMENT_KEYS:
        root = f"modules.applications.{module_key}"
        common = values.get(root)
        for obj in ("bar", "dock"):
            own = values.pop(f"{obj}.modules.applications.{module_key}", None)
            value = common if own is None or own.strip() == "{" + root + "}" else own
            target = f"{obj}.{object_key}"
            if value is not None and target not in values:
                values[target] = value
        values.pop(root, None)
    return values


# Format 18: the Dock's radius, the border widths of the Dock and the popups and the
# Launcher's border width and padding became four members each (corners for the radius, sides for the
# rest). An earlier version is read as the core migrates a document: the value of the key is copied onto
# its members, a reference to a split key follows it, so that the values stay recognized.
CORNERS = ["top-left", "top-right", "bottom-right", "bottom-left"]
SIDES = ["top", "right", "bottom", "left"]
SPLIT_FRAME_KEYS = {
    "dock.frame.radius": CORNERS,
    "dock.frame.border.width": SIDES,
    "launcher.frame.padding": SIDES,
    "launcher.frame.border.width": SIDES,
    "surfaces.common.frame.border.width": SIDES,
    "surfaces.flyout.frame.border.width": SIDES,
    "surfaces.panel.frame.border.width": SIDES,
    "surfaces.overlay.frame.border.width": SIDES,
}
REFERENCE = re.compile(r"\{([a-z0-9.\-]+)\}")


def as_format_18(values):
    """`values` as `migrate_split_frame_keys` (crates/loof-core/src/themes.rs) leaves it, keeping the
    members that equal their default: only what an earlier version shipped is looked for."""
    values = dict(values)
    taken = {key: values.pop(key) for key in SPLIT_FRAME_KEYS if key in values}

    def follow(raw, index, members):
        def sub(match):
            other = SPLIT_FRAME_KEYS.get(match.group(1))
            if other is None:
                return match.group(0)
            same = other[index] if (other is CORNERS) == (members is CORNERS) else other[0]
            return "{" + match.group(1) + "." + same + "}"
        return REFERENCE.sub(sub, raw)

    for key, value in list(values.items()):
        values[key] = follow(value, 0, None)
    for key, raw in taken.items():
        members = SPLIT_FRAME_KEYS[key]
        for index, member in enumerate(members):
            values[f"{key}.{member}"] = follow(raw, index, members)
    return values


def main():
    current = presets(open(SOURCE, encoding="utf-8").read())
    # The values already listed stay: a history that does not go back far enough (a shallow clone, a
    # repository started from a copy) must not lose them.
    former = {}
    for theme, keys in json.load(open(TARGET, encoding="utf-8")).items():
        now = current.get(theme, {})
        for key, values in keys.items():
            kept = {value for value in values if key in now and now[key] != value}
            if kept:
                former.setdefault(theme, {})[key] = kept
    for commit in git("log", "--format=%H", "--", SOURCE).split():
        try:
            text = git("show", f"{commit}:{SOURCE}")
        except subprocess.CalledProcessError:
            continue
        for theme, values in presets(text).items():
            values = as_format_18(as_format_17(values))
            now = current.get(theme)
            if now is None:
                continue
            for key, value in values.items():
                # Only keys the Theme still ships: a key it gave up, or one an old format named
                # otherwise, cannot be told apart from a user's own.
                if key in now and now[key] != value:
                    former.setdefault(theme, {}).setdefault(key, set()).add(value)
    data = {theme: {key: sorted(values) for key, values in sorted(keys.items())}
            for theme, keys in sorted(former.items())}
    with open(TARGET, "w", encoding="utf-8", newline="\n") as out:
        json.dump(data, out, indent=2, ensure_ascii=False)
        out.write("\n")
    count = sum(len(values) for keys in data.values() for values in keys.values())
    print(f"{TARGET}: {count} former values in {len(data)} Themes")


if __name__ == "__main__":
    sys.exit(main())
