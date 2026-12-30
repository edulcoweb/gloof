//! Typed style registry and layered resolution, shared by the core and the GPUI
//! renderer. The core resolves; the renderer only receives typed values.
//!
//! [`artwork`] also carries the brand drawings (Start and system menu buttons) that the GPUI host
//! and Settings share.

pub mod artwork;
pub mod bar;
pub mod bar_body;
pub mod body;
pub mod color_alpha;
pub mod css;
pub mod derive;
pub mod dock;
pub mod dock_body;
pub mod easing;
pub mod entrance;
pub mod eval;
pub mod fluid;
pub mod glass;
pub mod gloofy;
pub mod hill;
pub mod icons;
pub mod liquid;
pub mod material;
pub mod motion;
pub mod popup;
pub mod popup_body;
pub mod popup_motion;
pub mod popup_score;
pub mod popup_warp;
pub mod resolve;
pub mod systray;
pub mod value;
pub mod weather;
pub mod wind;
pub mod windy;

pub use icons::{IconKey, IconPack, IconRole};
/// Re-exported registry crate: `loof_style::registry::Registry`/`ids::*` are how consumers name
/// canonical ids without a second dependency declaration.
pub use loof_registry as registry;
pub use resolve::{Declaration, Issue, Layer, Origin, Resolved, Style, Token, resolve};
pub use value::{
    AttentionAnimation, Border, CloseAnimation, DockExtent, DockLiquid, DragAnimation, Easing,
    FocusAnimation, FollowAnimation, GlassMotionPattern, GlassMotionPatterns, GlassMotionTarget,
    Kind, LaunchAnimation, MagnificationAnimation, Material, PopupEasing, PopupMotion, PopupOrigin,
    Rgba, Shadow, UngroupAnimation, UnpinAnimation, Value,
};
