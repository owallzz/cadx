use std::fmt::Write as _;

use crate::ctb::{EndCapStyle, JoinStyle};
use crate::error::{PlotError, PlotResult};
use crate::scene::{ClipRegion, DrawCommand, PlotPage};

/// Render a single [`PlotPage`] to an SVG document (in millimeters).
pub fn render_svg(page: &PlotPage, plot_transparency: bool) -> PlotResult<Vec<u8>> {
    if page.width_mm <= 0.0 || page.height_mm <= 0.0 {
        return Err(PlotError::InvalidOptions(
            "page dimensions must be positive".into(),
        ));
    }

    let mut defs = String::new();
    let mut body = String::new();
    let mut clip_counter = 0usize;
    let mut open_clips = 0usize;

    let [bg_r, bg_g, bg_b, bg_a] = page.background;
    if bg_a > 0 {
        let opacity = f64::from(bg_a) / 255.0;
        let _ = write!(
            body,
            r#"<rect x="0" y="0" width="{w}" height="{h}" fill="rgb({bg_r},{bg_g},{bg_b})""#,
            w = fmt_num(page.width_mm),
            h = fmt_num(page.height_mm),
        );
        if bg_a < 255 {
            let _ = write!(body, r#" fill-opacity="{op}""#, op = fmt_num(opacity));
        }
        body.push_str("/>\n");
    }

    for cmd in &page.commands {
        match cmd {
            DrawCommand::PushClip(region) => {
                clip_counter += 1;
                let id = format!("clip_{clip_counter}");
                defs.push_str(&format!(r#"<clipPath id="{id}">"#));
                match region {
                    ClipRegion::Rect {
                        min_x_mm,
                        min_y_mm,
                        max_x_mm,
                        max_y_mm,
                    } => {
                        let x0 = min_x_mm.min(*max_x_mm);
                        let x1 = min_x_mm.max(*max_x_mm);
                        let y_top = page.height_mm - min_y_mm.max(*max_y_mm);
                        let w = (x1 - x0).max(0.0);
                        let h = (max_y_mm - min_y_mm).abs();
                        let _ = write!(
                            defs,
                            r#"<rect x="{}" y="{}" width="{}" height="{}"/>"#,
                            fmt_num(x0),
                            fmt_num(y_top),
                            fmt_num(w),
                            fmt_num(h),
                        );
                    }
                    ClipRegion::Polygon { ring_mm } => {
                        if !ring_mm.is_empty() {
                            let mut d = String::new();
                            append_ring_path(&mut d, ring_mm, page.height_mm);
                            let _ = write!(defs, r#"<path d="{d}"/>"#);
                        }
                    }
                }
                defs.push_str("</clipPath>\n");
                let _ = writeln!(body, r#"<g clip-path="url(#{id})">"#);
                open_clips += 1;
            }
            DrawCommand::PopClip => {
                if open_clips > 0 {
                    body.push_str("</g>\n");
                    open_clips -= 1;
                }
            }
            DrawCommand::Polyline {
                points_mm,
                closed,
                stroke,
            } => {
                if points_mm.is_empty() {
                    continue;
                }
                let opacity = if plot_transparency {
                    stroke.opacity.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if opacity <= 0.0 {
                    continue;
                }
                let mut d = String::new();
                let x0 = points_mm[0].0;
                let y0 = page.height_mm - points_mm[0].1;
                let _ = write!(d, "M{} {}", fmt_num(x0), fmt_num(y0));
                if points_mm.len() == 1 {
                    let _ = write!(d, " L{} {}", fmt_num(x0 + 0.01), fmt_num(y0));
                } else {
                    for &(px, py) in &points_mm[1..] {
                        let _ = write!(d, " L{} {}", fmt_num(px), fmt_num(page.height_mm - py));
                    }
                    if *closed {
                        d.push('Z');
                    }
                }
                let cap = match stroke.end_cap {
                    EndCapStyle::Butt => "butt",
                    EndCapStyle::Square | EndCapStyle::Diamond => "square",
                    EndCapStyle::Round | EndCapStyle::UseObject => "round",
                };
                let join = match stroke.join_style {
                    JoinStyle::Miter => "miter",
                    JoinStyle::Bevel => "bevel",
                    JoinStyle::Round | JoinStyle::Diamond | JoinStyle::UseObject => "round",
                };
                let [r, g, b] = stroke.color;
                let width = stroke.width_mm.max(0.05);
                let _ = write!(
                    body,
                    r#"<path d="{d}" fill="none" stroke="rgb({r},{g},{b})" stroke-width="{w}" stroke-linecap="{cap}" stroke-linejoin="{join}""#,
                    w = fmt_num(width),
                );
                if opacity < 0.999 {
                    let _ = write!(body, r#" stroke-opacity="{}""#, fmt_num(opacity));
                }
                body.push_str("/>\n");
            }
            DrawCommand::FillPolygon {
                rings_mm,
                color,
                opacity,
                even_odd,
            } => {
                let effective_opacity = if plot_transparency {
                    opacity.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if effective_opacity <= 0.0 {
                    continue;
                }
                let mut d = String::new();
                for ring in rings_mm {
                    if ring.len() < 3 {
                        continue;
                    }
                    if !d.is_empty() {
                        d.push(' ');
                    }
                    append_ring_path(&mut d, ring, page.height_mm);
                }
                if d.is_empty() {
                    continue;
                }
                let [r, g, b] = *color;
                let rule = if *even_odd { "evenodd" } else { "nonzero" };
                let _ = write!(
                    body,
                    r#"<path d="{d}" fill="rgb({r},{g},{b})" fill-rule="{rule}" stroke="none""#,
                );
                if effective_opacity < 0.999 {
                    let _ = write!(body, r#" fill-opacity="{}""#, fmt_num(effective_opacity));
                }
                body.push_str("/>\n");
            }
        }
    }

    while open_clips > 0 {
        body.push_str("</g>\n");
        open_clips -= 1;
    }

    let mut out = String::with_capacity(defs.len() + body.len() + 256);
    let _ = writeln!(
        out,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}">"#,
        w = fmt_num(page.width_mm),
        h = fmt_num(page.height_mm),
    );
    let _ = writeln!(out, "<title>{}</title>", xml_escape(&page.name));
    if !defs.is_empty() {
        out.push_str("<defs>\n");
        out.push_str(&defs);
        out.push_str("</defs>\n");
    }
    out.push_str(&body);
    out.push_str("</svg>\n");

    Ok(out.into_bytes())
}

fn append_ring_path(out: &mut String, ring_mm: &[(f64, f64)], page_height_mm: f64) {
    let _ = write!(
        out,
        "M{} {}",
        fmt_num(ring_mm[0].0),
        fmt_num(page_height_mm - ring_mm[0].1)
    );
    for &(px, py) in &ring_mm[1..] {
        let _ = write!(
            out,
            " L{} {}",
            fmt_num(px),
            fmt_num(page_height_mm - py)
        );
    }
    out.push('Z');
}

fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    let s = format!("{v:.4}");
    if let Some(trimmed) = s.strip_suffix(".0000") {
        if trimmed == "-0" {
            return "0".to_string();
        }
        return trimmed.to_string();
    }
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
