//! Typed registry values: what the renderer consumes, without CSS text.

use serde::{Deserialize, Serialize};

/// Declared type of a token (`color`, `length`, `number`, `duration`, `easing`…).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Color,
    Material,
    GlassMotionPattern,
    GlassMotionTarget,
    /// Enter or exit animation of a popup surface (`none`, `fade`, `zoom`, `grow`, `spring`, `slide`).
    PopupMotion,
    /// Origin of a popup surface's entrance.
    PopupOrigin,
    /// Named timing curve of a popup surface's entrance or exit.
    PopupEasing,
    /// Horizontal extent of the Dock's frame.
    DockExtent,
    /// The liquid the Dock's items float on (Effect `gloof-liquid`).
    DockLiquid,
    /// How an icon dragged off the Dock vanishes when it is unpinned (Effect
    /// `gloof-dock-app-response`, situation Unpin; once the Effect `gloof-dock-unpin`).
    UnpinAnimation,
    /// How a group dragged off the Dock comes apart when it is ungrouped (same Effect).
    UngroupAnimation,
    /// How a Dock icon answers a launch until its window appears (Effect `gloof-dock-app-response`).
    LaunchAnimation,
    /// How a Dock icon answers an application that takes the focus, from wherever (same Effect).
    FocusAnimation,
    /// How a Dock icon answers the disappearance of a window of its application (same Effect).
    CloseAnimation,
    /// How a Dock icon tells that its application asks for attention (same Effect).
    AttentionAnimation,
    /// Whether the focus indicator of the Dock glides to the application that takes the focus
    /// (same Effect; once the Effect `gloof-dock-focus-follow`).
    FollowAnimation,
    /// Whether the icons of the Dock ride the magnification wave under the pointer (Effect
    /// `gloof-dock-organic-motion`; once the Effect `gloof-dock-magnification`).
    MagnificationAnimation,
    /// Whether the icons of the Dock move with weight, lift, tilt and a spring while they are
    /// dragged (same Effect; once the Effect `gloof-dock-organic-drag`).
    DragAnimation,
    /// Icon pack the glyphs of a Bar module are drawn from.
    IconPack,
    /// The free icon of a Bar module, `"<pack>:<name>"`, or none.
    IconKey,
    /// A colour or the word `auto`: the colour a module paints its icon in, or none.
    AutoColor,
    Length,
    Number,
    Duration,
    Easing,
    /// Border `width style color`.
    Border,
    /// Drop shadow `x y blur [spread] color`.
    Shadow,
}

/// Background recipes exposed by Settings for the shell's surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Material {
    Off,
    Wallpaper,
    Blur,
    CustomGlass,
    Acrylic,
    Thin,
    Mica,
    MicaAlt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GlassMotionPattern {
    Drift,
    Orbit,
    Flow,
    Random,
    Zap,
    Depth,
    Flicker,
    Lightning,
}

impl GlassMotionPattern {
    /// Every pattern, in the order of the registry's `values`: the order of a stored set.
    pub const ALL: [Self; 8] = [
        Self::Drift,
        Self::Orbit,
        Self::Flow,
        Self::Random,
        Self::Zap,
        Self::Flicker,
        Self::Lightning,
        Self::Depth,
    ];

    /// The name a Theme writes.
    pub fn name(self) -> &'static str {
        match self {
            Self::Drift => "drift",
            Self::Orbit => "orbit",
            Self::Flow => "flow",
            Self::Random => "random",
            Self::Zap => "zap",
            Self::Depth => "depth",
            Self::Flicker => "flicker",
            Self::Lightning => "lightning",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|pattern| pattern.name() == name)
    }

    fn bit(self) -> u8 {
        let position = Self::ALL
            .iter()
            .position(|pattern| *pattern == self)
            .expect("every pattern is in ALL");
        1 << position
    }
}

/// The patterns Chromatic motion follows together (`kind = "set"`): never empty when read
/// from a Theme, whose registry asks for at least one. Written as the Theme writes it: the names
/// joined by commas in the order of [`GlassMotionPattern::ALL`] (`flow,depth`), a single pattern
/// by its name alone.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct GlassMotionPatterns(u8);

impl GlassMotionPatterns {
    pub const fn empty() -> Self {
        Self(0)
    }

    pub fn only(pattern: GlassMotionPattern) -> Self {
        Self(pattern.bit())
    }

    pub fn with(self, pattern: GlassMotionPattern) -> Self {
        Self(self.0 | pattern.bit())
    }

    pub fn contains(self, pattern: GlassMotionPattern) -> bool {
        self.0 & pattern.bit() != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    /// The patterns of the set, in the order of [`GlassMotionPattern::ALL`].
    pub fn iter(self) -> impl Iterator<Item = GlassMotionPattern> {
        GlassMotionPattern::ALL
            .into_iter()
            .filter(move |pattern| self.contains(*pattern))
    }

    /// The set a Theme's text names; `None` when a name is unknown. Order and repetition are
    /// forgiven here: the core refuses them when it validates a Theme.
    pub fn parse(text: &str) -> Option<Self> {
        loof_registry::value_set::names(text).try_fold(Self::empty(), |set, name| {
            GlassMotionPattern::from_name(name).map(|pattern| set.with(pattern))
        })
    }
}

impl From<GlassMotionPattern> for GlassMotionPatterns {
    fn from(pattern: GlassMotionPattern) -> Self {
        Self::only(pattern)
    }
}

impl std::fmt::Display for GlassMotionPatterns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text =
            loof_registry::value_set::join(&GlassMotionPattern::ALL.map(|p| p.name()), |at| {
                self.contains(GlassMotionPattern::ALL[at])
            });
        f.write_str(&text)
    }
}

/// The patterns joined by ` | ` (`Orbit | Flow`): a single pattern reads as the pattern itself
/// (`Orbit`), as the resolution goldens wrote it before patterns could be combined.
impl std::fmt::Debug for GlassMotionPatterns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (at, pattern) in self.iter().enumerate() {
            if at > 0 {
                f.write_str(" | ")?;
            }
            write!(f, "{pattern:?}")?;
        }
        Ok(())
    }
}

impl Serialize for GlassMotionPatterns {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for GlassMotionPatterns {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown motion pattern in `{text}`")))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GlassMotionTarget {
    Background,
    Neon,
    Both,
}

/// How a popup surface leaves (Effect `gloof-surface-motion`'s `exit`: `none`, `fade`, `zoom`,
/// `reverse`). The entrance is no choice of one animation any more: it is made of components that
/// combine (`loof_style::popup_motion::Motion`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PopupMotion {
    /// The popup disappears at once.
    None,
    /// A fade alone.
    Fade,
    /// A zoom toward `exit-scale` about the center, with a fade if `exit-fade` is on.
    Zoom,
    /// The entrance played backwards toward its origin (same start scale, same slide, no bounce),
    /// with a fade if `exit-fade` is on.
    Reverse,
}

impl PopupMotion {
    /// The exit a value of the Effect's `exit` choice names, for what Settings draws from the
    /// manifest's words.
    pub fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "none" => Self::None,
            "fade" => Self::Fade,
            "zoom" => Self::Zoom,
            "reverse" => Self::Reverse,
            _ => return None,
        })
    }
}

/// Where a popup surface's motion starts from. Version 3 of the Effect offers the trigger,
/// the pointer and nine points of the popup (`crate::popup_score::Origin`); `Auto` and
/// `NearestEdge` are version 2's, which the style reads as the trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PopupOrigin {
    Auto,
    Trigger,
    Center,
    NearestEdge,
    Cursor,
    TopLeft,
    Top,
    TopRight,
    Left,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl PopupOrigin {
    /// The origin a value of the Effect's `origin` choice names.
    pub fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "auto" => Self::Auto,
            "trigger" => Self::Trigger,
            "center" => Self::Center,
            "nearest-edge" => Self::NearestEdge,
            "cursor" => Self::Cursor,
            "top-left" => Self::TopLeft,
            "top" => Self::Top,
            "top-right" => Self::TopRight,
            "left" => Self::Left,
            "right" => Self::Right,
            "bottom-left" => Self::BottomLeft,
            "bottom" => Self::Bottom,
            "bottom-right" => Self::BottomRight,
            _ => return None,
        })
    }

    /// One of the nine points of the popup, 0 to 8 by rows from the top left (4 is the center), or
    /// `None` for an origin outside it (the trigger, the pointer).
    pub const fn point(self) -> Option<u8> {
        Some(match self {
            Self::TopLeft => 0,
            Self::Top => 1,
            Self::TopRight => 2,
            Self::Left => 3,
            Self::Center => 4,
            Self::Right => 5,
            Self::BottomLeft => 6,
            Self::Bottom => 7,
            Self::BottomRight => 8,
            Self::Auto | Self::Trigger | Self::NearestEdge | Self::Cursor => return None,
        })
    }
}

/// Named timing curve of a popup surface's entrance or exit (Effect `gloof-surface-motion`). The
/// entrance offers `Emphasized`, `EaseOut`, `Ease`, `Linear`, `LateSurge`, `Snap` and `Custom`, the
/// exit `Accelerate`, `EaseIn`, `Ease`, `Linear`, `LateSurge`, `Snap` and `Custom`;
/// [`PopupEasing::curve`] is the only place a name becomes a curve (but `Custom`, whose four numbers
/// are parameters of their own).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PopupEasing {
    /// `cubic-bezier(.2, .8, .2, 1)`: quick start, long soft landing (the entrance's default).
    Emphasized,
    EaseOut,
    Ease,
    Linear,
    /// `cubic-bezier(.4, 0, 1, 1)`: slow start, quick end (the exit's default).
    Accelerate,
    EaseIn,
    /// `cubic-bezier(.7, 0, .84, 0)`: stays low, then surges at the end (the genie's).
    LateSurge,
    /// `cubic-bezier(.85, 0, .9, .4)`: a long wait, then a sudden finish.
    Snap,
    /// Four numbers of the Effect's own (`*-curve-x1` .. `*-curve-y2`); [`PopupEasing::curve`]
    /// answers a straight line for it, the numbers being read from the style.
    Custom,
}

impl PopupEasing {
    /// The curve a value of the Effect's `enter-easing` or `exit-easing` choice names.
    pub fn from_word(word: &str) -> Option<Self> {
        Some(match word {
            "emphasized" => Self::Emphasized,
            "ease-out" => Self::EaseOut,
            "ease" => Self::Ease,
            "linear" => Self::Linear,
            "accelerate" => Self::Accelerate,
            "ease-in" => Self::EaseIn,
            "late-surge" => Self::LateSurge,
            "snap" => Self::Snap,
            "custom" => Self::Custom,
            _ => return None,
        })
    }

    /// The cubic Bézier of the name.
    pub const fn curve(self) -> Easing {
        match self {
            Self::Emphasized => Easing(0.2, 0.8, 0.2, 1.),
            Self::EaseOut => Easing::EASE_OUT,
            Self::Ease => Easing::EASE,
            Self::Linear => Easing::LINEAR,
            Self::Accelerate => Easing(0.4, 0., 1., 1.),
            Self::EaseIn => Easing::EASE_IN,
            Self::LateSurge => Easing(0.7, 0., 0.84, 0.),
            Self::Snap => Easing(0.85, 0., 0.9, 0.4),
            // The numbers of a custom curve are the Effect's parameters, not the name's.
            Self::Custom => Easing::LINEAR,
        }
    }
}

/// Horizontal extent of the Dock's frame: to the content, or across the whole screen width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockExtent {
    Content,
    Fill,
}

/// The liquid the items of the Dock float on (Effect `gloof-liquid`): the character of
/// its motion. Each one is a preset of [`crate::fluid::SurfaceParams`] and its own share of the
/// water's motion that the icons take.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DockLiquid {
    Water,
    Honey,
    Mercury,
}

/// How an icon dragged off the Dock vanishes when it is unpinned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnpinAnimation {
    Fade,
    Poof,
    Burn,
    Zap,
    Pop,
    Swirl,
    Shatter,
    /// The Effect adds nothing: the icon only fades, as without the Effect.
    None,
}

/// How a group dragged off the Dock comes apart when it is ungrouped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UngroupAnimation {
    Dislock,
    Burst,
    Fade,
    Zap,
    /// The Effect adds nothing: the group only fades, as without the Effect.
    None,
}

/// How a Dock icon answers a launch, from the action until the application's window appears.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LaunchAnimation {
    /// The icon hops away from the screen edge.
    Bounce,
    /// The icon swells and a halo breathes around it.
    Pulse,
    /// The icon rises a few pixels, then breathes gently while it waits.
    Rise,
    /// A thin arc turns around the icon at a constant speed.
    Orbit,
    /// A thin ring leaves the outline of the icon and fades, again and again.
    Ripple,
    /// The icon does not answer a launch.
    None,
}

/// How a Dock icon tells that its application asks for attention, like a flashing taskbar button
/// (`HSHELL_FLASH`), until the application is focused (once the Effect
/// `gloof-dock-attention`, whose halo is the default). The cadence is calm: one beat per period,
/// and what moves is over well before the next beat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttentionAnimation {
    /// A halo of the colour of the call pulses around the icon.
    Glow,
    /// The icon swells softly and comes back, again and again.
    Pulse,
    /// The icon hops twice, away from the screen edge, then rests.
    Bounce,
    /// A thin ring leaves the outline of the icon and fades, once per period.
    Ring,
    /// The icon shakes a little along the Dock, then rests.
    Wiggle,
    /// A white veil brightens the icon and fades, slowly, in place.
    Breathe,
    /// A small dot blinks on a corner of the icon.
    Dot,
    /// The icon does not tell it.
    None,
}

/// Whether the icons of a Dock ride the magnification wave under the pointer (once the
/// Effect `gloof-dock-magnification`, whose settings the Effect `gloof-dock-organic-motion` now
/// carries). `None` is the Dock as it is without that motion: the icons keep their size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MagnificationAnimation {
    /// The icons swell around the pointer as the Effect's settings say.
    Wave,
    /// The icons keep their size.
    None,
}

/// Whether the icons of a Dock move with weight, lift, tilt and a spring while they are dragged
/// (once the Effect `gloof-dock-organic-drag`). `None` is the Dock as it is without that
/// motion: the icon follows the pointer directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DragAnimation {
    /// The icons lift, lean and spring as the Effect's settings say.
    Organic,
    /// The icons follow the pointer directly.
    None,
}

/// Whether the focus indicator of a Dock glides to the application that takes the focus (once the
/// Effect `gloof-dock-focus-follow`, whose settings the Effect `gloof-dock-app-response`
/// now carries). `None` is the Dock as it is without that motion: the indicator jumps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FollowAnimation {
    /// The indicator glides, stretches and lands as the Effect's settings say.
    Slide,
    /// The indicator jumps.
    None,
}

/// How a Dock icon answers an application that takes the focus, whatever brings it forward: a click
/// on the icon (whether it brings the window forward or minimizes it), a click on the window,
/// Alt+Tab, the taskbar. Every answer is over within about 360 ms at the
/// default duration, so that it ends with the slide of the focus indicator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FocusAnimation {
    /// The icon sinks toward the screen edge and comes back.
    Press,
    /// The icon swells once a little, without the halo of a launch.
    Pulse,
    /// A white veil lights the icon up a notch; nothing moves.
    LightUp,
    /// The icon taps up, away from the screen edge, and settles.
    Lift,
    /// One thin ring leaves the outline of the icon and fades.
    Ripple,
    /// The icon does not answer a focus.
    None,
}

/// How a Dock icon answers the disappearance of a window of its application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CloseAnimation {
    /// The icon shrinks and fades, then comes back; an icon that leaves the Dock goes on to
    /// nothing.
    Deflate,
    /// The icon dims, then comes back; one that leaves the Dock fades out.
    Fade,
    /// The icon collapses into the dot of its open window, then comes back.
    ShrinkToDot,
    /// The icon sinks toward the screen edge and dims, then comes back.
    Sink,
    /// The icon dissolves tile by tile, then re-forms.
    Dissolve,
    /// The icon does not answer; an icon that leaves the Dock is simply gone.
    None,
}

/// Non-premultiplied sRGB color, components in [0, 1].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self::new(0., 0., 0., 0.);

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// `0xRRGGBBAA`, rounded to the nearest.
    pub fn to_u32(self) -> u32 {
        let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
        (byte(self.r) << 24) | (byte(self.g) << 16) | (byte(self.b) << 8) | byte(self.a)
    }
}

/// CSS easing curve: all the named forms boil down to a cubic Bézier.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Easing(pub f32, pub f32, pub f32, pub f32);

impl Easing {
    pub const LINEAR: Self = Self(0., 0., 1., 1.);
    pub const EASE: Self = Self(0.25, 0.1, 0.25, 1.);
    pub const EASE_IN: Self = Self(0.42, 0., 1., 1.);
    pub const EASE_OUT: Self = Self(0., 0., 0.58, 1.);
    pub const EASE_IN_OUT: Self = Self(0.42, 0., 0.58, 1.);
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Border {
    /// Width in logical pixels.
    pub width: f32,
    pub color: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Rgba,
}

/// Resolved value of a token. Lengths in logical pixels, durations in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Value {
    Color(Rgba),
    Material(Material),
    /// The patterns Chromatic motion follows together.
    GlassMotionPattern(GlassMotionPatterns),
    GlassMotionTarget(GlassMotionTarget),
    PopupMotion(PopupMotion),
    PopupOrigin(PopupOrigin),
    PopupEasing(PopupEasing),
    DockExtent(DockExtent),
    DockLiquid(DockLiquid),
    UnpinAnimation(UnpinAnimation),
    UngroupAnimation(UngroupAnimation),
    LaunchAnimation(LaunchAnimation),
    FocusAnimation(FocusAnimation),
    CloseAnimation(CloseAnimation),
    AttentionAnimation(AttentionAnimation),
    FollowAnimation(FollowAnimation),
    MagnificationAnimation(MagnificationAnimation),
    DragAnimation(DragAnimation),
    IconPack(crate::icons::IconPack),
    /// The free icon a module draws in every state; `None`: the module follows its pack.
    IconKey(Option<crate::icons::IconKey>),
    /// A colour that may also be `auto` (`kind = "color"` with `value_type = "auto-color"`):
    /// `None` is `auto`, the colour the consumer draws with when nothing is set. It is not a
    /// transparent colour: `transparent` stays a `Some` of alpha 0.
    AutoColor(Option<Rgba>),
    Length(f32),
    Number(f32),
    Duration(f32),
    Easing(Easing),
    Border(Border),
    Shadow(Shadow),
}

impl Value {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Color(_) => Kind::Color,
            Self::Material(_) => Kind::Material,
            Self::GlassMotionPattern(_) => Kind::GlassMotionPattern,
            Self::GlassMotionTarget(_) => Kind::GlassMotionTarget,
            Self::PopupMotion(_) => Kind::PopupMotion,
            Self::PopupOrigin(_) => Kind::PopupOrigin,
            Self::PopupEasing(_) => Kind::PopupEasing,
            Self::DockExtent(_) => Kind::DockExtent,
            Self::DockLiquid(_) => Kind::DockLiquid,
            Self::UnpinAnimation(_) => Kind::UnpinAnimation,
            Self::UngroupAnimation(_) => Kind::UngroupAnimation,
            Self::LaunchAnimation(_) => Kind::LaunchAnimation,
            Self::FocusAnimation(_) => Kind::FocusAnimation,
            Self::CloseAnimation(_) => Kind::CloseAnimation,
            Self::AttentionAnimation(_) => Kind::AttentionAnimation,
            Self::FollowAnimation(_) => Kind::FollowAnimation,
            Self::MagnificationAnimation(_) => Kind::MagnificationAnimation,
            Self::DragAnimation(_) => Kind::DragAnimation,
            Self::IconPack(_) => Kind::IconPack,
            Self::IconKey(_) => Kind::IconKey,
            Self::AutoColor(_) => Kind::AutoColor,
            Self::Length(_) => Kind::Length,
            Self::Number(_) => Kind::Number,
            Self::Duration(_) => Kind::Duration,
            Self::Easing(_) => Kind::Easing,
            Self::Border(_) => Kind::Border,
            Self::Shadow(_) => Kind::Shadow,
        }
    }
}
