//! The live preview sessions that Settings holds with the core: `settings.theme.preview`,
//! `settings.effects.preview` and `settings.config.preview`, without
//! GPUI.
//!
//! A session exists as long as the matching draft exists. The core does not end it at
//! save (`settings.save` does not touch the previews): it is the client that completes it, with
//! `*.preview.end`, at Save, at Discard, or when the draft becomes clean again. When the
//! connection is lost the core frees it by itself; the client forgets it ([`Previews::reset`]).
//!
//! [`Previews::plan`] compares what the model asks for with what was sent and returns only the
//! useful calls: an identical preview is not sent again, an end is sent only if a preview
//! was started. The calls go out in order on the connection, which is enough for the
//! last one to win.
//!
//! **Held** ([`Previews::hold`], the `Compare` button of Carve): while it is held the model wants
//! no preview at all, so [`Previews::plan`] ends the sessions that exist and sends nothing else,
//! whatever the drafts do meanwhile. The surfaces show the saved state. Releasing it makes the
//! model's previews wanted again: they go out as they were, from the drafts, which nothing touched.

use loof_ipc::settings::method;
use loof_settings_model::{SettingsModel, Values};
use serde_json::Value;

/// A preview RPC call.
#[derive(Clone, Debug, PartialEq)]
pub enum PreviewOp {
    ThemePreview(Value),
    ThemeEnd,
    EffectsPreview(Value),
    EffectsEnd,
    ConfigPreview(Value),
    ConfigEnd,
}

impl PreviewOp {
    pub fn method(&self) -> &'static str {
        match self {
            Self::ThemePreview(_) => method::THEME_PREVIEW,
            Self::ThemeEnd => method::THEME_PREVIEW_END,
            Self::EffectsPreview(_) => method::EFFECTS_PREVIEW,
            Self::EffectsEnd => method::EFFECTS_PREVIEW_END,
            Self::ConfigPreview(_) => method::CONFIG_PREVIEW,
            Self::ConfigEnd => method::CONFIG_PREVIEW_END,
        }
    }

    pub fn params(&self) -> Value {
        match self {
            Self::ThemePreview(params)
            | Self::EffectsPreview(params)
            | Self::ConfigPreview(params) => params.clone(),
            Self::ThemeEnd | Self::EffectsEnd | Self::ConfigEnd => {
                Value::Object(serde_json::Map::new())
            }
        }
    }
}

impl PreviewOp {
    /// The parameters as they go on the wire. `immediate` adds the `"immediate": true` hint that
    /// the core relays to the surfaces: the call is a live edit, apply it at once. It is
    /// decided when the call is sent, never stored in the parameters [`Previews`] compares, so the
    /// deduplication does not see it.
    pub fn wire_params(&self, immediate: bool) -> Value {
        let mut params = self.params();
        if immediate && let Some(object) = params.as_object_mut() {
            object.insert("immediate".to_owned(), Value::Bool(true));
        }
        params
    }
}

/// What was sent to the core, per session.
#[derive(Debug, Default)]
pub struct Previews {
    theme: Option<Value>,
    effects: Option<Value>,
    /// The configuration draft whose live Module options the surfaces show.
    config: Option<Value>,
    /// The composed values that the core answered to the last Theme preview sent: those that
    /// the surfaces show. Settings draws its own tokens from them at the same moment.
    theme_values: Option<Values>,
    /// The previews are suspended (`Compare` is held): none is wanted, the drafts are untouched.
    held: bool,
}

impl Previews {
    /// At least one session is open on the core side.
    pub fn is_active(&self) -> bool {
        self.theme.is_some() || self.effects.is_some() || self.config.is_some()
    }

    /// An Effects preview session is open on the core side (tests).
    pub fn effects_active(&self) -> bool {
        self.effects.is_some()
    }

    /// The parameters of the last Theme preview sent to the core (tests: the candidate
    /// composition).
    pub fn theme_sent(&self) -> Option<&Value> {
        self.theme.as_ref()
    }

    /// The parameters of the last Effects preview sent to the core (tests).
    pub fn effects_sent(&self) -> Option<&Value> {
        self.effects.as_ref()
    }

    /// The composed values of the Theme preview in progress, once the core has answered them.
    pub fn theme_values(&self) -> Option<&Values> {
        self.theme_values.as_ref()
    }

    /// The core's answer to a Theme preview (`composed_values`). An answer that is no longer that
    /// of the last preview sent (another went out since, or the session has ended) is ignored.
    /// Returns true when the values changed.
    pub fn accept_theme_reply(&mut self, sent: &Value, reply: &Value) -> bool {
        if self.theme.as_ref() != Some(sent) {
            return false;
        }
        let Some(values) = reply
            .get("composed_values")
            .and_then(|values| serde_json::from_value::<Values>(values.clone()).ok())
        else {
            return false;
        };
        let changed = self.theme_values.as_ref() != Some(&values);
        self.theme_values = Some(values);
        changed
    }

    /// Suspends the previews (`true`) or brings them back (`false`). Takes effect at the next
    /// [`Previews::plan`]. Holding what was already held changes nothing.
    pub fn hold(&mut self, held: bool) {
        self.held = held;
    }

    /// The previews are suspended.
    pub fn is_held(&self) -> bool {
        self.held
    }

    /// The connection is lost: the core freed the sessions. A hold is the user's, it stays.
    pub fn reset(&mut self) {
        *self = Self {
            held: self.held,
            ..Self::default()
        };
    }

    /// The calls that bring the core to the state the model wants.
    pub fn plan(&mut self, model: &SettingsModel) -> Vec<PreviewOp> {
        let theme = model
            .theme_preview_params()
            .and_then(|params| serde_json::to_value(params).ok());
        let effects = model
            .effects_preview_params()
            .and_then(|params| serde_json::to_value(params).ok());
        self.plan_wanted(theme, effects, model.config_preview_params())
    }

    /// The calls that bring the core to what a Save of `kept` would send: the sheet of Save
    /// is open, and the desktop shows the checked changes alone.
    pub fn plan_kept(
        &mut self,
        model: &SettingsModel,
        kept: &loof_settings_model::recap::Kept,
    ) -> Vec<PreviewOp> {
        let (theme, effects, config) = model.preview_params_kept(kept);
        self.plan_wanted(
            theme.and_then(|params| serde_json::to_value(params).ok()),
            effects.and_then(|params| serde_json::to_value(params).ok()),
            config,
        )
    }

    /// The calls for the previews the model wants, none of them while [`Previews::hold`] is on.
    fn plan_wanted(
        &mut self,
        theme: Option<Value>,
        effects: Option<Value>,
        config: Option<Value>,
    ) -> Vec<PreviewOp> {
        let wanted = !self.held;
        let mut ops = self.plan_for(theme.filter(|_| wanted), effects.filter(|_| wanted));
        ops.extend(self.plan_config(config.filter(|_| wanted)));
        ops
    }

    /// The configuration session: started, replaced or ended like the two others.
    fn plan_config(&mut self, config: Option<Value>) -> Option<PreviewOp> {
        if config == self.config {
            return None;
        }
        let op = match &config {
            Some(params) => PreviewOp::ConfigPreview(params.clone()),
            None => PreviewOp::ConfigEnd,
        };
        self.config = config;
        Some(op)
    }

    fn plan_for(&mut self, theme: Option<Value>, effects: Option<Value>) -> Vec<PreviewOp> {
        let mut ops = Vec::new();
        if theme != self.theme {
            ops.push(match &theme {
                Some(params) => PreviewOp::ThemePreview(params.clone()),
                None => PreviewOp::ThemeEnd,
            });
            // A new preview keeps the previous values until its answer (no furtive return
            // to the saved tokens); the end of the session forgets them.
            if theme.is_none() {
                self.theme_values = None;
            }
            self.theme = theme;
        }
        if effects != self.effects {
            ops.push(match &effects {
                Some(params) => PreviewOp::EffectsPreview(params.clone()),
                None => PreviewOp::EffectsEnd,
            });
            self.effects = effects;
        }
        ops
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn theme(values: Value) -> Option<Value> {
        Some(json!({ "theme_id": "gloof", "values": values }))
    }

    fn effects(assignments: Value) -> Option<Value> {
        Some(json!({ "assignments": assignments }))
    }

    #[test]
    fn the_immediate_hint_is_added_on_the_wire_only() {
        let params = json!({ "theme_id": "gloof", "values": {} });
        let ops = [
            PreviewOp::ThemePreview(params.clone()),
            PreviewOp::ThemeEnd,
            PreviewOp::EffectsPreview(json!({ "assignments": [] })),
            PreviewOp::EffectsEnd,
            PreviewOp::ConfigPreview(json!({ "config": {} })),
            PreviewOp::ConfigEnd,
        ];
        for op in &ops {
            // The direct path (Compare, Save, Discard...) sends the parameters as they are.
            assert_eq!(op.wire_params(false), op.params(), "{}", op.method());
            assert!(op.wire_params(false).get("immediate").is_none());
            // The debounced path (a live edit) adds the key, to previews and ends alike.
            let wire = op.wire_params(true);
            assert_eq!(wire["immediate"], json!(true), "{}", op.method());
            let mut without = wire.clone();
            without.as_object_mut().unwrap().remove("immediate");
            assert_eq!(without, op.params(), "nothing else changes");
        }
        // The op, hence what the deduplication compares, never holds the hint.
        let mut previews = Previews::default();
        let sent = theme(json!({ "a": "1" }));
        let planned = previews.plan_for(sent.clone(), None);
        let _ = planned[0].wire_params(true);
        assert_eq!(previews.theme_sent(), sent.as_ref());
        assert!(
            previews.plan_for(sent, None).is_empty(),
            "an identical draft is still not sent again"
        );
    }

    #[test]
    fn nothing_is_sent_while_no_draft_exists() {
        let mut previews = Previews::default();
        assert!(previews.plan_for(None, None).is_empty());
        assert!(!previews.is_active());
    }

    #[test]
    fn a_draft_starts_a_session_and_a_changed_draft_replaces_it() {
        let mut previews = Previews::default();
        let first = theme(json!({ "a": "1" }));
        assert_eq!(
            previews.plan_for(first.clone(), None),
            [PreviewOp::ThemePreview(first.clone().unwrap())]
        );
        assert!(previews.is_active());
        assert!(
            previews.plan_for(first, None).is_empty(),
            "an identical draft is not sent again"
        );
        let second = theme(json!({ "a": "2" }));
        assert_eq!(
            previews.plan_for(second.clone(), None),
            [PreviewOp::ThemePreview(second.unwrap())]
        );
    }

    #[test]
    fn a_clean_draft_ends_the_session_it_started_and_only_that_one() {
        let mut previews = Previews::default();
        previews.plan_for(theme(json!({})), effects(json!([])));
        assert_eq!(
            previews.plan_for(None, effects(json!([]))),
            [PreviewOp::ThemeEnd]
        );
        assert_eq!(previews.plan_for(None, None), [PreviewOp::EffectsEnd]);
        assert!(!previews.is_active());
        assert!(
            previews.plan_for(None, None).is_empty(),
            "no end is sent for a session that never started"
        );
    }

    #[test]
    fn the_two_sessions_are_independent_and_ordered_theme_first() {
        let mut previews = Previews::default();
        let ops = previews.plan_for(theme(json!({})), effects(json!([{ "effect": "glow" }])));
        let methods: Vec<&str> = ops.iter().map(PreviewOp::method).collect();
        assert_eq!(
            methods,
            ["settings.theme.preview", "settings.effects.preview"]
        );
    }

    #[test]
    fn a_lost_connection_forgets_the_sessions_so_the_next_draft_starts_again() {
        let mut previews = Previews::default();
        let draft = theme(json!({ "a": "1" }));
        previews.plan_for(draft.clone(), None);
        previews.reset();
        assert!(!previews.is_active());
        assert_eq!(previews.plan_for(draft.clone(), None).len(), 1);
        // And a clean draft after the reconnection sends no useless end.
        previews.reset();
        assert!(previews.plan_for(None, None).is_empty());
    }

    #[test]
    fn the_core_reply_gives_the_values_settings_takes_its_tokens_from() {
        let mut previews = Previews::default();
        let first = theme(json!({ "a": "1" })).unwrap();
        previews.plan_for(Some(first.clone()), None);
        assert_eq!(previews.theme_values(), None, "nothing before the reply");

        let reply = json!({
            "status": "previewing",
            "composed_values": { "palette.primary.500": "#ab00cd" }
        });
        assert!(previews.accept_theme_reply(&first, &reply));
        assert_eq!(
            previews.theme_values().unwrap()["palette.primary.500"],
            "#ab00cd"
        );
        assert!(
            !previews.accept_theme_reply(&first, &reply),
            "the same values are not a change"
        );

        // A newer preview keeps the values until its own reply; a late reply of the old one is dropped.
        let second = theme(json!({ "a": "2" })).unwrap();
        previews.plan_for(Some(second.clone()), None);
        assert!(previews.theme_values().is_some());
        let late = json!({ "composed_values": { "palette.primary.500": "#000000" } });
        assert!(!previews.accept_theme_reply(&first, &late));
        assert_eq!(
            previews.theme_values().unwrap()["palette.primary.500"],
            "#ab00cd"
        );

        // The end of the session, or a lost connection, forgets them.
        previews.plan_for(None, None);
        assert_eq!(previews.theme_values(), None);
        previews.plan_for(Some(second.clone()), None);
        previews.accept_theme_reply(&second, &reply);
        previews.reset();
        assert_eq!(previews.theme_values(), None);
    }

    #[test]
    fn a_reply_without_values_changes_nothing() {
        let mut previews = Previews::default();
        let sent = theme(json!({})).unwrap();
        previews.plan_for(Some(sent.clone()), None);
        assert!(!previews.accept_theme_reply(&sent, &json!({ "status": "invalid" })));
        assert_eq!(previews.theme_values(), None);
    }

    #[test]
    fn a_configuration_draft_of_live_options_is_previewed_then_ended() {
        let mut previews = Previews::default();
        let draft = json!({ "config": { "surface": [] } });
        assert_eq!(
            previews.plan_config(Some(draft.clone())),
            Some(PreviewOp::ConfigPreview(draft.clone()))
        );
        assert!(previews.config.is_some() && previews.is_active());
        assert_eq!(previews.plan_config(Some(draft)), None, "not sent again");
        assert_eq!(previews.plan_config(None), Some(PreviewOp::ConfigEnd));
        assert!(!previews.is_active());
        assert_eq!(PreviewOp::ConfigEnd.method(), "settings.config.preview.end");
    }

    #[test]
    fn holding_ends_every_session_that_exists_and_releasing_sends_the_same_again() {
        let mut previews = Previews::default();
        let (t, e) = (
            theme(json!({ "a": "1" })),
            effects(json!([{ "effect": "glow" }])),
        );
        let c = Some(json!({ "config": { "surface": [] } }));
        assert_eq!(
            previews.plan_wanted(t.clone(), e.clone(), c.clone()).len(),
            3
        );
        previews.hold(true);
        assert!(previews.is_held());
        // The three sessions end, in the order of the previews, and nothing else is sent.
        assert_eq!(
            previews.plan_wanted(t.clone(), e.clone(), c.clone()),
            [
                PreviewOp::ThemeEnd,
                PreviewOp::EffectsEnd,
                PreviewOp::ConfigEnd
            ]
        );
        assert!(!previews.is_active());
        // The drafts change while it is held: nothing goes out.
        let edited = theme(json!({ "a": "2" }));
        assert!(
            previews
                .plan_wanted(edited.clone(), e.clone(), c.clone())
                .is_empty()
        );
        // Released: what the drafts say now goes out, once.
        previews.hold(false);
        assert_eq!(
            previews.plan_wanted(edited.clone(), e.clone(), c.clone()),
            [
                PreviewOp::ThemePreview(edited.clone().unwrap()),
                PreviewOp::EffectsPreview(e.clone().unwrap()),
                PreviewOp::ConfigPreview(c.clone().unwrap()),
            ]
        );
        assert!(previews.plan_wanted(edited, e, c).is_empty());
    }

    #[test]
    fn holding_with_no_preview_sends_nothing() {
        let mut previews = Previews::default();
        previews.hold(true);
        assert!(previews.plan_wanted(None, None, None).is_empty());
        // Nor does a draft that would have previewed.
        assert!(
            previews
                .plan_wanted(theme(json!({})), None, None)
                .is_empty()
        );
        previews.hold(false);
        assert_eq!(previews.plan_wanted(theme(json!({})), None, None).len(), 1);
        // Held only for the session that was open: the others never started, no end for them.
        previews.hold(true);
        assert_eq!(
            previews.plan_wanted(theme(json!({})), None, None),
            [PreviewOp::ThemeEnd]
        );
    }

    #[test]
    fn a_lost_connection_keeps_the_hold_but_forgets_the_sessions() {
        let mut previews = Previews::default();
        previews.plan_for(theme(json!({})), None);
        previews.hold(true);
        previews.reset();
        assert!(previews.is_held() && !previews.is_active());
        assert!(
            previews
                .plan_wanted(theme(json!({})), None, None)
                .is_empty()
        );
    }

    #[test]
    fn end_calls_carry_an_empty_object_and_the_core_method_names() {
        assert_eq!(PreviewOp::ThemeEnd.method(), "settings.theme.preview.end");
        assert_eq!(
            PreviewOp::EffectsEnd.method(),
            "settings.effects.preview.end"
        );
        assert_eq!(PreviewOp::ThemeEnd.params(), json!({}));
    }
}
