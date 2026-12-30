//! The value of a `kind = "set"` param: the chosen names of its `values`, joined by commas
//! in the order of `values`, each at most once (`flow,depth`). A single name is a set of one, so a
//! value written while the param was an `enum` reads unchanged. `min_items` bounds how few names
//! the set holds.
//!
//! Pure text functions over any list of allowed names: the core validates a Theme with them, the
//! style reader decodes, Settings toggles a name.

use std::fmt;

/// What joins the names of a set.
pub const SEPARATOR: char = ',';

/// Why a text is not a set of the allowed names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetError {
    /// A name that is not one of the allowed values.
    Unknown(String),
    /// A name written twice.
    Repeated(String),
    /// A name written before one that comes earlier in the allowed values.
    OutOfOrder(String),
    /// Fewer names than the set must hold.
    TooFew { min_items: u32 },
}

impl fmt::Display for SetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(name) => write!(f, "`{name}` is not one of its declared choices"),
            Self::Repeated(name) => write!(f, "`{name}` is chosen twice"),
            Self::OutOfOrder(name) => {
                write!(f, "`{name}` is out of the order of its declared choices")
            }
            Self::TooFew { min_items } => write!(
                f,
                "at least {min_items} of its declared choices must be chosen"
            ),
        }
    }
}

impl std::error::Error for SetError {}

/// The positions in `allowed` of the names of `value`, in increasing order. Spaces around a name
/// are ignored; an empty text is the empty set.
pub fn members<S: AsRef<str>>(
    value: &str,
    allowed: &[S],
    min_items: u32,
) -> Result<Vec<usize>, SetError> {
    let mut positions: Vec<usize> = Vec::new();
    let value = value.trim();
    if !value.is_empty() {
        for name in value.split(SEPARATOR).map(str::trim) {
            let Some(position) = allowed.iter().position(|known| known.as_ref() == name) else {
                return Err(SetError::Unknown(name.to_owned()));
            };
            match positions.last() {
                _ if positions.contains(&position) => {
                    return Err(SetError::Repeated(name.to_owned()));
                }
                Some(&last) if last > position => {
                    return Err(SetError::OutOfOrder(name.to_owned()));
                }
                _ => positions.push(position),
            }
        }
    }
    if (positions.len() as u64) < u64::from(min_items) {
        return Err(SetError::TooFew { min_items });
    }
    Ok(positions)
}

/// The stored text of the names of `allowed` that `chosen` keeps, in the order of `allowed`.
pub fn join<S: AsRef<str>>(allowed: &[S], chosen: impl Fn(usize) -> bool) -> String {
    let mut text = String::new();
    for (position, name) in allowed.iter().enumerate() {
        if chosen(position) {
            if !text.is_empty() {
                text.push(SEPARATOR);
            }
            text.push_str(name.as_ref());
        }
    }
    text
}

/// `value` with `name` added when it is missing, removed when it is there; `None` when `name` is
/// not an allowed value or removing it would leave fewer than `min_items` names. The names of
/// `value` that are not allowed are dropped, and the result is in canonical order.
pub fn toggled<S: AsRef<str>>(
    value: &str,
    allowed: &[S],
    name: &str,
    min_items: u32,
) -> Option<String> {
    let target = allowed.iter().position(|known| known.as_ref() == name)?;
    let current: Vec<bool> = allowed
        .iter()
        .map(|known| contains(value, known.as_ref()))
        .collect();
    let on = !current[target];
    let count = current.iter().filter(|chosen| **chosen).count();
    if !on && (count as u64) <= u64::from(min_items) {
        return None;
    }
    Some(join(allowed, |position| {
        if position == target {
            on
        } else {
            current[position]
        }
    }))
}

/// Whether the set `value` holds `name`; a text that is not a set (a single name) holds itself.
pub fn contains(value: &str, name: &str) -> bool {
    value.split(SEPARATOR).any(|member| member.trim() == name)
}

/// The names of `value`, as written, without the spaces around them.
pub fn names(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(SEPARATOR)
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALLOWED: &[&str] = &["drift", "orbit", "flow", "depth"];

    #[test]
    fn a_single_name_is_a_set_of_one() {
        assert_eq!(members("flow", ALLOWED, 1), Ok(vec![2]));
    }

    #[test]
    fn the_canonical_text_reads_and_others_are_refused() {
        assert_eq!(members("orbit,flow,depth", ALLOWED, 1), Ok(vec![1, 2, 3]));
        assert_eq!(members(" orbit , depth ", ALLOWED, 1), Ok(vec![1, 3]));
        assert_eq!(
            members("flow,orbit", ALLOWED, 1),
            Err(SetError::OutOfOrder("orbit".into()))
        );
        assert_eq!(
            members("flow,flow", ALLOWED, 1),
            Err(SetError::Repeated("flow".into()))
        );
        assert_eq!(
            members("flow,zap", ALLOWED, 1),
            Err(SetError::Unknown("zap".into()))
        );
        assert_eq!(
            members("", ALLOWED, 1),
            Err(SetError::TooFew { min_items: 1 })
        );
        assert_eq!(members("", ALLOWED, 0), Ok(vec![]));
    }

    #[test]
    fn toggling_keeps_the_canonical_order_and_the_minimum() {
        assert_eq!(
            toggled("depth", ALLOWED, "orbit", 1).as_deref(),
            Some("orbit,depth")
        );
        assert_eq!(
            toggled("orbit,depth", ALLOWED, "orbit", 1).as_deref(),
            Some("depth")
        );
        assert_eq!(toggled("depth", ALLOWED, "depth", 1), None);
        assert_eq!(toggled("depth", ALLOWED, "depth", 0).as_deref(), Some(""));
        assert_eq!(toggled("depth", ALLOWED, "zap", 1), None);
    }

    #[test]
    fn contains_reads_a_single_name_and_a_set() {
        assert!(contains("flicker", "flicker"));
        assert!(contains("orbit,flicker", "flicker"));
        assert!(!contains("orbit,flow", "flo"));
    }
}
