"""Generates the product host's patched GPUI in target/gpui-vendor, without UI.

Single source: third_party/gpui (archives, patches, added modules). The result is compared
file by file against the reviewed manifest; a divergence refuses the generation. A folder
already generated from the same inputs is kept as is; if the inputs changed, the new version is
generated and verified separately, then replaces the old one, which stays intact on failure.

Requires Python >= 3.12 and Git. The archives come from the Cargo cache, or from crates.io.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'third_party/gpui'
MANIFEST = SOURCE / 'expected-sources.sha256.json'
# Modules added to the gpui crate, in the order in which gpui.rs declares them
# (its final fingerprint depends on it). (module, Windows-only)
MODULES = [
    ('loof_input_scene', False),
    ('loof_resource_slot', True),
    ('loof_bridge_contract', True),
    ('loof_presentation', True),
]


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_json(path):
    return json.loads(path.read_text(encoding='utf-8'))


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + '\n', encoding='utf-8', newline='\n')


def patches():
    return sorted((SOURCE / 'patches').glob('*.patch'))


def inputs_stamp():
    """Fingerprint of all the inputs: manifests, patches and added modules."""
    files = [SOURCE / 'sources.json', MANIFEST, *patches(),
             *(SOURCE / 'modules' / f'{module}.rs' for module, _ in MODULES)]
    return {path.relative_to(ROOT).as_posix(): sha(path) for path in files}


def pin_line_endings():
    """Forces core.autocrlf=false for the `git apply` runs launched outside a repository.

    Outside a repository, git follows the system configuration; Git for Windows often sets
    core.autocrlf=true there and then rewrites the patches as CRLF, which makes the
    fingerprints diverge.
    """
    index = int(os.environ.get('GIT_CONFIG_COUNT', '0'))
    os.environ[f'GIT_CONFIG_KEY_{index}'] = 'core.autocrlf'
    os.environ[f'GIT_CONFIG_VALUE_{index}'] = 'false'
    os.environ['GIT_CONFIG_COUNT'] = str(index + 1)


def extract_archives(work):
    """Extracts the pinned crates into work/vendor, each checked before extraction."""
    cargo_home = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo'))
    archives = work / 'archives'
    archives.mkdir(parents=True)
    for item in read_json(SOURCE / 'sources.json'):
        name = f'{item["name"]}-{item["version"]}'
        archive = archives / f'{name}.crate'
        cached = list((cargo_home / 'registry/cache').glob(f'*/{name}.crate'))
        if cached:
            shutil.copyfile(cached[0], archive)
        else:
            with urllib.request.urlopen(item['url'], timeout=120) as response:
                archive.write_bytes(response.read())
        if sha(archive) != item['sha256']:
            raise RuntimeError(f'Archive different from the reviewed source: {name}')
        with tarfile.open(archive) as package:
            package.extractall(work / 'vendor', filter='data')


def apply_patches(work):
    for patch in patches():
        for check in (['--check'], []):
            subprocess.run(['git', 'apply', *check, str(patch)], cwd=work, check=True)


def add_modules(work):
    gpui = work / 'vendor/gpui-0.2.2/src'
    for module, windows_only in MODULES:
        shutil.copyfile(SOURCE / 'modules' / f'{module}.rs', gpui / f'{module}.rs')
        cfg = '#[cfg(target_os = "windows")]\n' if windows_only else ''
        with (gpui / 'gpui.rs').open('a', encoding='utf-8', newline='\n') as file:
            file.write(f'\n{cfg}#[allow(missing_docs)]\npub mod {module};\n')


def generate(work):
    """Rebuilds the sources in `work` and returns their fingerprints."""
    pin_line_endings()
    extract_archives(work)
    apply_patches(work)
    add_modules(work)
    return {p.relative_to(work).as_posix(): sha(p) for p in sorted((work / 'vendor').rglob('*')) if p.is_file()}


def verify(inventory):
    expected = read_json(MANIFEST)
    if inventory != expected:
        differing = sorted(set(inventory.items()) ^ set(expected.items()))[:5]
        raise RuntimeError(f'Generated GPUI differs from the reviewed sources: {differing}')


def install(work, destination, inventory):
    """Moves the verified sources into place; the old version goes only once they are there."""
    previous = destination.with_name(destination.name + '.previous')
    if destination.exists():
        if previous.exists():
            shutil.rmtree(previous)
        destination.rename(previous)
        print(f'GPUI generated from other inputs replaced: {destination}')
    destination.mkdir(parents=True)
    (work / 'vendor').rename(destination / 'vendor')
    write_json(destination / 'source-inventory.json', inventory)
    write_json(destination / 'inputs.json', inputs_stamp())
    shutil.rmtree(work)
    if previous.exists():
        shutil.rmtree(previous)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--destination', type=Path, default=ROOT / 'target/gpui-vendor')
    parser.add_argument('--update-manifest', action='store_true',
                        help='accept the generated sources as reviewed, after a change of patch or module')
    options = parser.parse_args()
    destination = options.destination.resolve()
    stamp_file = destination / 'inputs.json'
    if not options.update_manifest and stamp_file.is_file() and read_json(stamp_file) == inputs_stamp():
        print(f'GPUI already generated and up to date: {destination}')
        return
    work = destination.with_name(destination.name + '.work')
    # Draft of an interrupted generation: entirely derived from the inputs, so it is recreated.
    if work.exists():
        shutil.rmtree(work)
    inventory = generate(work)
    if options.update_manifest:
        write_json(MANIFEST, inventory)
    verify(inventory)
    install(work, destination, inventory)
    print(f'GPUI generated: {destination} ({len(inventory)} files verified)')


if __name__ == '__main__':
    main()
