#!/usr/bin/env node
// The third-party licences of gloof, from one source: cargo-about over the crates compiled
// into the shipped binaries, plus licenses/declared.json for what is not a crate (icons, palettes,
// programs, data). Writes licenses/third-party.json, which Settings embeds, and
// THIRD-PARTY-NOTICES.md, which the package carries.
//
//   node scripts/licenses.mjs           regenerate both files
//   node scripts/licenses.mjs --check   fail if either is stale, or a crate or component has no
//                                       known licence (CI and package.ps1)
//
// cargo-about runs with --frozen: the lock is the one checked in and nothing is fetched, so the
// output depends only on the repository and the registry cache (`cargo fetch --locked` in both
// workspaces first on a fresh machine). The GPUI workspace needs target/gpui-vendor
// (`python scripts/gpui-vendor.py`).

import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const LICENSES = join(ROOT, 'licenses');
const JSON_OUT = join(LICENSES, 'third-party.json');
const MD_OUT = join(ROOT, 'THIRD-PARTY-NOTICES.md');
const VENDOR = join(ROOT, 'target', 'gpui-vendor');

// The shipped binaries: gloof-core, gloof-jumplist and gloof-rescue in the product workspace,
// gloof-gpui-host and gloof-settings in the GPUI one (package.ps1).
const SCANS = [
  { manifest: 'crates/loof-core/Cargo.toml' },
  { manifest: 'crates/loof-jumplist/Cargo.toml' },
  { manifest: 'crates/loof-rescue/Cargo.toml' },
  { manifest: 'crates/loof-gpui-host/Cargo.toml', workspace: true },
];

// Declared components may name these besides the ones cargo-about accepts (licenses/about.toml).
const DECLARED_EXTRA = new Set(['CC-BY-4.0', 'NLOD-2.0']);

const check = process.argv.includes('--check');
const SCRATCH = mkdtempSync(join(tmpdir(), 'gloof-licenses-'));
process.on('exit', () => rmSync(SCRATCH, { recursive: true, force: true }));

function fail(message) {
  console.error(`licenses: ${message}`);
  process.exit(1);
}

function normalize(text) {
  return text.replace(/\r\n?/g, '\n').replace(/[ \t]+$/gm, '').replace(/^\n+/, '').trimEnd();
}

function acceptedLicences() {
  const toml = readFileSync(join(LICENSES, 'about.toml'), 'utf8');
  const block = toml.match(/^accepted\s*=\s*\[([\s\S]*?)\]/m);
  if (!block) fail('licenses/about.toml has no `accepted` list.');
  return new Set([...block[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]));
}

// cargo-about refuses to write to a pipe under PowerShell: it writes to a file of its own.
function runAbout(scan, index) {
  const output = join(SCRATCH, `about-${index}.json`);
  const args = ['about', 'generate', '--format', 'json', '--frozen', '--fail',
    '-c', join(LICENSES, 'about.toml'), '-m', join(ROOT, scan.manifest), '-o', output];
  if (scan.workspace) args.push('--workspace');
  return new Promise((done, reject) => {
    const child = spawn('cargo', args, { cwd: ROOT, stdio: ['ignore', 'pipe', 'pipe'] });
    const err = [];
    child.stdout.resume();
    child.stderr.on('data', (chunk) => err.push(chunk));
    child.on('error', (error) => reject(new Error(`cannot run cargo about (${error.message}); `
      + 'install it with `cargo install --locked cargo-about --version 0.9.3 --features cli`.')));
    child.on('close', (code) => {
      // eslint-disable-next-line no-control-regex
      const log = Buffer.concat(err).toString('utf8').replace(/\x1b\[[0-9;]*m/g, '');
      if (code !== 0) {
        reject(new Error(`cargo about failed on ${scan.manifest} (exit ${code}):\n${log.trim()}`));
        return;
      }
      for (const line of log.split('\n')) if (/\b(WARN|ERROR)\b/.test(line)) console.error(line.trim());
      resolveJson(readFileSync(output, 'utf8'), scan, done, reject);
    });
  });
}

function resolveJson(text, scan, done, reject) {
  try {
    done(JSON.parse(text));
  } catch (error) {
    reject(new Error(`cargo about gave no JSON for ${scan.manifest}: ${error.message}`));
  }
}

// A crate of the repository itself (a member of either workspace) is gloof's own code.
function isOwnCrate(pkg) {
  if (pkg.source) return false;
  const path = resolve(pkg.manifest_path);
  return path.startsWith(ROOT + sep) && !path.startsWith(VENDOR + sep);
}

// A licence text cargo-about wrote itself (the package has no file), or a package's file left as
// the template, keeps the template's copyright line (`<year> <copyright holders>`): it takes the
// notice declared for the crate, else its authors as its manifest gives them.
const PLACEHOLDER = /^Copyright\b.*<(?:year|copyright holders?|owner)>.*$/im;

function withCopyright(text, pkg, notice, licence) {
  const holders = notice?.length
    ? notice.join('\n')
    : `Copyright (c) the ${pkg.name} authors${authors(pkg)}`;
  if (PLACEHOLDER.test(text)) return text.replace(PLACEHOLDER, holders);
  if (notice?.length && !licence.source_path) return `${holders}\n\n${text}`;
  return text;
}

function authors(pkg) {
  const names = (pkg.authors ?? []).map((a) => a.replace(/\s*<[^>]*>/g, '').trim()).filter(Boolean);
  return names.length ? `: ${names.join(', ')}` : '';
}

function crateUrl(pkg) {
  return pkg.repository || pkg.homepage || `https://crates.io/crates/${pkg.name}`;
}

// Apache-2.0 §4(d): a crate's NOTICE file travels with the binary.
function noticeFiles(pkg) {
  const directory = dirname(pkg.manifest_path);
  if (!existsSync(directory)) return [];
  return readdirSync(directory)
    .filter((name) => /^NOTICE(\.(md|txt))?$/i.test(name))
    .sort()
    .map((name) => normalize(readFileSync(join(directory, name), 'utf8')));
}

async function main() {
  if (!existsSync(join(VENDOR, 'vendor'))) {
    fail('target/gpui-vendor is missing: run `python scripts/gpui-vendor.py` first.');
  }
  const accepted = acceptedLicences();
  const declared = JSON.parse(readFileSync(join(LICENSES, 'declared.json'), 'utf8'));
  const overrides = declared.crates ?? {};

  let reports;
  try {
    reports = await Promise.all(SCANS.map(runAbout));
  } catch (error) {
    fail(error.message);
  }

  // name@version -> crate entry; each licence it is used under, as { id, name, text }.
  const crates = new Map();
  const missing = new Set();
  for (const report of reports) {
    const covered = new Set();
    for (const licence of report.licenses) {
      if (!accepted.has(licence.id)) fail(`licence ${licence.id} is not accepted (licenses/about.toml).`);
      for (const { crate: pkg } of licence.used_by) {
        if (isOwnCrate(pkg)) continue;
        covered.add(pkg.id);
        const key = `${pkg.name}@${pkg.version}`;
        let entry = crates.get(key);
        if (!entry) {
          entry = { pkg, licences: new Map() };
          crates.set(key, entry);
        }
        const text = withCopyright(normalize(licence.text), pkg, overrides[pkg.name]?.notice, licence);
        entry.licences.set(`${licence.id}\u0000${text}`, { id: licence.id, name: licence.name, text });
      }
    }
    for (const { package: pkg } of report.crates) {
      if (!isOwnCrate(pkg) && !covered.has(pkg.id)) missing.add(`${pkg.name}@${pkg.version}`);
    }
  }
  if (missing.size) fail(`no known licence for ${[...missing].sort().join(', ')}.`);

  // Declared components first, then the crates, each sorted; the texts are numbered in that order.
  const components = [];
  for (const item of declared.components) {
    for (const field of ['name', 'kind', 'used_for', 'license', 'url', 'text']) {
      if (!item[field]) fail(`declared component ${item.name ?? '?'} has no \`${field}\`.`);
    }
    for (const id of item.license.split(/\s+(?:AND|OR|WITH)\s+/)) {
      if (!accepted.has(id) && !DECLARED_EXTRA.has(id) && !id.startsWith('LicenseRef-')) {
        fail(`declared component ${item.name}: licence ${id} is not accepted.`);
      }
    }
    const file = join(LICENSES, 'texts', item.text);
    if (!existsSync(file)) fail(`declared component ${item.name}: licenses/texts/${item.text} is missing.`);
    const body = normalize(readFileSync(file, 'utf8'));
    const text = item.notice?.length ? `${item.notice.join('\n')}\n\n${body}` : body;
    components.push({
      name: item.name,
      version: item.version ?? '',
      kind: item.kind,
      used_for: item.used_for,
      license: item.license,
      url: item.url,
      note: item.note ?? '',
      texts: [{ id: item.license, name: item.license, text }],
    });
  }
  components.sort((a, b) => a.name.localeCompare(b.name, 'en'));

  const crateComponents = [...crates.values()].map(({ pkg, licences }) => {
    const texts = [...licences.values()].sort((a, b) => a.id.localeCompare(b.id) || a.text.localeCompare(b.text));
    if (texts.some((t) => t.id === 'Apache-2.0')) {
      for (const notice of noticeFiles(pkg)) texts.push({ id: 'NOTICE', name: 'NOTICE', text: notice });
    }
    return {
      name: pkg.name,
      version: pkg.version,
      kind: 'crate',
      used_for: '',
      // Some manifests space their expression twice (`Apache-2.0  OR  MIT`).
      license: (pkg.license ?? texts.map((t) => t.id).join(' AND ')).replace(/\s+/g, ' ').trim(),
      url: crateUrl(pkg),
      note: overrides[pkg.name]?.note ?? '',
      texts,
    };
  });
  crateComponents.sort((a, b) => a.name.localeCompare(b.name, 'en')
    || a.version.localeCompare(b.version, 'en', { numeric: true }));

  const texts = [];
  const textIndex = new Map();
  const all = [...components, ...crateComponents].map((component) => ({
    ...component,
    texts: component.texts.map((t) => {
      const key = `${t.id}\u0000${t.text}`;
      if (!textIndex.has(key)) {
        textIndex.set(key, texts.length);
        texts.push({ id: t.id, name: t.name, text: t.text });
      }
      return textIndex.get(key);
    }),
  }));

  const json = renderJson(all, texts);
  const markdown = renderMarkdown(all, texts);
  const outputs = [[JSON_OUT, json], [MD_OUT, markdown]];
  const summary = `${components.length} declared components, ${crateComponents.length} crates, `
    + `${texts.length} licence texts (${Math.round(Buffer.byteLength(json) / 1024)} KiB of JSON)`;

  if (check) {
    const stale = outputs.filter(([file, content]) => !existsSync(file) || readFileSync(file, 'utf8') !== content);
    if (stale.length) {
      fail(`${stale.map(([file]) => relative(ROOT, file)).join(' and ')} out of date: `
        + 'run `node scripts/licenses.mjs` and commit the result.');
    }
    console.log(`licenses: up to date, ${summary}.`);
    return;
  }
  for (const [file, content] of outputs) writeFileSync(file, content);
  console.log(`licenses: wrote ${relative(ROOT, JSON_OUT)} and ${relative(ROOT, MD_OUT)}, ${summary}.`);
}

// One component per line and one text per line: a change of the lock shows as a few lines of diff.
function renderJson(components, texts) {
  const lines = [
    '{',
    '"$comment": "Generated by scripts/licenses.mjs from licenses/declared.json and cargo-about. Do not edit.",',
    '"components": [',
    components.map((c) => JSON.stringify(c)).join(',\n'),
    '],',
    '"texts": [',
    texts.map((t) => JSON.stringify(t)).join(',\n'),
    ']',
    '}',
    '',
  ];
  return lines.join('\n');
}

function cell(value) {
  return String(value).replace(/\|/g, '\\|');
}

function renderMarkdown(components, texts) {
  const declared = components.filter((c) => c.kind !== 'crate');
  const crates = components.filter((c) => c.kind === 'crate');
  const users = texts.map(() => []);
  for (const c of components) for (const i of c.texts) users[i].push(c.version ? `${c.name} ${c.version}` : c.name);
  const out = [
    '# Third-party notices',
    '',
    '<!-- Generated by scripts/licenses.mjs from licenses/declared.json and cargo-about.',
    'Do not edit: change the sources and run `node scripts/licenses.mjs`. -->',
    '',
    'gloof includes the third-party components listed below, each under its own licence, whose full',
    'text closes this file. gloof is not affiliated with or endorsed by these projects. The Theme',
    'presets map the palettes to gloof semantic tokens and may include derived shades for UI contrast.',
    '',
    "Dark 11 and Dark 11 Unglassy are gloof-authored adaptations informed by Microsoft's public",
    '[Windows color guidance](https://learn.microsoft.com/windows/apps/design/signature-experiences/color);',
    'they do not embed Microsoft software or claim to be an official Microsoft Theme.',
    '',
    '## Components',
    '',
    '| Component | Used for | License | Text |',
    '| --- | --- | --- | --- |',
    ...declared.map((c) => `| [${cell(c.version ? `${c.name} ${c.version}` : c.name)}](${c.url}) | ${cell(c.used_for)} `
      + `| ${cell(c.license)} | ${c.texts.map((i) => `[${i + 1}](#text-${i + 1})`).join(', ')} |`),
    '',
    '## Rust crates',
    '',
    '| Crate | Version | License | Text |',
    '| --- | --- | --- | --- |',
    ...crates.map((c) => `| [${cell(c.name)}](${c.url}) | ${cell(c.version)} | ${cell(c.license)}`
      + `${c.note ? ` — ${cell(c.note)}` : ''} | ${c.texts.map((i) => `[${i + 1}](#text-${i + 1})`).join(', ')} |`),
    '',
    '## License texts',
    '',
  ];
  texts.forEach((t, i) => {
    out.push(`### <a id="text-${i + 1}"></a>${i + 1}. ${t.name}`, '', `Used by ${users[i].join(', ')}.`, '',
      '~~~~text', t.text, '~~~~', '');
  });
  return out.join('\n');
}

main();
