//! A composition clip cut along polygons: the outline of a capsule with its hill, which a
//! `RectangleClip` cannot draw. A `CompositionPath` takes its geometry from an `IGeometrySource2D`;
//! this one holds the polygons and gives Direct2D a path geometry when Composition asks for it, on
//! the factory it brings.

use windows::Graphics::IGeometrySource2D;
use windows::Graphics::IGeometrySource2D_Impl;
use windows::UI::Composition::{
    CompositionGeometricClip, CompositionPath, CompositionPathGeometry, Compositor,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FILL_MODE_WINDING,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Factory, ID2D1Geometry,
};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGeometrySource2DInterop, IGeometrySource2DInterop_Impl,
};
use windows_core::{Interface, Ref, implement};
use windows_numerics::Vector2;

use std::sync::atomic::{AtomicU64, Ordering};

/// How many times Composition has asked a source for its geometry (tests and measures).
static GEOMETRY_REQUESTS: AtomicU64 = AtomicU64::new(0);

/// The number of geometries Composition has asked the sources of this module for.
pub fn geometry_requests() -> u64 {
    GEOMETRY_REQUESTS.load(Ordering::Relaxed)
}

/// Polygons as a geometry source: each one a closed figure, filled with the winding rule.
#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct PolygonSource {
    polygons: Vec<Vec<(f32, f32)>>,
}

impl PolygonSource {
    fn geometry(&self, factory: &ID2D1Factory) -> windows_core::Result<ID2D1Geometry> {
        GEOMETRY_REQUESTS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Direct2D calls on the factory and the objects it gives back.
        unsafe {
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            for polygon in &self.polygons {
                let mut points = polygon.iter().map(|&(x, y)| Vector2 { X: x, Y: y });
                let Some(first) = points.next() else {
                    continue;
                };
                sink.BeginFigure(first, D2D1_FIGURE_BEGIN_FILLED);
                for next in points {
                    sink.AddLine(next);
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            sink.Close()?;
            path.cast()
        }
    }
}

impl IGeometrySource2D_Impl for PolygonSource_Impl {}

impl IGeometrySource2DInterop_Impl for PolygonSource_Impl {
    fn GetGeometry(&self) -> windows_core::Result<ID2D1Geometry> {
        // SAFETY: a factory of its own, for a caller that brings none.
        let factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        self.geometry(&factory)
    }

    fn TryGetGeometryUsingFactory(
        &self,
        factory: Ref<ID2D1Factory>,
    ) -> windows_core::Result<ID2D1Geometry> {
        self.geometry(factory.ok()?)
    }
}

/// The composition path of these polygons.
pub fn polygon_path(polygons: &[Vec<(f32, f32)>]) -> windows_core::Result<CompositionPath> {
    let source: IGeometrySource2D = PolygonSource {
        polygons: polygons.to_vec(),
    }
    .into();
    CompositionPath::Create(&source)
}

/// A clip that follows polygons, made once and moved from shape to shape.
pub struct PolygonClip {
    geometry: CompositionPathGeometry,
    clip: CompositionGeometricClip,
}

impl PolygonClip {
    pub fn new(
        compositor: &Compositor,
        polygons: &[Vec<(f32, f32)>],
    ) -> windows_core::Result<Self> {
        let geometry = compositor.CreatePathGeometryWithPath(&polygon_path(polygons)?)?;
        let clip = compositor.CreateGeometricClipWithGeometry(&geometry)?;
        Ok(Self { geometry, clip })
    }

    /// The same clip along other polygons.
    pub fn set_polygons(&self, polygons: &[Vec<(f32, f32)>]) -> windows_core::Result<()> {
        self.geometry.SetPath(&polygon_path(polygons)?)
    }

    /// The clip, to give a visual.
    pub fn clip(&self) -> &CompositionGeometricClip {
        &self.clip
    }
}
