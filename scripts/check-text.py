"""Refuses the text this repository does not accept: another language than English, a reference to a
document or an issue its readers cannot open, a personal path.

    python scripts/check-text.py          # the files git tracks
    python scripts/check-text.py <folder> # every file of a folder

The word lists are deliberately short: they catch a sentence, not a word. A line that has to hold
such a text (a test of the guard on the help texts, the name of a place) is listed in ALLOWED.
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKIPPED_SUFFIXES = {'.png', '.ico', '.lock', '.ttf', '.otf', '.gloof-module', '.gloof-theme'}
# Texts and data of third parties, kept as their authors wrote them.
SKIPPED = re.compile(r'^(LICENSE|THIRD-PARTY-NOTICES\.md|licenses/(texts/|third-party\.json)'
                     r'|crates/loof-icons/catalog/|crates/loof-style/assets/icon-packs/'
                     r'|scripts/check-text\.py$)')
FRENCH = re.compile(
    r"\b(le|la|les|des|une|du|aux|est|sont|dans|pour|avec|qui|que|sur|pas|cette|mais|ses|leur|sans|sous"
    r"|entre|déjà|voir|puis|aussi|tous|toute|être|fenêtre|réglage|fichier|barre|écran|selon|depuis)\b", re.I)
FRENCH_LETTER = re.compile(r"\b[dlnsjcq]['’](?=[a-zàâéèêîôù]{3,})|[a-z][éèêàùç][a-z]|\b[éèêà][a-z]", re.I)
RULES = [
    ('internal reference', re.compile(r'\bADR[ -]\d+|\bTASK-\d|(?<![\w"\'&#])#(?!(\d)\1\1\b)\d{2,4}\b(?!["\'])|edulcoweb/loof\b')),
    ('personal path', re.compile(r'[Uu]sers[\\/]+(yann|xhi)|\b[ET]:[\\/]+(PERSO|worktrees|builds|repo)\b', re.I)),
]
# (path, text of the line): what may stay, and nothing else.
ALLOWED = [
    # The guards on the help texts of Settings are tested on the references they refuse.
    ('crates/loof-registry/build_support/wording.rs', 'ADR'),
    ('crates/loof-registry/tests/wording_tests.rs', ''),
    ('crates/loof-settings-model/src/all_settings.rs', 'plain_words('),
    ('crates/loof-settings-model/src/objects.rs', 'ADR'),
    ('crates/loof-settings/src/advanced/help.rs', 'ADR'),
]


def is_french(line):
    words = len(set(word.lower() for word in FRENCH.findall(line)))
    return words >= 3 or (words >= 1 and FRENCH_LETTER.search(line) is not None)


def files(folder):
    if folder:
        return sorted(p for p in folder.rglob('*') if p.is_file() and '.git' not in p.parts)
    names = subprocess.run(['git', 'ls-files', '-z'], cwd=ROOT, check=True, capture_output=True).stdout
    return [ROOT / name for name in names.decode('utf-8').split('\0') if name]


def main():
    folder = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else None
    refused = 0
    for path in files(folder):
        name = path.relative_to(folder or ROOT).as_posix()
        if path.suffix in SKIPPED_SUFFIXES or SKIPPED.match(name) or not path.is_file():
            continue
        try:
            lines = path.read_text(encoding='utf-8').splitlines()
        except UnicodeDecodeError:
            continue
        for number, line in enumerate(lines, 1):
            if any(name == file and text in line for file, text in ALLOWED):
                continue
            reasons = [label for label, rule in RULES if rule.search(line)]
            if is_french(line):
                reasons.append('not English')
            if reasons:
                refused += 1
                print(f'{name}:{number}: {", ".join(reasons)}: {line.strip()[:160]}')
    if refused:
        sys.exit(f'{refused} line(s) refused.')
    print('Every text is in English, without internal reference or personal path.')


if __name__ == '__main__':
    main()
