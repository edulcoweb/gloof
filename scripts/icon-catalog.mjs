// Generates the icon catalogues of crates/loof-icons/catalog/.
//
// Usage (from the repository root):
//   node scripts/icon-catalog.mjs <lucide-static/package> <phosphor-core/package> <fluentui-svg-icons/package> [out-dir]
//
// Inputs are the unpacked npm packages (lucide-static 1.72.0, @phosphor-icons/core 2.1.1,
// @fluentui/svg-icons 1.1.345). They are UNTRUSTED DATA: nothing in them is executed or imported,
// every file is read as text (tags.json is parsed as JSON, Phosphor's tags are matched by pattern
// in dist/index.mjs, never loaded). Output (default: crates/loof-icons/catalog) is one text file per
// pack, `<pack>.txt`, UTF-8, LF:
//   line 1: `#<TAB>viewBox<TAB>root attributes<TAB>version<TAB>licence id`
//   next:   `name<TAB>tag,tag,...<TAB>inner SVG markup`   (one icon per line, sorted by name)
// The inner markup goes through a strict whitelist: drawing elements and geometric/paint
// attributes only, colours folded to currentColor, no url(), no script, numbers rounded.
// Licence files are not generated: they are copied verbatim next to the catalogues by hand.
import { readFileSync, readdirSync, writeFileSync, statSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';

const [lucideDir, phosphorDir, fluentDir, outDir = 'crates/loof-icons/catalog'] = process.argv.slice(2);
if (!fluentDir) throw new Error('usage: icon-catalog.mjs <lucide> <phosphor> <fluent> [out-dir]');

// ---- Whitelist: drawing elements and geometric or stroke attributes, nothing else.
const ELEMENTS = new Set(['path', 'circle', 'rect', 'line', 'polyline', 'polygon', 'ellipse', 'g']);
const GEOMETRY = new Set(['d', 'cx', 'cy', 'r', 'rx', 'ry', 'x', 'y', 'width', 'height', 'x1', 'y1', 'x2', 'y2', 'points']);
const PAINT = new Set(['fill', 'stroke', 'stroke-width', 'stroke-linecap', 'stroke-linejoin', 'stroke-miterlimit',
  'fill-rule', 'clip-rule', 'opacity', 'fill-opacity', 'stroke-opacity', 'transform']);
const NUMBERS = /^[-+0-9.eE\s,]*$/;
const PATH = /^[MmLlHhVvCcSsQqTtAaZz0-9.,\-+eE\s]*$/;
const TRANSFORM = /^(\s*(matrix|translate|scale|rotate|skewX|skewY)\([-+0-9.eE\s,]*\)\s*)+$/;
const KEYWORD = /^(none|round|butt|square|miter|bevel|evenodd|nonzero|inherit|[0-9.]+)$/;
const COLOR = /^(#[0-9a-fA-F]{3,8}|currentColor|black|white)$/;
const dropped = { elements: 0, attributes: 0 };

// Rounds the decimal numbers of a geometry (integers, e.g. arc flags, stay untouched).
function round(value, decimals) {
  return value.replace(/-?\d*\.\d+(?:[eE][-+]?\d+)?/g, (num, at, all) => {
    let s = (+(+num).toFixed(decimals)).toString();
    if (s.startsWith('0.')) s = s.slice(1); else if (s.startsWith('-0.')) s = '-' + s.slice(2);
    if (s === '-0') s = '0';
    // "5.0.5" meant 5.0 then .5: without the dot, "5" would stick to ".5".
    if (!s.includes('.') && all[at + num.length] === '.') s += '.';
    return s;
  });
}

// The number of arguments of each path command; an arc's 4th and 5th are one-character flags.
const ARGS = { M: 2, L: 2, H: 1, V: 1, C: 6, S: 4, Q: 4, T: 2, A: 7, Z: 0 };
const NUMBER = /^[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?/;

// Rounds the numbers of a path's data, read with the SVG grammar: a regular expression on the text
// cannot tell `a5 5 0 016.001 0` (flags 0 and 1, then 6.001) from a number `016.001`. Returns
// null for data the grammar refuses. The output is compact but never glues two numbers together.
function roundPath(d, decimals) {
  const out = [];
  let i = 0, cmd = null, argi = 0;
  const skip = () => { while (i < d.length && /[\s,]/.test(d[i])) i++; };
  while (true) {
    skip();
    if (i >= d.length) break;
    const c = d[i];
    if (/[MmLlHhVvCcSsQqTtAaZz]/.test(c)) {
      cmd = c.toUpperCase(); argi = 0; i++;
      out.push({ cmd: c });
      if (cmd === 'Z') cmd = null;
      continue;
    }
    if (!cmd) return null;
    const k = argi % ARGS[cmd];
    if (cmd === 'A' && (k === 3 || k === 4)) {
      if (c !== '0' && c !== '1') return null;
      out.push({ num: c }); i++; argi++;
      continue;
    }
    const m = NUMBER.exec(d.slice(i));
    if (!m) return null;
    out.push({ num: round(m[0], decimals) });
    i += m[0].length; argi++;
  }
  let text = '', previous = null;
  for (const token of out) {
    if (token.cmd) { text += token.cmd; previous = null; continue; }
    const n = token.num;
    const glued = previous !== null && !n.startsWith('-') && !(n.startsWith('.') && /[.eE]/.test(previous));
    text += (glued ? ' ' : '') + n;
    previous = n;
  }
  return text;
}

function clean(svgText, decimals) {
  const open = svgText.indexOf('<svg');
  const close = svgText.lastIndexOf('</svg>');
  if (open < 0 || close < 0) return null;
  const inner = svgText.slice(svgText.indexOf('>', open) + 1, close);
  const outParts = [];
  const stack = [];
  const tag = /<\s*(\/?)\s*([a-zA-Z][\w:-]*)([^>]*?)(\/?)\s*>|<!--[\s\S]*?-->/g;
  let m, skipDepth = 0;
  while ((m = tag.exec(inner))) {
    if (!m[2]) continue; // comment
    const [, closing, nameRaw, attrText, selfClose] = m;
    const name = nameRaw.toLowerCase();
    const allowed = ELEMENTS.has(name);
    if (closing) {
      const top = stack.pop();
      if (top === 'skip') { skipDepth--; continue; }
      if (top && skipDepth === 0) outParts.push(`</${top}>`);
      continue;
    }
    if (!allowed || skipDepth > 0) {
      dropped.elements++;
      if (!selfClose) { stack.push('skip'); skipDepth++; }
      continue;
    }
    const attrs = [];
    const attr = /([a-zA-Z_:][\w:.-]*)\s*=\s*("([^"]*)"|'([^']*)')/g;
    let a;
    while ((a = attr.exec(attrText))) {
      const key = a[1].toLowerCase();
      let val = (a[3] ?? a[4]).trim();
      if (/url\(|javascript:|expression/i.test(val)) { dropped.attributes++; continue; }
      if (GEOMETRY.has(key)) {
        if (key === 'd' ? !PATH.test(val) : !NUMBERS.test(val)) { dropped.attributes++; continue; }
        val = key === 'd' ? roundPath(val, decimals) : round(val, decimals).replace(/\s+/g, ' ');
        if (val === null) { dropped.attributes++; continue; }
      } else if (PAINT.has(key)) {
        if (key === 'fill' || key === 'stroke') {
          if (!COLOR.test(val) && val !== 'none') { dropped.attributes++; continue; }
          if (val !== 'none') val = 'currentColor';
        } else if (key === 'transform') {
          if (!TRANSFORM.test(val)) { dropped.attributes++; continue; }
          val = round(val, decimals);
        } else if (!KEYWORD.test(val)) { dropped.attributes++; continue; }
      } else { dropped.attributes++; continue; }
      attrs.push(`${key}="${val}"`);
    }
    outParts.push(`<${name}${attrs.length ? ' ' + attrs.join(' ') : ''}${selfClose ? '/>' : '>'}`);
    if (!selfClose) stack.push(name);
  }
  return outParts.join('');
}

const safeName = n => /^[a-z0-9][a-z0-9_-]*$/.test(n);
// Tags are stored comma-separated, so a tag never contains a comma, a tab or a newline.
const safeTags = list => [...new Set(list.map(t => String(t).toLowerCase().trim()).filter(t => /^[a-z0-9 &'.+-]{1,40}$/.test(t)))].join(',');

// ---- Lucide: icons/*.svg, tags.json (parsed as JSON, never executed)
const lucideTags = JSON.parse(readFileSync(join(lucideDir, 'tags.json'), 'utf8'));
const lucide = [];
for (const f of readdirSync(join(lucideDir, 'icons')).filter(f => f.endsWith('.svg')).sort()) {
  const name = f.slice(0, -4);
  if (!safeName(name)) continue;
  const body = clean(readFileSync(join(lucideDir, 'icons', f), 'utf8'), 2);
  if (body) lucide.push([name, safeTags(Array.isArray(lucideTags[name]) ? lucideTags[name] : []), body]);
}

// ---- Phosphor: assets/regular/*.svg; tags are matched by pattern in dist/index.mjs (text, never imported)
const meta = readFileSync(join(phosphorDir, 'dist', 'index.mjs'), 'utf8');
const phosphorTags = {};
for (const m of meta.matchAll(/name:\s*"([a-z0-9-]+)"[^{}]*?tags:\s*\[([^\]]*)\]/g)) {
  phosphorTags[m[1]] = [...m[2].matchAll(/"([^"]*)"/g)].map(x => x[1]);
}
const phosphor = [];
for (const f of readdirSync(join(phosphorDir, 'assets', 'regular')).filter(f => f.endsWith('.svg')).sort()) {
  const name = f.slice(0, -4);
  if (!safeName(name)) continue;
  const body = clean(readFileSync(join(phosphorDir, 'assets', 'regular', f), 'utf8'), 1);
  if (body) phosphor.push([name, safeTags(phosphorTags[name] || []), body]);
}

// ---- Fluent: icons/<name>_20_regular.svg at the first level only (sub-folders are language
// variants). The package has no tags: the name alone (the index also splits it into words).
const fluent = [];
for (const f of readdirSync(join(fluentDir, 'icons')).sort()) {
  const m = f.match(/^([a-z0-9_]+)_20_regular\.svg$/);
  if (!m) continue;
  const p = join(fluentDir, 'icons', f);
  if (!statSync(p).isFile()) continue;
  const name = m[1].replace(/_/g, '-');
  const body = clean(readFileSync(p, 'utf8'), 2);
  if (body) fluent.push([name, '', body]);
}

const packs = {
  lucide: { vb: '0 0 24 24', attrs: 'fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"', version: 'lucide-static 1.72.0', licence: 'ISC', icons: lucide },
  phosphor: { vb: '0 0 256 256', attrs: 'fill="currentColor"', version: '@phosphor-icons/core 2.1.1, regular', licence: 'MIT', icons: phosphor },
  fluent: { vb: '0 0 20 20', attrs: 'fill="currentColor"', version: '@fluentui/svg-icons 1.1.345, 20 regular', licence: 'MIT', icons: fluent },
};
// Sorted by name (byte order) so the runtime can binary-search.
for (const p of Object.values(packs)) p.icons.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
mkdirSync(outDir, { recursive: true });
const stats = {};
for (const [id, p] of Object.entries(packs)) {
  const lines = [['#', p.vb, p.attrs, p.version, p.licence].join('\t')];
  for (const [name, tags, body] of p.icons) lines.push([name, tags, body].join('\t'));
  const text = lines.join('\n') + '\n';
  if (text.includes(String.fromCharCode(13)) || lines.some(l => l.split(String.fromCharCode(9)).length !== (l[0] === '#' ? 5 : 3))) throw new Error(`malformed line in ${id}`);
  writeFileSync(join(outDir, `${id}.txt`), text);
  stats[id] = { icons: p.icons.length, tagged: p.icons.filter(x => x[1]).length, bytes: text.length };
}
console.log({ stats, dropped });
