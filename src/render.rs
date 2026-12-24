use tiny_skia::{
    Color, FillRule, FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint,
    Rect, Stroke as Pen, Transform,
};

use crate::lines::{Colour, Highlight, Page, Point, Rgba, Stroke, Tool};

const PAGE_WIDTH: f32 = 1404.0;
const PAGE_HEIGHT: f32 = 1872.0;
const OUTPUT_SCALE: f32 = 2.0 / 3.0;
const SCREEN_DOTS_PER_INCH: f32 = 226.0;
pub const BACKGROUND_DOTS_PER_INCH: f32 = SCREEN_DOTS_PER_INCH * OUTPUT_SCALE;
const MAXIMUM_OUTPUT_HEIGHT_PIXELS: f32 = 2400.0;
const MINIMUM_STROKE_WIDTH_PIXELS: f32 = 1.0;
const HIGHLIGHTER_OPACITY: u8 = 96;
const OPAQUE: u8 = 255;
const MAXIMUM_PIXMAP_SIDE_PIXELS: f32 = 16_384.0;

#[derive(Debug, thiserror::Error)]
pub enum RenderProblem {
    #[error("pen colour {0} is not one the renderer knows")]
    UnknownColour(u32),
    #[error("the page measures {width} by {height} pixels, which cannot be drawn")]
    UnusableSize { width: f32, height: f32 },
    #[error("encoding the page as PNG failed: {0}")]
    Encoding(String),
}

struct Bounds {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Bounds {
    fn centred(width: f32, height: f32) -> Self {
        Self {
            left: -width / 2.0,
            top: 0.0,
            right: width / 2.0,
            bottom: height,
        }
    }

    fn include(&mut self, x: f32, y: f32, margin: f32) {
        if x.is_finite() && y.is_finite() {
            self.left = self.left.min(x - margin);
            self.top = self.top.min(y - margin);
            self.right = self.right.max(x + margin);
            self.bottom = self.bottom.max(y + margin);
        }
    }

    fn width(&self) -> f32 {
        self.right - self.left
    }

    fn height(&self) -> f32 {
        self.bottom - self.top
    }
}

pub fn render_png(page: &Page, background: Option<&Pixmap>) -> Result<Vec<u8>, RenderProblem> {
    let background_size = background.map(|image| {
        (
            pixels_as_length(image.width()) / OUTPUT_SCALE,
            pixels_as_length(image.height()) / OUTPUT_SCALE,
        )
    });
    let (page_width, page_height) = background_size.unwrap_or((PAGE_WIDTH, PAGE_HEIGHT));
    let mut bounds = Bounds::centred(page_width, page_height);
    for stroke in &page.strokes {
        for point in &stroke.points {
            bounds.include(point.x, point.y, point.width_pixels);
        }
    }
    for rectangle in page
        .highlights
        .iter()
        .flat_map(|highlight| &highlight.rectangles)
    {
        let corners = narrow(rectangle.x)
            .zip(narrow(rectangle.y))
            .zip(narrow(rectangle.x + rectangle.width).zip(narrow(rectangle.y + rectangle.height)));
        if let Some(((left, top), (right, bottom))) = corners {
            bounds.include(left, top, 0.0);
            bounds.include(right, bottom, 0.0);
        }
    }
    let scale = OUTPUT_SCALE.min(MAXIMUM_OUTPUT_HEIGHT_PIXELS / bounds.height());
    let width = bounds.width() * scale;
    let height = bounds.height() * scale;
    let mut pixmap = pixel_size(width)
        .zip(pixel_size(height))
        .and_then(|(width_pixels, height_pixels)| Pixmap::new(width_pixels, height_pixels))
        .ok_or(RenderProblem::UnusableSize { width, height })?;
    pixmap.fill(Color::WHITE);
    let transform = Transform::from_row(
        scale,
        0.0,
        0.0,
        scale,
        -bounds.left * scale,
        -bounds.top * scale,
    );
    if let Some(image) = background {
        let placement = Transform::from_row(
            scale / OUTPUT_SCALE,
            0.0,
            0.0,
            scale / OUTPUT_SCALE,
            (-page_width / 2.0 - bounds.left) * scale,
            -bounds.top * scale,
        );
        let paint = PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        };
        pixmap.draw_pixmap(0, 0, image.as_ref(), &paint, placement, None);
    }

    for highlight in &page.highlights {
        draw_highlight(&mut pixmap, highlight, transform)?;
    }
    for stroke in &page.strokes {
        draw_stroke(&mut pixmap, stroke, transform)?;
    }
    pixmap
        .encode_png()
        .map_err(|error| RenderProblem::Encoding(error.to_string()))
}

fn pixels_as_length(pixels: u32) -> f32 {
    u16::try_from(pixels).map_or(MAXIMUM_PIXMAP_SIDE_PIXELS, f32::from)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "std has no checked float to integer conversion; the value is checked to be finite, positive and in range first"
)]
fn pixel_size(length: f32) -> Option<u32> {
    let rounded = length.ceil();
    (1.0..=MAXIMUM_PIXMAP_SIDE_PIXELS)
        .contains(&rounded)
        .then_some(rounded as u32)
}

fn draw_highlight(
    pixmap: &mut Pixmap,
    highlight: &Highlight,
    transform: Transform,
) -> Result<(), RenderProblem> {
    let paint = paint(highlight.colour, HIGHLIGHTER_OPACITY)?;
    for rectangle in &highlight.rectangles {
        let area = narrow(rectangle.x)
            .zip(narrow(rectangle.y))
            .zip(narrow(rectangle.width).zip(narrow(rectangle.height)))
            .and_then(|((x, y), (width, height))| Rect::from_xywh(x, y, width, height));
        if let Some(area) = area {
            pixmap.fill_rect(area, &paint, transform, None);
        }
    }
    Ok(())
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "page coordinates fit comfortably in f32; std has no checked f64 to f32 conversion"
)]
fn narrow(value: f64) -> Option<f32> {
    let narrowed = value as f32;
    narrowed.is_finite().then_some(narrowed)
}

fn draw_stroke(
    pixmap: &mut Pixmap,
    stroke: &Stroke,
    transform: Transform,
) -> Result<(), RenderProblem> {
    match stroke.tool {
        Tool::Eraser => Ok(()),
        Tool::Highlighter => {
            let paint = paint(stroke.colour, HIGHLIGHTER_OPACITY)?;
            let width = average_width(&stroke.points);
            draw_polyline(pixmap, &stroke.points, &paint, width, transform);
            Ok(())
        }
        Tool::Pen => {
            let paint = paint(stroke.colour, OPAQUE)?;
            if let [only] = stroke.points.as_slice() {
                draw_dot(pixmap, *only, &paint, transform);
            }
            for pair in stroke.points.windows(2) {
                let width = (pair.iter().map(|point| point.width_pixels).sum::<f32>()) / 2.0;
                draw_polyline(pixmap, pair, &paint, width, transform);
            }
            Ok(())
        }
    }
}

fn average_width(points: &[Point]) -> f32 {
    let total: f32 = points.iter().map(|point| point.width_pixels).sum();
    let count = u16::try_from(points.len()).map_or(f32::from(u16::MAX), f32::from);
    if count > 0.0 { total / count } else { 0.0 }
}

fn draw_polyline(
    pixmap: &mut Pixmap,
    points: &[Point],
    paint: &Paint<'_>,
    width: f32,
    transform: Transform,
) {
    let mut builder = PathBuilder::new();
    let mut points = points.iter();
    let Some(first) = points.next() else {
        return;
    };
    builder.move_to(first.x, first.y);
    for point in points {
        builder.line_to(point.x, point.y);
    }
    let Some(path) = builder.finish() else {
        return;
    };
    let pen = Pen {
        width: width.max(MINIMUM_STROKE_WIDTH_PIXELS),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Pen::default()
    };
    pixmap.stroke_path(&path, paint, &pen, transform, None);
}

fn draw_dot(pixmap: &mut Pixmap, point: Point, paint: &Paint<'_>, transform: Transform) {
    let radius = point.width_pixels.max(MINIMUM_STROKE_WIDTH_PIXELS) / 2.0;
    if let Some(circle) = PathBuilder::from_circle(point.x, point.y, radius) {
        pixmap.fill_path(&circle, paint, FillRule::Winding, transform, None);
    }
}

fn paint(colour: Colour, opacity: u8) -> Result<Paint<'static>, RenderProblem> {
    let rgba = match colour.exact {
        Some(exact) => exact,
        None => palette(colour.palette_index, opacity)?,
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba.red, rgba.green, rgba.blue, rgba.alpha.min(opacity));
    paint.anti_alias = true;
    Ok(paint)
}

fn palette(index: u32, opacity: u8) -> Result<Rgba, RenderProblem> {
    let (red, green, blue) = match index {
        0 => (0, 0, 0),
        1 => (144, 144, 144),
        2 => (255, 255, 255),
        3 | 9 => (251, 247, 25),
        4 => (0, 255, 0),
        5 => (255, 192, 203),
        6 => (78, 105, 201),
        7 => (179, 62, 57),
        8 => (125, 125, 125),
        10 => (161, 216, 125),
        11 => (139, 208, 229),
        12 => (183, 130, 205),
        13 => (247, 232, 81),
        other => return Err(RenderProblem::UnknownColour(other)),
    };
    Ok(Rgba {
        red,
        green,
        blue,
        alpha: opacity,
    })
}

#[cfg(test)]
mod tests {
    use super::render_png;
    use crate::lines::parse_page;

    const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

    #[test]
    fn every_fixture_renders_to_a_png() {
        let directory = format!("{}/tests/fixtures/rmscene", env!("CARGO_MANIFEST_DIR"));
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|extension| extension == "rm") {
                let page = parse_page(&std::fs::read(&path).unwrap()).unwrap();
                let png =
                    render_png(&page, None).unwrap_or_else(|problem| panic!("{path:?}: {problem}"));
                assert!(png.starts_with(PNG_SIGNATURE), "{path:?}");
            }
        }
    }
}
