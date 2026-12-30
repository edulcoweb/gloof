//! Optical glass shared by Bar/Dock/Popup: derived from the registry
//! (`consumers` contains `"material"`). Same ids as those already included in the Bar/Dock/Popup
//! slices themselves (their `consumers` also list their object) — this function only serves the
//! audit and the "declared ⇔ read" tests.

use crate::resolve::Token;

pub fn tokens() -> &'static [Token] {
    crate::derive::material_tokens()
}
