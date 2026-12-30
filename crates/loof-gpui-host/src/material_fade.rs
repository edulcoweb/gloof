//! The cross-fade of one material into another over the colour channel of a style change.
//!
//! Only the materials our own Composition tree draws can take an opacity: Wallpaper, Blur and
//! Custom Glass, and `Off` (nothing). Every other pair keeps its flip at the half of the colour
//! channel (`tween::pick`): a system material (Acrylic, Thin, Mica, Mica alt) lives in windows of
//! its own that cannot take an opacity.
//!
//! Pairs, `from` to `to`, either way:
//!
//! | pair                                  | what happens                                          |
//! |---------------------------------------|-------------------------------------------------------|
//! | `Off` and Wallpaper / Blur / Glass    | the composed one fades in (or out) with the root       |
//! | Wallpaper and Blur / Glass            | the capture fades in (or out) over the wallpaper       |
//! | Blur and Glass                        | flips (one capture, one image: no second visual)       |
//! | anything with a system material       | flips                                                  |
//!
//! Pure: the surface reads the opacities of each layer from [`MaterialFade::layers`].

use loof_style::Material;

/// Is `material` drawn in our own Composition tree?
fn composed(material: Material) -> bool {
    matches!(
        material,
        Material::Wallpaper | Material::Blur | Material::CustomGlass
    )
}

/// Does `material` draw a screen capture (and so has an image to wait for)?
fn captures(material: Material) -> bool {
    matches!(material, Material::Blur | Material::CustomGlass)
}

/// A material that fades into another one at `progress` of the colour channel, in `0..1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MaterialFade {
    pub from: Material,
    pub to: Material,
    pub progress: f32,
}

/// What each layer of the surface shows during a fade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Layers {
    /// Opacity of the whole decoration (`Off` pairs), multiplied with the entrance's.
    pub root: f32,
    /// Opacity of the capture layer (Wallpaper pairs).
    pub capture: f32,
    /// The wallpaper stays drawn under the capture.
    pub wallpaper_under: bool,
}

impl Layers {
    /// At rest: nothing fades.
    pub(crate) const REST: Self = Self {
        root: 1.,
        capture: 1.,
        wallpaper_under: false,
    };
}

impl MaterialFade {
    /// The fade of `from` into `to` at `progress`, or `None` when it is not one: the same material,
    /// a pair that keeps its flip, or the end of the travel.
    pub(crate) fn between(from: Material, to: Material, progress: f32) -> Option<Self> {
        let fades = match (from, to) {
            (Material::Off, other) | (other, Material::Off) => composed(other),
            (Material::Wallpaper, other) | (other, Material::Wallpaper) => captures(other),
            _ => false,
        };
        (fades && progress < 1.).then_some(Self {
            from,
            to,
            progress: progress.max(0.),
        })
    }

    /// The material the surface draws during the fade: the one that is not `Off`, the capture of a
    /// Wallpaper pair. It is applied at the start and the other one is only kept under or over it.
    pub(crate) fn applied(&self) -> Material {
        match (self.from, self.to) {
            (Material::Off, other) | (other, Material::Off) => other,
            (Material::Wallpaper, other) | (other, Material::Wallpaper) => other,
            (_, to) => to,
        }
    }

    /// The progress that is shown: held at 0 while the incoming capture has no image yet, so that
    /// it never fades in as an empty sheet.
    fn shown(&self, ready: bool) -> f32 {
        if captures(self.to) && !ready {
            0.
        } else {
            self.progress
        }
    }

    /// Opacity of each layer. `ready`: the incoming capture has drawn its first image.
    pub(crate) fn layers(&self, ready: bool) -> Layers {
        let progress = self.shown(ready);
        let incoming = |material: Material| {
            if material == self.to {
                progress
            } else {
                1. - progress
            }
        };
        match (self.from, self.to) {
            (Material::Off, other) | (other, Material::Off) => Layers {
                root: incoming(other),
                ..Layers::REST
            },
            _ => Layers {
                root: 1.,
                capture: incoming(self.applied()),
                wallpaper_under: true,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Material::*;

    const ALL: [Material; 8] = [
        Off,
        Wallpaper,
        Blur,
        CustomGlass,
        Acrylic,
        Thin,
        Mica,
        MicaAlt,
    ];

    fn pairs() -> impl Iterator<Item = (Material, Material)> {
        ALL.into_iter()
            .flat_map(|from| ALL.into_iter().map(move |to| (from, to)))
    }

    #[test]
    fn only_the_composed_pairs_fade() {
        let fades = [
            (Off, Wallpaper),
            (Off, Blur),
            (Off, CustomGlass),
            (Wallpaper, Blur),
            (Wallpaper, CustomGlass),
        ];
        for (from, to) in pairs() {
            let expected =
                from != to && (fades.contains(&(from, to)) || fades.contains(&(to, from)));
            assert_eq!(
                MaterialFade::between(from, to, 0.3).is_some(),
                expected,
                "{from:?} to {to:?}"
            );
        }
    }

    #[test]
    fn a_fade_ends_with_the_travel() {
        assert!(MaterialFade::between(Off, Blur, 0.99).is_some());
        assert!(MaterialFade::between(Off, Blur, 1.).is_none());
    }

    #[test]
    fn an_off_pair_fades_the_root() {
        let ready = |from, to, p| MaterialFade::between(from, to, p).unwrap().layers(true);
        for (progress, root) in [(0., 0.), (0.5, 0.5), (0.75, 0.75)] {
            let layers = ready(Off, Wallpaper, progress);
            assert_eq!(layers.root, root);
            assert_eq!(layers.capture, 1.);
            assert!(!layers.wallpaper_under);
        }
        // Out: the composed one is applied until the end and fades with the progress.
        for (progress, root) in [(0., 1.), (0.5, 0.5), (0.75, 0.25)] {
            assert_eq!(ready(Blur, Off, progress).root, root);
        }
        assert_eq!(
            MaterialFade::between(Off, CustomGlass, 0.2)
                .unwrap()
                .applied(),
            CustomGlass
        );
        assert_eq!(
            MaterialFade::between(Blur, Off, 0.2).unwrap().applied(),
            Blur
        );
    }

    #[test]
    fn a_wallpaper_pair_fades_the_capture_over_the_wallpaper() {
        let layers = |from, to, p| MaterialFade::between(from, to, p).unwrap().layers(true);
        for (progress, capture) in [(0., 0.), (0.5, 0.5), (0.75, 0.75)] {
            let l = layers(Wallpaper, Blur, progress);
            assert_eq!((l.root, l.capture, l.wallpaper_under), (1., capture, true));
        }
        for (progress, capture) in [(0., 1.), (0.5, 0.5), (0.75, 0.25)] {
            assert_eq!(layers(CustomGlass, Wallpaper, progress).capture, capture);
        }
        assert_eq!(
            MaterialFade::between(Wallpaper, Blur, 0.2)
                .unwrap()
                .applied(),
            Blur
        );
        assert_eq!(
            MaterialFade::between(CustomGlass, Wallpaper, 0.2)
                .unwrap()
                .applied(),
            CustomGlass
        );
    }

    #[test]
    fn the_incoming_capture_is_awaited() {
        // In: held at 0 until its first image.
        let fade = MaterialFade::between(Off, Blur, 0.6).unwrap();
        assert_eq!(fade.layers(false).root, 0.);
        assert_eq!(fade.layers(true).root, 0.6);
        let fade = MaterialFade::between(Wallpaper, CustomGlass, 0.6).unwrap();
        assert_eq!(fade.layers(false).capture, 0.);
        assert_eq!(fade.layers(true).capture, 0.6);
        // Out, or no capture at all: nothing to wait for.
        assert_eq!(
            MaterialFade::between(Blur, Off, 0.6)
                .unwrap()
                .layers(false)
                .root,
            1. - 0.6
        );
        assert_eq!(
            MaterialFade::between(Off, Wallpaper, 0.6)
                .unwrap()
                .layers(false)
                .root,
            0.6
        );
        assert_eq!(
            MaterialFade::between(Blur, Wallpaper, 0.6)
                .unwrap()
                .layers(false)
                .capture,
            1. - 0.6
        );
    }

    /// Retarget in mid-course: the displayed material is the picked one, so the new pair starts from
    /// it with nothing left of the previous fade.
    #[test]
    fn a_retarget_starts_a_new_pair_from_zero() {
        let fade = MaterialFade::between(Blur, Off, 0.0).unwrap();
        assert_eq!(
            fade.layers(true),
            Layers {
                root: 1.,
                ..Layers::REST
            }
        );
    }
}
