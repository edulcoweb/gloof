//! Adapter from the CSS text that the core produces for the Effect layer to the registry's layers:
//! only the custom property declarations of root-scope rules are read. State selectors, variants
//! and `@` blocks are ignored and counted: they belong to the registry's typed states, not to a
//! reproduced cascade.

use crate::resolve::Declaration;

/// Retained declarations and rules discarded for not being root-scoped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extract {
    pub declarations: Vec<Declaration>,
    /// Ignored selectors that carried custom properties.
    pub skipped: Vec<String>,
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// End of the block opened just before `from` (nested braces included).
fn block_end(text: &str, from: usize) -> usize {
    let mut depth = 1;
    for (offset, c) in text[from..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return from + offset;
                }
            }
            _ => {}
        }
    }
    text.len()
}

fn custom_properties(body: &str) -> Vec<Declaration> {
    let mut declarations = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut push = |part: &str| {
        let part = part.trim();
        if let Some((name, raw)) = part.split_once(':') {
            let name = name.trim();
            if name.starts_with("--") {
                let raw = raw.trim();
                let raw = raw.strip_suffix("!important").unwrap_or(raw).trim();
                declarations.push(Declaration {
                    name: name.to_owned(),
                    raw: raw.to_owned(),
                });
            }
        }
    };
    for (index, c) in body.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth == 0 => {
                push(&body[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    push(&body[start..]);
    declarations
}

/// Extracts the custom properties of the rules of which at least one selector belongs to `roots`
/// (for example `:root`, `.dock-root`, `.dock`): in CSS, the rule then applies to that root
/// element, whatever its other selectors (`.dock-root, .dock-root .focus-ind`).
pub fn extract(css: &str, roots: &[&str]) -> Extract {
    let text = strip_comments(css);
    let mut extract = Extract::default();
    let mut position = 0;
    while let Some(open) = text[position..].find('{').map(|i| position + i) {
        let prelude = text[position..open].trim();
        // An `@import …;` statement that precedes the rule is not part of it.
        let prelude = prelude.rsplit(';').next().unwrap_or(prelude).trim();
        let end = block_end(&text, open + 1);
        let body = &text[open + 1..end];
        position = (end + 1).min(text.len());
        if prelude.starts_with('@') {
            if custom_properties(body).is_empty() && !body.contains("--") {
                continue;
            }
            extract.skipped.push(prelude.to_owned());
            continue;
        }
        let root = prelude
            .split(',')
            .map(str::trim)
            .any(|selector| roots.contains(&selector));
        let declarations = custom_properties(body);
        if declarations.is_empty() {
            continue;
        }
        if root {
            extract.declarations.extend(declarations);
        } else {
            extract.skipped.push(prelude.to_owned());
        }
    }
    extract
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOTS: &[&str] = &[":root", ".dock-root", ".dock"];

    #[test]
    fn root_rules_are_read_and_state_rules_skipped() {
        let css = r#"/* header { not a rule } */
@import url("x.css");
:root { --primary: #b853ca; --unused-plain: 1 }
.dock-root, .dock {
  --icon-size:32px; --dock-bg: color-mix(in srgb, var(--surface, #0e0f13)
    calc(var(--o, .72) * 100%), transparent);
  width: 10px;
}
.dock-root.edge-top { --motion-y:-6px; }
.item { width: var(--icon-size) }
@media (prefers-reduced-motion: reduce) { .dock-root { --wave-duration: 0s } }
@keyframes pop { from { opacity: 0 } to { opacity: 1 } }
.dock { --icon-size: 40px !important; }
.dock-root .focus-ind { --focus-width: 9px }
.dock-root,
.dock-root .focus-ind { --focus-slide-duration: 420ms }
"#;
        let extract = extract(css, ROOTS);
        let names: Vec<(&str, &str)> = extract
            .declarations
            .iter()
            .map(|d| (d.name.as_str(), d.raw.as_str()))
            .collect();
        assert_eq!(names[0], ("--primary", "#b853ca"));
        assert_eq!(names[2], ("--icon-size", "32px"));
        assert!(
            names[3]
                .1
                .starts_with("color-mix(in srgb, var(--surface, #0e0f13)")
        );
        assert!(names[3].1.ends_with("transparent)"));
        assert_eq!(names[4], ("--icon-size", "40px"));
        // A list that contains a root scope applies to it (Effect focus-follow).
        assert_eq!(*names.last().unwrap(), ("--focus-slide-duration", "420ms"));
        assert_eq!(names.len(), 6);
        assert_eq!(
            extract.skipped,
            [
                ".dock-root.edge-top",
                "@media (prefers-reduced-motion: reduce)",
                ".dock-root .focus-ind"
            ]
        );
    }
}
