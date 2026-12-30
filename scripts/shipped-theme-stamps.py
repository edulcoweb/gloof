"""Writes crates/loof-core/assets/shipped-theme-stamps.json: for each Theme and layer gloof ships,
the fingerprint of its values and the gloof release that shipped them first.

No version of a shipped Theme is kept by hand. A Theme whose values changed since its stamp gets a
new fingerprint, with the release given by --version, or none (null) when the script runs without
it: the Theme then waits for the next release. Before a release, run it with the version of that
release, which also stamps the Themes still waiting, and commit the result: package.ps1 runs it
with --check and refuses to package while a stamp is missing, so that the release is built from
a clean tree. The other Themes are left as they are.

Run it from the root of the repository after changing a shipped Theme in
crates/loof-core/src/themes.rs (a test of the core fails until then), and commit the result with
that change:

    python scripts/shipped-theme-stamps.py
    python scripts/shipped-theme-stamps.py --version 0.1.0-beta.11
    python scripts/shipped-theme-stamps.py --version 0.1.0-beta.11 --check

The fingerprint is the one of `content_fingerprint` in the core: SHA-256 of the values sorted by
key, one `key<TAB>value<LF>` line each, UTF-8.
"""

import argparse
import hashlib
import json
import os
import re
import sys

SOURCE = "crates/loof-core/src/themes.rs"
TARGET = "crates/loof-core/assets/shipped-theme-stamps.json"

CONST = re.compile(r"const ([A-Z0-9_]+): &\[\(&str, &str\)\] = &\[(.*?)\n\];", re.S)
PAIR = re.compile(r'\(\s*"([^"]+)"\s*,\s*"([^"]*)"\s*,?\s*\)', re.S)
PRESETS = re.compile(r"const BUNDLED_THEME_PRESETS: &\[BundledThemePreset\] = &\[(.*?)\n\];", re.S)
LAYERS = re.compile(r"const BUNDLED_THEME_LAYERS: &\[BundledThemeLayer\] = &\[(.*?)\n\];", re.S)
PRESET = re.compile(r"BundledThemePreset \{(.*?)\n    \}", re.S)
LAYER = re.compile(r"BundledThemeLayer \{(.*?)\n    \}", re.S)
FIELD_ID = re.compile(r'\bid: (?:"([^"]+)"|([A-Z_]+))')
FIELD_COLORS = re.compile(r"\bcolors: ([A-Z0-9_]+)")
FIELD_INLINE_COLORS = re.compile(r"\bcolors: &\[(.*)\]", re.S)
FIELD_VALUES = re.compile(r"\bvalues: &\[(.*)\]", re.S)
STRING_CONST = re.compile(r'const ([A-Z0-9_]+): &str = "([^"]+)";')
VERSION = re.compile(r"^\d+\.\d+\.\d+([-.][0-9A-Za-z.-]+)?$")


def fail(message):
    print(f"shipped-theme-stamps: {message}", file=sys.stderr)
    sys.exit(1)


def pairs(body, where):
    # The values are plain string literals: an escape would read otherwise here than in Rust.
    if "\\" in body:
        fail(f"{where} holds an escaped string, which this script does not read")
    return dict(PAIR.findall(body))


def shipped(text):
    """`{id: {key: value}}` of the Themes and layers the source ships."""
    consts = {name: body for name, body in CONST.findall(text)}
    names = dict(STRING_CONST.findall(text))
    out = {}
    presets = PRESETS.search(text)
    layers = LAYERS.search(text)
    if not presets or not layers:
        fail(f"the shipped Themes were not found in {SOURCE}")
    for body in PRESET.findall(presets.group(1)):
        ident = FIELD_ID.search(body)
        theme = ident and (ident.group(1) or names.get(ident.group(2)))
        if not theme:
            fail(f"the id of a shipped Theme of {SOURCE} could not be read")
        # The values are a constant of the file, or written in place.
        named, inline = FIELD_COLORS.search(body), FIELD_INLINE_COLORS.search(body)
        if named and named.group(1) in consts:
            out[theme] = pairs(consts[named.group(1)], theme)
        elif inline:
            out[theme] = pairs(inline.group(1), theme)
        else:
            fail(f"the values of the shipped Theme `{theme}` could not be read")
    for body in LAYER.findall(layers.group(1)):
        ident, values = FIELD_ID.search(body), FIELD_VALUES.search(body)
        if not ident or not ident.group(1) or not values:
            fail(f"a shipped layer of {SOURCE} could not be read")
        out[ident.group(1)] = pairs(values.group(1), ident.group(1))
    return out


def fingerprint(values):
    text = "".join(f"{key}\t{values[key]}\n" for key in sorted(values))
    return "sha256:" + hashlib.sha256(text.encode("utf-8")).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--version", help="the gloof release being packaged")
    parser.add_argument(
        "--check",
        action="store_true",
        help="write nothing: fail when the stamps of --version are not the committed ones",
    )
    args = parser.parse_args()
    if args.check and args.version is None:
        fail("--check needs --version")
    if args.version is not None and not VERSION.match(args.version):
        fail(f"`{args.version}` is not a gloof version")

    with open(SOURCE, encoding="utf-8") as source:
        themes = shipped(source.read())
    try:
        with open(TARGET, encoding="utf-8") as target:
            stamps = json.load(target)
    except FileNotFoundError:
        stamps = {}

    result, notes = {}, []
    for theme in sorted(themes):
        now = fingerprint(themes[theme])
        stamp = stamps.get(theme)
        if stamp is None or stamp.get("fingerprint") != now:
            result[theme] = {"fingerprint": now, "gloof": args.version}
            notes.append(f"{theme}: changed, {args.version or 'waits for the next release'}")
        elif stamp.get("gloof") is None and args.version is not None:
            result[theme] = {"fingerprint": now, "gloof": args.version}
            notes.append(f"{theme}: stamped {args.version}")
        else:
            result[theme] = {"fingerprint": now, "gloof": stamp.get("gloof")}
    for theme in sorted(set(stamps) - set(themes)):
        notes.append(f"{theme}: no longer shipped, its stamp goes")

    body = json.dumps(result, indent=2, ensure_ascii=False) + "\n"
    try:
        with open(TARGET, encoding="utf-8") as target:
            unchanged = target.read() == body
    except FileNotFoundError:
        unchanged = False
    if unchanged:
        print(f"{TARGET}: up to date ({len(result)} Themes)")
        return 0
    if args.check:
        for note in notes:
            print(f"  {note}", file=sys.stderr)
        fail(
            f"{TARGET} does not carry the stamps of {args.version}: run "
            f"`python scripts/shipped-theme-stamps.py --version {args.version}` and commit it"
        )
    os.makedirs(os.path.dirname(TARGET), exist_ok=True)
    with open(TARGET, "w", encoding="utf-8", newline="\n") as out:
        out.write(body)
    for note in notes:
        print(f"  {note}")
    print(f"{TARGET}: written ({len(result)} Themes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
