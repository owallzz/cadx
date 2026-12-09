use std::io::Cursor;

use png::{BitDepth, ColorType, Encoder};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, Stroke, Transform,
};

use crate::ctb::{EndCapStyle, JoinStyle};
use crate::error::{PlotError, PlotResult};
use crate::scene::{ClipRegion, DrawCommand, PlotPage};

const MAX_RASTER_DIM: u32 = 12_000;
const MAX_RASTER_PIXELS: u64 = 100_000_000;

/// Render a single [`PlotPage`] to a PNG byte buffer using `tiny-skia` and `png`.
pub fn render_png(page: &PlotPage, dpi: u32, plot_transparency: bool) -> PlotResult<Vec<u8>> {
    if dpi == 0 {
        return Err(PlotError::InvalidOptions(
            "DPI must be greater than zero".into(),
        ));
    }
    if page.width_mm <= 0.0 || page.height_mm <= 0.0 {
        return Err(PlotError::InvalidOptions(
            "page dimensions must be positive".into(),
        ));
    }

    let target_px_per_mm = f64::from(dpi) / 25.4;
    let max_scale_w = f64::from(MAX_RASTER_DIM) / page.width_mm;
    let max_scale_h = f64::from(MAX_RASTER_DIM) / page.height_mm;
    let mut px_per_mm = target_px_per_mm.min(max_scale_w).min(max_scale_h);

    let est_pixels = (page.width_mm * px_per_mm) * (page.height_mm * px_per_mm);
    if est_pixels > MAX_RASTER_PIXELS as f64 {
        let factor = (MAX_RASTER_PIXELS as f64 / est_pixels).sqrt();
        px_per_mm *= factor;
    }

    let width_px = (page.width_mm * px_per_mm).round().max(1.0) as u32;
    let height_px = (page.height_mm * px_per_mm).round().max(1.0) as u32;

    let mut pixmap = Pixmap::new(width_px, height_px).ok_or_else(|| {
        PlotError::RenderError(format!(
            "failed to allocate {width_px}x{height_px} raster pixmap"
        ))
    })?;

    let [bg_r, bg_g, bg_b, bg_a] = page.background;
    pixmap.fill(Color::from_rgba8(bg_r, bg_g, bg_b, bg_a));

    let scale_x = f64::from(width_px) / page.width_mm;
    let scale_y = f64::from(height_px) / page.height_mm;
    let avg_scale = 0.5 * (scale_x + scale_y);

    let mut clip_stack: Vec<Mask> = Vec::new();

    for cmd in &page.commands {
        match cmd {
            DrawCommand::PushClip(region) => {
                let mut mask = Mask::new(width_px, height_px).ok_or_else(|| {
                    PlotError::RenderError("failed to allocate raster clip mask".into())
                })?;
                if let Some(path) = build_clip_path(region, page.height_mm, scale_x, scale_y) {
                    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
                }
                if let Some(parent) = clip_stack.last() {
                    intersect_masks(&mut mask, parent);
                }
                clip_stack.push(mask);
            }
            DrawCommand::PopClip => {
                clip_stack.pop();
            }
            DrawCommand::Polyline {
                points_mm,
                closed,
                stroke,
            } => {
                let Some(path) =
                    build_polyline_path(points_mm, *closed, page.height_mm, scale_x, scale_y)
                else {
                    continue;
                };
                let opacity = if plot_transparency {
                    stroke.opacity
                } else {
                    1.0
                };
                let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
                if alpha == 0 {
                    continue;
                }
                let mut paint = Paint::default();
                paint.set_color_rgba8(stroke.color[0], stroke.color[1], stroke.color[2], alpha);
                paint.anti_alias = true;

                let stroke_style = Stroke {
                    width: ((stroke.width_mm * avg_scale) as f32).max(0.75),
                    miter_limit: 4.0,
                    line_cap: map_line_cap(stroke.end_cap),
                    line_join: map_line_join(stroke.join_style),
                    dash: None,
                };
                pixmap.stroke_path(
                    &path,
                    &paint,
                    &stroke_style,
                    Transform::identity(),
                    clip_stack.last(),
                );
            }
            DrawCommand::FillPolygon {
                rings_mm,
                color,
                opacity,
                even_odd,
            } => {
                let Some(path) =
                    build_polygon_path(rings_mm, page.height_mm, scale_x, scale_y)
                else {
                    continue;
                };
                let effective_opacity = if plot_transparency { *opacity } else { 1.0 };
                let alpha = (effective_opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
                if alpha == 0 {
                    continue;
                }
                let mut paint = Paint::default();
                paint.set_color_rgba8(color[0], color[1], color[2], alpha);
                paint.anti_alias = true;

                let fill_rule = if *even_odd {
                    FillRule::EvenOdd
                } else {
                    FillRule::Winding
                };
                pixmap.fill_path(
                    &path,
                    &paint,
                    fill_rule,
                    Transform::identity(),
                    clip_stack.last(),
                );
            }
        }
    }

    let mut rgba = Vec::with_capacity((width_px as usize) * (height_px as usize) * 4);
    for px in pixmap.pixels() {
        let c = px.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }

    let mut out = Vec::new();
    {
        let cursor = Cursor::new(&mut out);
        let mut encoder = Encoder::new(cursor, width_px, height_px);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| PlotError::RenderError(format!("PNG header error: {e}")))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| PlotError::RenderError(format!("PNG encode error: {e}")))?;
    }

    Ok(out)
}

#[inline]
fn to_px(x_mm: f64, y_mm: f64, page_height_mm: f64, scale_x: f64, scale_y: f64) -> (f32, f32) {
    (
        (x_mm * scale_x) as f32,
        ((page_height_mm - y_mm) * scale_y) as f32,
    )
}

fn build_clip_path(
    region: &ClipRegion,
    page_height_mm: f64,
    scale_x: f64,
    scale_y: f64,
) -> Option<Path> {
    let mut pb = PathBuilder::new();
    match region {
        ClipRegion::Rect {
            min_x_mm,
            min_y_mm,
            max_x_mm,
            max_y_mm,
        } => {
            let (x0, y1) = to_px(*min_x_mm, *min_y_mm, page_height_mm, scale_x, scale_y);
            let (x1, y0) = to_px(*max_x_mm, *max_y_mm, page_height_mm, scale_x, scale_y);
            let left = x0.min(x1);
            let top = y0.min(y1);
            let w = (x1 - x0).abs();
            let h = (y1 - y0).abs();
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            pb.push_rect(tiny_skia::Rect::from_xywh(left, top, w, h)?);
        }
        ClipRegion::Polygon { ring_mm } => {
            if ring_mm.len() < 3 {
                return None;
            }
            let (x0, y0) = to_px(ring_mm[0].0, ring_mm[0].1, page_height_mm, scale_x, scale_y);
            pb.move_to(x0, y0);
            for &(px, py) in &ring_mm[1..] {
                let (x, y) = to_px(px, py, page_height_mm, scale_x, scale_y);
                pb.line_to(x, y);
            }
            pb.close();
        }
    }
    pb.finish()
}

fn build_polyline_path(
    points_mm: &[(f64, f64)],
    closed: bool,
    page_height_mm: f64,
    scale_x: f64,
    scale_y: f64,
) -> Option<Path> {
    if points_mm.is_empty() {
        return None;
    }
    let mut pb = PathBuilder::new();
    let (x0, y0) = to_px(
        points_mm[0].0,
        points_mm[0].1,
        page_height_mm,
        scale_x,
        scale_y,
    );
    pb.move_to(x0, y0);
    if points_mm.len() == 1 {
        pb.line_to(x0 + 0.01, y0);
    } else {
        for &(px, py) in &points_mm[1..] {
            let (x, y) = to_px(px, py, page_height_mm, scale_x, scale_y);
            pb.line_to(x, y);
        }
        if closed {
            pb.close();
        }
    }
    pb.finish()
}

fn build_polygon_path(
    rings_mm: &[Vec<(f64, f64)>],
    page_height_mm: f64,
    scale_x: f64,
    scale_y: f64,
) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut has_ring = false;
    for ring in rings_mm {
        if ring.len() < 3 {
            continue;
        }
        has_ring = true;
        let (x0, y0) = to_px(ring[0].0, ring[0].1, page_height_mm, scale_x, scale_y);
        pb.move_to(x0, y0);
        for &(px, py) in &ring[1..] {
            let (x, y) = to_px(px, py, page_height_mm, scale_x, scale_y);
            pb.line_to(x, y);
        }
        pb.close();
    }
    if !has_ring {
        return None;
    }
    pb.finish()
}

fn intersect_masks(dst: &mut Mask, src: &Mask) {
    for (d, &s) in dst.data_mut().iter_mut().zip(src.data().iter()) {
        *d = ((u16::from(*d) * u16::from(s) + 127) / 255) as u8;
    }
}

fn map_line_cap(cap: EndCapStyle) -> LineCap {
    match cap {
        EndCapStyle::Butt => LineCap::Butt,
        EndCapStyle::Square | EndCapStyle::Diamond => LineCap::Square,
        EndCapStyle::Round | EndCapStyle::UseObject => LineCap::Round,
    }
}

fn map_line_join(join: JoinStyle) -> LineJoin {
    match join {
        JoinStyle::Miter => LineJoin::Miter,
        JoinStyle::Bevel => LineJoin::Bevel,
        JoinStyle::Round | JoinStyle::Diamond | JoinStyle::UseObject => LineJoin::Round,
    }
}
