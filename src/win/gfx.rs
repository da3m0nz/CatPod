//! Direct2D/DirectWrite helpers, the embedded Vazirmatn font and
//! the YoRHa Software palette.

use super::util::wide;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{BOOL, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{AddFontMemResourceEx, HDC};

// Every piece of text in CatPod, English and Persian, is set in Vazirmatn
// (the owner's choice), in four weights.
pub const VAZIRMATN_400: &[u8] = include_bytes!("../../assets/fonts/Vazirmatn-400.ttf");
pub const VAZIRMATN_500: &[u8] = include_bytes!("../../assets/fonts/Vazirmatn-500.ttf");
pub const VAZIRMATN_600: &[u8] = include_bytes!("../../assets/fonts/Vazirmatn-600.ttf");
pub const VAZIRMATN_700: &[u8] = include_bytes!("../../assets/fonts/Vazirmatn-700.ttf");
const FONTS: [&[u8]; 4] = [VAZIRMATN_400, VAZIRMATN_500, VAZIRMATN_600, VAZIRMATN_700];
/// The family name, for DirectWrite and for GDI (the search box, menus).
pub const FAMILY: &str = "Vazirmatn";

#[derive(Clone, Copy, PartialEq)]
pub struct Color(pub u32, pub f32);

impl Color {
    pub const fn hex(rgb: u32) -> Color {
        Color(rgb, 1.0)
    }
    pub const fn alpha(self, alpha: f32) -> Color {
        Color(self.0, alpha)
    }
    pub fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: ((self.0 >> 16) & 0xFF) as f32 / 255.0,
            g: ((self.0 >> 8) & 0xFF) as f32 / 255.0,
            b: (self.0 & 0xFF) as f32 / 255.0,
            a: self.1,
        }
    }
    /// `self` moved toward `other` by `t` (0 to 1), opaque.
    pub fn mix(self, other: Color, t: f32) -> Color {
        let channel = |shift: u32| {
            let a = ((self.0 >> shift) & 0xFF) as f32;
            let b = ((other.0 >> shift) & 0xFF) as f32;
            ((a + (b - a) * t).round() as u32).min(255) << shift
        };
        Color(channel(16) | channel(8) | channel(0), 1.0)
    }

    /// GDI COLORREF (0x00BBGGRR), for native controls.
    pub fn colorref(self) -> u32 {
        ((self.0 & 0xFF) << 16) | (self.0 & 0xFF00) | ((self.0 >> 16) & 0xFF)
    }
}

/// YoRHa Software palette, mapped to roles.
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub background: Color,
    pub surface: Color,
    /// Raised fields and menus (Yorify's --bg-elev).
    pub elevated: Color,
    /// Pointer over a control (--bg-hover).
    pub hover: Color,
    /// Resting fill of pills and the selected row (--bg-active).
    pub selected: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    /// Gold: fills of switched-on controls, focus.
    pub accent: Color,
    /// Gold as text (gold-deep on paper).
    pub accent_text: Color,
    /// Text on a gold fill.
    pub on_accent: Color,
    pub highlight: Color,
    pub on_primary: Color,
    pub primary: Color,
    pub error: Color,
    /// Moss: charging, done.
    pub success: Color,
}

pub const PAPER: u32 = 0xF2F1EC;
pub const PAPER_MID: u32 = 0xE8E5DC;
pub const HAIRLINE: u32 = 0xD9D6CC;
pub const INK: u32 = 0x1F1E1C;
pub const INK_DEEP: u32 = 0x14140F;
pub const NIGHT_RAISED: u32 = 0x2A2925;
pub const MUTE: u32 = 0x6E6D66;
pub const NIGHT_BORDER: u32 = 0x34332E;
pub const ELEVATED: u32 = 0xFBFAF7;
pub const DUSK_TEXT: u32 = 0xC9C7BF;
pub const GOLD: u32 = 0xE0A23B;
pub const GOLD_TINT: u32 = 0xFAEBCD;
pub const GOLD_DEEP: u32 = 0x886000;
pub const CORAL_DEEP: u32 = 0xB04028;
pub const MOSS: u32 = 0x4F8A5B;
pub const MOSS_SOFT: u32 = 0x86BE92;
pub const CORAL_SOFT: u32 = 0xF8A088;

impl Palette {
    /// The same roles as Yorify's stylesheet, so the apps look alike.
    pub fn new(dark: bool) -> Palette {
        if dark {
            Palette {
                dark,
                background: Color::hex(INK_DEEP),
                surface: Color::hex(INK),
                elevated: Color::hex(INK),
                hover: Color::hex(PAPER).alpha(0.06),
                selected: Color::hex(PAPER).alpha(0.11),
                border: Color::hex(NIGHT_BORDER),
                text: Color::hex(PAPER),
                muted: Color::hex(DUSK_TEXT),
                accent: Color::hex(GOLD),
                accent_text: Color::hex(GOLD),
                on_accent: Color::hex(INK),
                highlight: Color::hex(GOLD).alpha(0.28),
                on_primary: Color::hex(INK),
                primary: Color::hex(PAPER),
                error: Color::hex(CORAL_SOFT),
                success: Color::hex(MOSS_SOFT),
            }
        } else {
            Palette {
                dark,
                background: Color::hex(PAPER),
                surface: Color::hex(PAPER_MID),
                elevated: Color::hex(ELEVATED),
                hover: Color::hex(INK).alpha(0.05),
                selected: Color::hex(INK).alpha(0.09),
                border: Color::hex(HAIRLINE),
                text: Color::hex(INK),
                muted: Color::hex(MUTE),
                accent: Color::hex(GOLD),
                accent_text: Color::hex(GOLD_DEEP),
                on_accent: Color::hex(INK),
                highlight: Color::hex(GOLD_TINT),
                on_primary: Color::hex(PAPER),
                primary: Color::hex(INK),
                error: Color::hex(CORAL_DEEP),
                success: Color::hex(MOSS),
            }
        }
    }

    /// The colour a semi-transparent role ends up as on the window background.
    pub fn solid(&self, color: Color) -> Color {
        let mix = |shift: u32| {
            let top = ((color.0 >> shift) & 0xFF) as f32;
            let bottom = ((self.background.0 >> shift) & 0xFF) as f32;
            ((top * color.1 + bottom * (1.0 - color.1)).round() as u32) << shift
        };
        Color::hex(mix(16) | mix(8) | mix(0))
    }
}

pub fn rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right, bottom }
}

pub fn rounded(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }
}

pub fn point(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Regular,
    Medium,
    Semibold,
    Bold,
}

impl Face {
    pub fn weight(self) -> DWRITE_FONT_WEIGHT {
        match self {
            Face::Regular => DWRITE_FONT_WEIGHT_NORMAL,
            Face::Medium => DWRITE_FONT_WEIGHT_MEDIUM,
            Face::Semibold => DWRITE_FONT_WEIGHT_SEMI_BOLD,
            Face::Bold => DWRITE_FONT_WEIGHT_BOLD,
        }
    }
}

pub struct Graphics {
    pub d2d: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    collection: Option<IDWriteFontCollection>,
    fallback: Option<IDWriteFontFallback>,
    target: ID2D1DCRenderTarget,
    stroke_round: ID2D1StrokeStyle,
    /// Icon outlines, built once each.
    icons: std::cell::RefCell<std::collections::HashMap<crate::icons::Icon, Option<ID2D1PathGeometry>>>,
}

impl Graphics {
    pub fn new() -> windows::core::Result<Graphics> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let (collection, fallback) = load_fonts(&dwrite).unwrap_or((None, None));
            let properties = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target = d2d.CreateDCRenderTarget(&properties)?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let stroke_round = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            Ok(Graphics { d2d, dwrite, collection, fallback, target, stroke_round, icons: Default::default() })
        }
    }

    pub fn has_brand_fonts(&self) -> bool {
        self.collection.is_some()
    }

    /// Starts drawing into a GDI device context (window paint or list custom draw).
    pub fn begin(&self, hdc: HDC, area: &RECT) -> Option<Canvas<'_>> {
        unsafe {
            self.target.BindDC(hdc, area).ok()?;
            self.target.BeginDraw();
            self.target.SetTransform(&windows::Foundation::Numerics::Matrix3x2::identity());
        }
        Some(Canvas { graphics: self, target: &self.target })
    }

    pub fn format(&self, size: f32, face: Face, rtl_ui: bool) -> Option<IDWriteTextFormat> {
        let persian = rtl_ui;
        let weight = face.weight();
        let family = if self.collection.is_some() { FAMILY } else { "Segoe UI" };
        let family = wide(family);
        let locale = wide(if persian { "fa-IR" } else { "en-us" });
        unsafe {
            let format = self
                .dwrite
                .CreateTextFormat(
                    PCWSTR(family.as_ptr()),
                    self.collection.as_ref(),
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    PCWSTR(locale.as_ptr()),
                )
                .ok()?;
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if let (Some(fallback), Ok(format1)) = (&self.fallback, format.cast::<IDWriteTextFormat1>()) {
                let _ = format1.SetFontFallback(fallback);
            }
            let ellipsis = self.dwrite.CreateEllipsisTrimmingSign(&format).ok();
            let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = format.SetTrimming(&trimming, ellipsis.as_ref());
            Some(format)
        }
    }

    pub fn layout(&self, text: &str, format: &IDWriteTextFormat, width: f32, height: f32) -> Option<IDWriteTextLayout> {
        let units: Vec<u16> = text.encode_utf16().collect();
        unsafe { self.dwrite.CreateTextLayout(&units, format, width.max(1.0), height.max(1.0)).ok() }
    }

    /// The icon's outline in its 20 x 20 box, built from its SVG path data.
    fn icon_geometry(&self, icon: crate::icons::Icon) -> Option<ID2D1PathGeometry> {
        if let Some(cached) = self.icons.borrow().get(&icon) {
            return cached.clone();
        }
        let geometry = build_path(&self.d2d, icon.path());
        self.icons.borrow_mut().insert(icon, geometry.clone());
        geometry
    }

    pub fn text_width(&self, text: &str, format: &IDWriteTextFormat) -> f32 {
        self.layout(text, format, 10_000.0, 100.0)
            .and_then(|layout| unsafe {
                let mut metrics = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut metrics).ok().map(|_| metrics)
            })
            .map_or(0.0, |metrics| metrics.widthIncludingTrailingWhitespace)
    }
}

/// Makes the embedded fonts available to DirectWrite (and to GDI, for the
/// search box), with Vazirmatn as the fallback for Persian and Arabic script.
fn load_fonts(dwrite: &IDWriteFactory) -> windows::core::Result<(Option<IDWriteFontCollection>, Option<IDWriteFontFallback>)> {
    for data in FONTS {
        let mut count = 0u32;
        unsafe {
            let _ = AddFontMemResourceEx(data.as_ptr() as *const _, data.len() as u32, None, &mut count);
        }
    }
    unsafe {
        let factory5: IDWriteFactory5 = dwrite.cast()?;
        let loader = factory5.CreateInMemoryFontFileLoader()?;
        factory5.RegisterFontFileLoader(&loader)?;
        let builder = factory5.CreateFontSetBuilder()?;
        for data in FONTS {
            let file = loader.CreateInMemoryFontFileReference(&factory5, data.as_ptr() as *const _, data.len() as u32, None)?;
            builder.AddFontFile(&file)?;
        }
        let set = builder.CreateFontSet()?;
        let collection: IDWriteFontCollection1 = factory5.CreateFontCollectionFromFontSet(&set)?;
        let collection: IDWriteFontCollection = collection.cast()?;
        let fallback = (|| -> windows::core::Result<IDWriteFontFallback> {
            let factory2: IDWriteFactory2 = dwrite.cast()?;
            let builder = factory2.CreateFontFallbackBuilder()?;
            let ranges = [
                DWRITE_UNICODE_RANGE { first: 0x0600, last: 0x06FF },
                DWRITE_UNICODE_RANGE { first: 0x0750, last: 0x077F },
                DWRITE_UNICODE_RANGE { first: 0xFB50, last: 0xFDFF },
                DWRITE_UNICODE_RANGE { first: 0xFE70, last: 0xFEFF },
                DWRITE_UNICODE_RANGE { first: 0x200C, last: 0x200F },
            ];
            let name = wide("Vazirmatn");
            let names = [name.as_ptr() as *const u16];
            builder.AddMapping(&ranges, &names, &collection, None, None, 1.0)?;
            let system = factory2.GetSystemFontFallback()?;
            builder.AddMappings(&system)?;
            builder.CreateFontFallback()
        })()
        .ok();
        Ok((Some(collection), fallback))
    }
}

/// Turns SVG path data into a Direct2D geometry (non-zero fill, as in SVG).
fn build_path(d2d: &ID2D1Factory, data: &str) -> Option<ID2D1PathGeometry> {
    use crate::svgpath::Segment;
    let segments = crate::svgpath::parse_curves(data)?;
    unsafe {
        let geometry = d2d.CreatePathGeometry().ok()?;
        let sink = geometry.Open().ok()?;
        sink.SetFillMode(D2D1_FILL_MODE_WINDING);
        let mut open = false;
        let p = |x: f32, y: f32| point(x, y);
        for segment in segments {
            match segment {
                Segment::Move(x, y) => {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                    sink.BeginFigure(p(x, y), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                }
                _ if !open => return None,
                Segment::Line(x, y) => sink.AddLine(p(x, y)),
                Segment::Cubic(a, b, c) => sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: p(a[0], a[1]), point2: p(b[0], b[1]), point3: p(c[0], c[1]) }),
                Segment::Quad(a, b) => sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: p(a[0], a[1]), point2: p(b[0], b[1]) }),
                Segment::Arc { radius, rotation, large, sweep, to } => sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: p(to[0], to[1]),
                    size: D2D_SIZE_F { width: radius[0], height: radius[1] },
                    rotationAngle: rotation,
                    // SVG's sweep flag 1 turns toward positive angles: clockwise with y down.
                    sweepDirection: if sweep { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                    arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                }),
                Segment::Close => {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                }
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        sink.Close().ok()?;
        Some(geometry)
    }
}

pub struct Canvas<'a> {
    graphics: &'a Graphics,
    pub target: &'a ID2D1DCRenderTarget,
}

impl Canvas<'_> {
    pub fn brush(&self, color: Color) -> Option<ID2D1SolidColorBrush> {
        unsafe { self.target.CreateSolidColorBrush(&color.d2d(), None).ok() }
    }

    pub fn clear(&self, color: Color) {
        unsafe { self.target.Clear(Some(&color.d2d())) }
    }

    pub fn fill(&self, r: D2D_RECT_F, radius: f32, color: Color) {
        if let Some(brush) = self.brush(color) {
            unsafe {
                if radius > 0.0 {
                    self.target.FillRoundedRectangle(&rounded(r, radius), &brush);
                } else {
                    self.target.FillRectangle(&r, &brush);
                }
            }
        }
    }

    pub fn stroke(&self, r: D2D_RECT_F, radius: f32, color: Color, width: f32) {
        if let Some(brush) = self.brush(color) {
            let inset = width / 2.0;
            let r = rect(r.left + inset, r.top + inset, r.right - inset, r.bottom - inset);
            unsafe { self.target.DrawRoundedRectangle(&rounded(r, radius), &brush, width, None) }
        }
    }

    pub fn line(&self, from: D2D_POINT_2F, to: D2D_POINT_2F, color: Color, width: f32) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.target.DrawLine(from, to, &brush, width, &self.graphics.stroke_round) }
        }
    }

    pub fn circle(&self, center: D2D_POINT_2F, radius: f32, color: Color, width: f32) {
        if let Some(brush) = self.brush(color) {
            let ellipse = D2D1_ELLIPSE { point: center, radiusX: radius, radiusY: radius };
            unsafe { self.target.DrawEllipse(&ellipse, &brush, width, None) }
        }
    }

    pub fn text(&self, text: &str, format: &IDWriteTextFormat, r: D2D_RECT_F, color: Color, align: DWRITE_TEXT_ALIGNMENT) {
        let Some(layout) = self.graphics.layout(text, format, r.right - r.left, r.bottom - r.top) else { return };
        unsafe {
            // From the text itself, so Persian words joined by a ZWNJ keep their order.
            let _ = layout.SetReadingDirection(if first_strong_is_rtl(text) { DWRITE_READING_DIRECTION_RIGHT_TO_LEFT } else { DWRITE_READING_DIRECTION_LEFT_TO_RIGHT });
            let _ = layout.SetTextAlignment(align);
        }
        self.layout(&layout, point(r.left, r.top), color);
    }

    /// Text placed against one side of `r` (`right` is the physical side), with
    /// its reading direction taken from the text itself, as the search window does.
    pub fn text_side(&self, text: &str, format: &IDWriteTextFormat, r: D2D_RECT_F, color: Color, right: bool, rtl_ui: bool) {
        let Some(layout) = self.graphics.layout(text, format, r.right - r.left, r.bottom - r.top) else { return };
        let rtl_text = first_strong_is_rtl(text) || (rtl_ui && !text.chars().any(|c| c.is_alphabetic()));
        unsafe {
            // Set both ways: a Persian format reads right to left by default.
            let _ = layout.SetReadingDirection(if rtl_text { DWRITE_READING_DIRECTION_RIGHT_TO_LEFT } else { DWRITE_READING_DIRECTION_LEFT_TO_RIGHT });
        }
        let alignment = if right == rtl_text { DWRITE_TEXT_ALIGNMENT_LEADING } else { DWRITE_TEXT_ALIGNMENT_TRAILING };
        unsafe {
            let _ = layout.SetTextAlignment(alignment);
        }
        self.layout(&layout, point(r.left, r.top), color);
    }

    pub fn layout(&self, layout: &IDWriteTextLayout, origin: D2D_POINT_2F, color: Color) {
        if let Some(brush) = self.brush(color) {
            unsafe { self.target.DrawTextLayout(origin, layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) }
        }
    }

    pub fn bitmap(&self, image: &super::runner::Image, r: D2D_RECT_F, opacity: f32) {
        let premultiplied: Vec<u8> = image
            .pixels
            .chunks_exact(4)
            .flat_map(|p| {
                let a = p[3] as u32;
                [(p[2] as u32 * a / 255) as u8, (p[1] as u32 * a / 255) as u8, (p[0] as u32 * a / 255) as u8, p[3]]
            })
            .collect();
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe {
            let size = D2D_SIZE_U { width: image.width, height: image.height };
            if let Ok(bitmap) = self.target.CreateBitmap(size, Some(premultiplied.as_ptr() as *const _), image.width * 4, &properties) {
                self.target.DrawBitmap(&bitmap, Some(&r), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
        }
    }

    /// Draws an interface icon `size` DIPs wide, centred on `center`.
    /// Set `mirror` for icons that point a way (chevrons) in right-to-left layouts.
    pub fn icon(&self, icon: crate::icons::Icon, center: D2D_POINT_2F, size: f32, color: Color, mirror: bool) {
        let Some(geometry) = self.graphics.icon_geometry(icon) else { return };
        let Some(brush) = self.brush(color) else { return };
        unsafe {
            let mut previous = windows::Foundation::Numerics::Matrix3x2::default();
            self.target.GetTransform(&mut previous);
            let k = size / 20.0;
            let sx = if mirror { -k } else { k };
            let local = windows::Foundation::Numerics::Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: k, M31: center.x - 10.0 * sx, M32: center.y - 10.0 * k };
            self.target.SetTransform(&(local * previous));
            self.target.FillGeometry(&geometry, &brush, None);
            self.target.SetTransform(&previous);
        }
    }

    /// A filled circle.
    pub fn disc(&self, center: D2D_POINT_2F, radius: f32, color: Color) {
        if let Some(brush) = self.brush(color) {
            let ellipse = D2D1_ELLIPSE { point: center, radiusX: radius, radiusY: radius };
            unsafe { self.target.FillEllipse(&ellipse, &brush) }
        }
    }

    pub fn end(self) {
        unsafe {
            let _ = self.target.EndDraw(None, None);
        }
    }
}

pub fn set_range_weight(layout: &IDWriteTextLayout, start: u32, length: u32, weight: DWRITE_FONT_WEIGHT) {
    unsafe {
        let _ = layout.SetFontWeight(weight, DWRITE_TEXT_RANGE { startPosition: start, length });
    }
}

pub fn hit_box(layout: &IDWriteTextLayout, start: u32, length: u32) -> Vec<D2D_RECT_F> {
    unsafe {
        let mut count = 0u32;
        let _ = layout.HitTestTextRange(start, length, 0.0, 0.0, None, &mut count);
        if count == 0 {
            return Vec::new();
        }
        let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
        if layout.HitTestTextRange(start, length, 0.0, 0.0, Some(&mut metrics), &mut count).is_err() {
            return Vec::new();
        }
        metrics.iter().map(|m| rect(m.left, m.top, m.left + m.width, m.top + m.height)).collect()
    }
}

/// File names are shown as typed: no contextual alternates (some fonts turn "32x86"
/// into "32×86"), and tabular figures for numbers in columns.
pub fn literal(graphics: &Graphics, layout: &IDWriteTextLayout, length: u32, tabular: bool) {
    unsafe {
        if let Ok(typography) = graphics.dwrite.CreateTypography() {
            let _ = typography.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_CONTEXTUAL_ALTERNATES, parameter: 0 });
            if tabular {
                let _ = typography.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 });
            }
            let _ = layout.SetTypography(&typography, DWRITE_TEXT_RANGE { startPosition: 0, length });
        }
    }
}

pub fn rtl_reading(layout: &IDWriteTextLayout) {
    unsafe {
        let _ = layout.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
    }
}

pub fn first_strong_is_rtl(text: &str) -> bool {
    for c in text.chars() {
        let u = c as u32;
        if (0x0590..=0x08FF).contains(&u) || (0xFB1D..=0xFEFC).contains(&u) {
            return true;
        }
        if c.is_alphabetic() {
            return false;
        }
    }
    false
}

pub fn unused(_: BOOL) {}
