# Release notes

One file per version, `<version>.md` (for example `0.1.0-alpha.8.md`), written in English like the
application. It is used in three places:

- **Settings**, Updates page: `package.ps1` passes it to `vpk pack --releaseNotes`, Velopack writes
  it into the channel manifest (`NotesMarkdown`), and the core hands it to Settings;
- **the gloof.app changelog**;
- the download page of an alpha.

Settings and the site render **the same subset of Markdown**, described below.
A construct outside this subset is shown as
plain text on both sides: do not write it.

## Blocks

| Written | Rendered |
| --- | --- |
| `# gloof 0.1.0-alpha.8` on the first line | Version title. Settings hides it, since the page already shows the version. |
| `## Dock`, `### Fixes` | Section and subsection headings |
| Consecutive non-empty lines | One paragraph. Wrapped lines are joined by a space. |
| `- item` or `* item` | A bullet. Its continuation lines, indented by at least two spaces, extend it. |
| `  - item` under a bullet | A second-level bullet, the only level of nesting |
| `1. item` | A numbered list, with the same rules as bullets |
| Block between two ```` ``` ```` lines | A code block in a monospace font, without highlighting |
| Empty line | End of the current block |

## Inline

| Written | Rendered |
| --- | --- |
| `**Catppuccin Mocha**` | Bold |
| `*Restore original preset*` or `_…_` | Italic |
| `` `gloof.toml` `` | Code, in a monospace font on a subtle background |
| `[the taskbar recovery guide](https://gloof.app/…)` | Link. Only `https://` is clickable; it opens in the browser. Any other scheme stays text. |
| `\*`, `` \` ``, `\[`, `\_` | The character itself |

Bold and italic do not nest. Bold can contain code (`` **The programs are named `gloof-core.exe`** ``); code contains no other formatting. A `_` inside a word (`snake_case`) stays a character.

## Outside the subset

Tables, images, HTML, `>` quotes, `####` and deeper headings, lists nested more than two levels:
they are shown as plain text. To illustrate a version, the site has its own page.

## Writing: short

Readers scan many betas at once, in Settings and on the site. Each line says what got better, not
how.

- One line per change, about a dozen words. Lead with the object (Dock, Carve, Weather) or the result.
- Say what the user sees or gains. Leave out the mechanism (processes, shortcuts, columns, files)
  unless the reader has to act on it.
- A new feature may add where to find it (**Look**, **Options**, a menu path in bold). The site and
  the documentation explain the rest: do not list every option.
- A fix names what was wrong, in a few words.
- No "now", "as before" or "instead of …" when the positive says enough.

| Too long | Short |
| --- | --- |
| An application whose program carries no icon of its own now shows the icon of its Start menu shortcut, as the Windows taskbar does, instead of its first letter. | Better icons for apps without one of their own. |
| Carve opened from a Dock at the bottom or a Bar at the top no longer covers it: its column stops just before the object. | Carve no longer covers the Dock or Bar it edits. |

## Length

Settings shows the start of the notes and offers *Show all* beyond about twenty blocks. A version
with long notes therefore puts the essentials in its first sections.
