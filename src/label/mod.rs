//! Labels as 1-bit bitmaps at printer resolution: the drawing surface and text labels.
//! Everything is in dots; [`Dpi`] converts millimetres and points for a printer.
//!
//! - [`Bitmap`]: black and white dots, text drawing and measuring, conversion to an image for a
//!   preview.
//! - [`TextLabel`]: lines of text (with `*bold*` and `_italic_` runs) set as large as they fit.
//! - [`Typeface`]: Barlow Semi Condensed, Roboto, Source Serif 4, compiled in (all OFL, licences
//!   in `fonts/`).
//!
//! Working principle: a label is drawn directly at the printer's resolution (300 dpi on a
//! Brother QL, 203 on most Zebras) and thresholded to black and white, so
//! a preview shows exactly what the printer prints. [`crate::raster`] turns the bitmap into
//! raster lines for the medium.

use std::sync::LazyLock;

use ab_glyph::FontRef;

mod bitmap;
mod text;
mod typeface;

pub use bitmap::Bitmap;
pub use text::{Length, Run, Span, TextLabel, parse_line};
pub use typeface::Typeface;

/// A printer's resolution, in dots per inch: [`Dpi::BROTHER_QL`] (300) or [`Dpi::ZEBRA_203`]
/// (8 dots per mm). Labels are drawn in dots; this converts sizes in mm and points to them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dpi(pub f32);

impl Dpi {
    /// Brother QL: 300 dpi.
    pub const BROTHER_QL: Self = Self(300.0);
    /// Zebra's "203 dpi" (GK420t and the like): 8 dots per mm.
    pub const ZEBRA_203: Self = Self(8.0 * 25.4);
    /// Zebra's "300 dpi": 12 dots per mm.
    pub const ZEBRA_300: Self = Self(12.0 * 25.4);

    /// Dots per millimetre.
    #[must_use]
    pub fn dots_per_mm(self) -> f32 {
        self.0 / 25.4
    }

    /// Dots per point (1/72 inch).
    #[must_use]
    pub fn dots_per_point(self) -> f32 {
        self.0 / 72.0
    }

    /// Millimetres to dots, rounded.
    #[must_use]
    pub fn mm_to_dots(self, mm: f32) -> u32 {
        // Label sizes are a few centimetres, far below u32::MAX dots.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let dots = (mm * self.dots_per_mm()).round() as u32;
        dots
    }
}

/// Brother QL resolution in dots per inch ([`Dpi::BROTHER_QL`]).
pub const DPI: f32 = Dpi::BROTHER_QL.0;

/// Points (1/72 inch) to Brother QL dots.
pub const DOTS_PER_POINT: f32 = DPI / 72.0;

/// Converts millimetres to Brother QL dots ([`Dpi::mm_to_dots`] for another printer).
#[must_use]
pub fn mm_to_dots(mm: f32) -> u32 {
    Dpi::BROTHER_QL.mm_to_dots(mm)
}

/// Barlow Semi Condensed Medium: the regular weight of the Barlow typeface.
pub static FONT_REGULAR: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../../fonts/BarlowSemiCondensed-Medium.ttf"))
        .expect("embedded font is valid")
});

/// Barlow Semi Condensed SemiBold: the bold weight of the Barlow typeface.
pub static FONT_BOLD: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!(
        "../../fonts/BarlowSemiCondensed-SemiBold.ttf"
    ))
    .expect("embedded font is valid")
});
