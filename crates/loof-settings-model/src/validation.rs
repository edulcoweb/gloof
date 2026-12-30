//! Deferred configuration validation: the `settings.validate` round trip.
//!
//! Takes up the `markDraftChanged` / `validateDraft` contract of `settings.js`:
//!
//! - each modification of the configuration draft clears the known problems and arms a
//!   timer of [`VALIDATION_DELAY`] (220 ms): a burst of keystrokes costs only one call;
//! - when the timer fires, the view calls [`ConfigValidation::begin`], which says whether there is
//!   still something to validate (the draft has not changed since, it is still modified);
//! - the response is only applied if it concerns the draft's current version
//!   ([`ConfigValidation::finish`]): a stale result is ignored, as `draftVersion` does.
//!
//! Deliberate differences from the JS:
//!
//! - a draft that returned to its baseline is not validated (nothing to say, the baseline is the
//!   core's); the JS validates on every change, including this return;
//! - an unreachable core or a failed call is not a configuration problem: the state
//!   becomes [`Status::Failed`] with the reason, without a fictitious problem at path `$`;
//! - problems are attached to the field that carries them ([`ConfigValidation::issues_at`]) as soon
//!   as the response arrives, whereas the JS only shows them after a refused save.
//!
//! The core answers `{ "valid": bool, "issues": [{ "path", "code", "message" }] }`. A path is that
//! of the configuration document: `hide_taskbar`, `defaults.dock.thickness`, `surface[1].name`;
//! `$` designates the whole document.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

/// The validation grouping delay (`setTimeout(…, 220)` of the JS).
pub const VALIDATION_DELAY: Duration = Duration::from_millis(220);

/// A configuration problem, as the core reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Issue {
    /// Path in the configuration document, or `$` for the whole document.
    pub path: String,
    pub code: String,
    pub message: String,
}

impl Issue {
    /// The problem concerns `path` or one of its descendants (`surface[0]` covers
    /// `surface[0].name`).
    pub fn is_at(&self, path: &str) -> bool {
        self.path == path
            || self
                .path
                .strip_prefix(path)
                .is_some_and(|rest| rest.starts_with('.') || rest.starts_with('['))
    }
}

/// Where the validation of the current draft stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Nothing to validate: the draft is the core's, or no snapshot is adopted.
    #[default]
    Clean,
    /// The draft changed; the [`VALIDATION_DELAY`] timer is running.
    Waiting,
    /// The call has gone out, the response has not come back.
    Checking,
    /// The core accepts the draft.
    Valid,
    /// The core rejects the draft: see [`ConfigValidation::issues`].
    Invalid,
    /// The call failed (core unreachable, timeout): we do not know.
    Failed(String),
}

/// The core's response does not have the `{ valid, issues }` shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseError(pub String);

impl std::fmt::Display for ResponseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "invalid settings.validate response: {}", self.0)
    }
}

impl std::error::Error for ResponseError {}

/// The result of a validation, read from the core's response.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    pub valid: bool,
    pub issues: Vec<Issue>,
}

impl Verdict {
    /// Reads a `settings.validate` response. A response without a boolean `valid` is not one.
    pub fn from_response(response: &Value) -> Result<Self, ResponseError> {
        let valid = response
            .get("valid")
            .and_then(Value::as_bool)
            .ok_or_else(|| ResponseError(format!("no boolean `valid` in {response}")))?;
        let issues = match response.get("issues") {
            None | Some(Value::Null) => Vec::new(),
            Some(list) => serde_json::from_value(list.clone())
                .map_err(|error| ResponseError(error.to_string()))?,
        };
        Ok(Self {
            // The core says `valid` when there is no problem; a problem wins.
            valid: valid && issues.is_empty(),
            issues,
        })
    }
}

/// The `settings.validate` parameters for a draft.
pub fn request_params(config: &Value) -> Value {
    json!({ "config": config })
}

/// The state of the configuration draft's deferred validation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigValidation {
    /// The draft version (`ConfigDraft::version`) that the state describes; `None` before any
    /// snapshot.
    version: Option<u64>,
    status: Status,
    issues: Vec<Issue>,
}

impl ConfigValidation {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets everything: a core snapshot replaces the draft, its problems with it.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The problems of the last completed validation of the current draft; empty as long as a
    /// new validation is pending.
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// The problems of a field (`hide_taskbar`) or of what it contains.
    pub fn issues_at(&self, path: &str) -> impl Iterator<Item = &Issue> + '_ {
        let path = path.to_owned();
        self.issues.iter().filter(move |issue| issue.is_at(&path))
    }

    /// The problems that none of the `owned` fields carries: what a page must summarize, since none
    /// of its rows shows it.
    pub fn issues_outside<'a>(
        &'a self,
        owned: &'a [String],
    ) -> impl Iterator<Item = &'a Issue> + 'a {
        self.issues
            .iter()
            .filter(move |issue| !owned.iter().any(|path| issue.is_at(path)))
    }

    /// The draft is at version `version` (its current version) and `dirty` says whether it differs
    /// from its baseline. Returns true when a [`VALIDATION_DELAY`] timer must be armed: the view
    /// then replaces the previous timer. Calling with an already known version does nothing, so the
    /// view can call it after any modification.
    pub fn draft_changed(&mut self, version: u64, dirty: bool) -> bool {
        if self.version == Some(version) {
            return false;
        }
        self.version = Some(version);
        self.issues.clear();
        if dirty {
            self.status = Status::Waiting;
        } else {
            self.status = Status::Clean;
        }
        dirty
    }

    /// The timer of `version` has expired. True if the call must go out: the draft is still at
    /// that version and awaits its validation.
    pub fn begin(&mut self, version: u64) -> bool {
        if self.version != Some(version) || self.status != Status::Waiting {
            return false;
        }
        self.status = Status::Checking;
        true
    }

    /// The response of the call sent for `version`. Ignored, and `false` returned, if the draft
    /// changed since (`if (version !== draftVersion) return`). A call failure or an
    /// unreadable response becomes [`Status::Failed`].
    pub fn finish(&mut self, version: u64, outcome: Result<&Value, String>) -> bool {
        if self.version != Some(version) || self.status != Status::Checking {
            return false;
        }
        let verdict = outcome.and_then(|response| {
            Verdict::from_response(response).map_err(|error| error.to_string())
        });
        match verdict {
            Ok(verdict) => {
                self.status = if verdict.valid {
                    Status::Valid
                } else {
                    Status::Invalid
                };
                self.issues = verdict.issues;
            }
            Err(reason) => {
                self.status = Status::Failed(reason);
                self.issues.clear();
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid_response() -> Value {
        json!({ "valid": false, "issues": [
            { "path": "fullscreen_saving", "code": "enum", "message": "expected `normal`, `economy` or `standby`" },
            { "path": "defaults.dock.thickness", "code": "range", "message": "too tall" },
            { "path": "surface[1].name", "code": "duplicate", "message": "surface names must be unique" },
        ]})
    }

    #[test]
    fn the_delay_is_the_one_of_the_former_settings_settings() {
        assert_eq!(VALIDATION_DELAY, Duration::from_millis(220));
    }

    #[test]
    fn a_change_arms_one_validation_and_clears_what_was_known() {
        let mut validation = ConfigValidation::new();
        assert_eq!(validation.status(), &Status::Clean);
        assert!(validation.draft_changed(1, true));
        assert_eq!(validation.status(), &Status::Waiting);
        // The same version: nothing to re-arm.
        assert!(!validation.draft_changed(1, true));
        // A burst: each version replaces the previous one's wait.
        assert!(validation.draft_changed(2, true));
        assert!(validation.draft_changed(3, true));
        assert!(!validation.begin(2), "the timer of version 2 is stale");
        assert!(validation.begin(3));
        assert_eq!(validation.status(), &Status::Checking);
        assert!(!validation.begin(3), "one call per version");
    }

    #[test]
    fn a_draft_back_on_its_baseline_has_nothing_to_validate() {
        let mut validation = ConfigValidation::new();
        validation.draft_changed(1, true);
        validation.begin(1);
        validation.finish(1, Ok(&invalid_response()));
        assert_eq!(validation.issues().len(), 3);
        assert!(!validation.draft_changed(2, false));
        assert_eq!(validation.status(), &Status::Clean);
        assert!(validation.issues().is_empty());
        assert!(!validation.begin(2));
    }

    #[test]
    fn the_answer_of_the_current_version_is_applied() {
        let mut validation = ConfigValidation::new();
        validation.draft_changed(4, true);
        assert!(validation.begin(4));
        assert!(validation.finish(4, Ok(&json!({ "valid": true, "issues": [] }))));
        assert_eq!(validation.status(), &Status::Valid);
        assert!(validation.issues().is_empty());

        validation.draft_changed(5, true);
        validation.begin(5);
        assert!(validation.finish(5, Ok(&invalid_response())));
        assert_eq!(validation.status(), &Status::Invalid);
        assert_eq!(validation.issues().len(), 3);
    }

    #[test]
    fn an_answer_for_a_stale_version_is_ignored() {
        let mut validation = ConfigValidation::new();
        validation.draft_changed(1, true);
        validation.begin(1);
        // The user modifies again while the call is in flight.
        validation.draft_changed(2, true);
        assert!(!validation.finish(1, Ok(&invalid_response())));
        assert_eq!(validation.status(), &Status::Waiting);
        assert!(validation.issues().is_empty());
        // A response with no call in progress is ignored too.
        assert!(!validation.finish(2, Ok(&invalid_response())));
        assert!(validation.begin(2));
        assert!(validation.finish(2, Ok(&json!({ "valid": true, "issues": [] }))));
    }

    #[test]
    fn a_failed_call_is_not_a_configuration_problem() {
        let mut validation = ConfigValidation::new();
        validation.draft_changed(1, true);
        validation.begin(1);
        assert!(validation.finish(1, Err("Core disconnected".to_owned())));
        assert_eq!(
            validation.status(),
            &Status::Failed("Core disconnected".to_owned())
        );
        assert!(validation.issues().is_empty());

        validation.draft_changed(2, true);
        validation.begin(2);
        assert!(validation.finish(2, Ok(&json!({ "issues": [] }))));
        assert!(matches!(validation.status(), Status::Failed(reason) if reason.contains("valid")));
    }

    #[test]
    fn a_verdict_with_an_issue_is_never_valid() {
        let verdict = Verdict::from_response(&json!({
            "valid": true,
            "issues": [{ "path": "$", "code": "x", "message": "m" }]
        }))
        .unwrap();
        assert!(!verdict.valid);
        let verdict = Verdict::from_response(&json!({ "valid": true })).unwrap();
        assert!(verdict.valid && verdict.issues.is_empty());
        assert!(Verdict::from_response(&json!({ "valid": "yes" })).is_err());
        assert!(Verdict::from_response(&json!({ "valid": false, "issues": "x" })).is_err());
    }

    #[test]
    fn issues_are_found_by_field_and_by_what_the_field_contains() {
        let mut validation = ConfigValidation::new();
        validation.draft_changed(1, true);
        validation.begin(1);
        validation.finish(1, Ok(&invalid_response()));
        let messages = |path: &str| -> Vec<&str> {
            validation
                .issues_at(path)
                .map(|issue| issue.message.as_str())
                .collect()
        };
        assert_eq!(messages("fullscreen_saving").len(), 1);
        assert_eq!(messages("defaults.dock").len(), 1, "a descendant");
        assert_eq!(messages("surface").len(), 1, "a list item");
        assert!(messages("hide_taskbar").is_empty());
        assert!(
            messages("fullscreen").is_empty(),
            "a text prefix is not a parent"
        );

        let owned = ["fullscreen_saving".to_owned(), "hide_taskbar".to_owned()];
        let outside: Vec<&str> = validation
            .issues_outside(&owned)
            .map(|issue| issue.path.as_str())
            .collect();
        assert_eq!(outside, ["defaults.dock.thickness", "surface[1].name"]);
    }

    #[test]
    fn a_snapshot_forgets_the_validation() {
        let mut validation = ConfigValidation::new();
        validation.draft_changed(1, true);
        validation.begin(1);
        validation.finish(1, Ok(&invalid_response()));
        validation.reset();
        assert_eq!(validation, ConfigValidation::new());
        // The draft of a new snapshot starts again at version 0.
        assert!(!validation.draft_changed(0, false));
        assert_eq!(validation.status(), &Status::Clean);
    }

    #[test]
    fn the_request_carries_the_whole_draft() {
        let config = json!({ "hide_taskbar": true });
        assert_eq!(
            request_params(&config),
            json!({ "config": { "hide_taskbar": true } })
        );
    }
}
