//! Exporters converting a CAD [`Document`] to SVG and GeoJSON.

use crate::document::Document;
use crate::tessellate::{tessellate_document, TessellationOptions};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Options controlling standalone SVG export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SvgOptions {
    pub width: f64,
    pub height: f64,
    pub padding_fraction: f64,
    /// CSS color for background (`None` for transparent).
    pub background: Option<String>,
    /// Multiply stroke width (default `1.0`).
    pub stroke_width_scale: f64,
    /// Map pure white `[255,255,255]` strokes/fills to black when background is light.
    pub dark_strokes_on_light_bg: bool,
    pub include_text: bool,
    pub tessellation: TessellationOptions,
}

impl Default for SvgOptions {
    fn default() -> Self {
        Self {
            width: 1024.0,
            height: 768.0,
            padding_fraction: 0.05,
            background: Some("#111318".to_string()),
            stroke_width_scale: 1.0,
            dark_strokes_on_light_bg: false,
            include_text: true,
            tessellation: TessellationOptions::default(),
        }
    }
}

impl SvgOptions {
    /// Preset configured for printing on a white sheet with dark ink for ACI 7.
    pub fn light_background() -> Self {
        Self {
            background: Some("#ffffff".to_string()),
            dark_strokes_on_light_bg: true,
            ..Default::default()
        }
    }
}

/// Renders the drawing to a standalone XML/SVG 1.1 string.
pub fn to_svg(doc: &Document, opts: &SvgOptions) -> String {
    let scene = tessellate_document(doc, &opts.tessellation);

    let (min_x, min_y, max_x, max_y) = match scene.bounds {
        Some(b) => (b.min.x, b.min.y, b.max.x, b.max.y),
        None => (0.0, 0.0, 100.0, 100.0),
    };
    let span_x = (max_x - min_x).abs().max(1e-6);
    let span_y = (max_y - min_y).abs().max(1e-6);
    let span = span_x.max(span_y);
    let pad = span * opts.padding_fraction.max(0.0);

    // Note: CAD +Y points up, SVG +Y points down, so we negate Y coordinates in SVG space.
    let vb_x = min_x - pad;
    let vb_y = -(max_y + pad);
    let vb_w = span_x + 2.0 * pad;
    let vb_h = span_y + 2.0 * pad;
    let base_stroke = (vb_w.max(vb_h) * 0.0015).max(1e-6) * opts.stroke_width_scale;

    let mut svg = String::with_capacity(4096);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{:.6} {:.6} {:.6} {:.6}">"#,
        opts.width, opts.height, vb_x, vb_y, vb_w, vb_h
    );
    if let Some(bg) = &opts.background {
        let _ = writeln!(
            svg,
            r#"  <rect x="{:.6}" y="{:.6}" width="{:.6}" height="{:.6}" fill="{}"/>"#,
            vb_x,
            vb_y,
            vb_w,
            vb_h,
            escape_xml(bg)
        );
    }

    // Group elements by layer name for clean SVG layer organization
    let mut layer_bufs: BTreeMap<&str, String> = BTreeMap::new();
    let format_color = |c: [u8; 3]| -> String {
        if opts.dark_strokes_on_light_bg && c == [255, 255, 255] {
            "#000000".to_string()
        } else {
            format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
        }
    };

    for mesh in &scene.meshes {
        if mesh.indices.is_empty() {
            continue;
        }
        let buf = layer_bufs.entry(mesh.layer.as_str()).or_default();
        let mut d = String::new();
        for tri in &mesh.indices {
            let a = mesh.vertices[tri[0] as usize];
            let b = mesh.vertices[tri[1] as usize];
            let c = mesh.vertices[tri[2] as usize];
            let _ = write!(
                d,
                "M{:.6},{:.6}L{:.6},{:.6}L{:.6},{:.6}Z",
                a.x, -a.y, b.x, -b.y, c.x, -c.y
            );
        }
        let col = format_color(mesh.color);
        let _ = writeln!(
            buf,
            r#"    <path data-handle="{}" d="{}" fill="{}" fill-opacity="{:.3}" stroke="none"/>"#,
            mesh.handle, d, col, mesh.opacity
        );
    }

    for path in &scene.paths {
        if path.points.is_empty() {
            continue;
        }
        let buf = layer_bufs.entry(path.layer.as_str()).or_default();
        let mut d = String::new();
        for (idx, pt) in path.points.iter().enumerate() {
            if idx == 0 {
                let _ = write!(d, "M{:.6},{:.6}", pt.x, -pt.y);
            } else {
                let _ = write!(d, "L{:.6},{:.6}", pt.x, -pt.y);
            }
        }
        if path.closed {
            d.push('Z');
        }
        let col = format_color(path.color);
        let sw = (base_stroke * (path.lineweight_mm / 0.25).clamp(0.4, 4.0)).max(1e-7);
        let _ = writeln!(
            buf,
            r#"    <path data-handle="{}" d="{}" fill="none" stroke="{}" stroke-width="{:.6}" stroke-opacity="{:.3}" stroke-linecap="round" stroke-linejoin="round"/>"#,
            path.handle, d, col, sw, path.opacity
        );
    }

    for (pt, color, layer, handle) in &scene.points {
        let buf = layer_bufs.entry(layer.as_str()).or_default();
        let col = format_color(*color);
        let r = base_stroke * 1.5;
        let _ = writeln!(
            buf,
            r#"    <circle data-handle="{}" cx="{:.6}" cy="{:.6}" r="{:.6}" fill="{}"/>"#,
            handle, pt.x, -pt.y, r, col
        );
    }

    if opts.include_text {
        for txt in &scene.texts {
            let buf = layer_bufs.entry(txt.layer.as_str()).or_default();
            let col = format_color(txt.color);
            let deg = -txt.rotation.to_degrees();
            let fh = txt.height.max(base_stroke * 2.0);
            let _ = writeln!(
                buf,
                r#"    <text data-handle="{}" x="{:.6}" y="{:.6}" fill="{}" font-family="sans-serif" font-size="{:.6}" transform="rotate({:.3} {:.6} {:.6})">{}</text>"#,
                txt.handle,
                txt.position.x,
                -txt.position.y,
                col,
                fh,
                deg,
                txt.position.x,
                -txt.position.y,
                escape_xml(&txt.text)
            );
        }
    }

    for (layer_name, content) in layer_bufs {
        let _ = writeln!(svg, r#"  <g data-layer="{}">"#, escape_xml(layer_name));
        svg.push_str(&content);
        svg.push_str("  </g>\n");
    }

    svg.push_str("</svg>\n");
    svg
}

/// Exports model space (or paper space) geometry as an RFC 7946 GeoJSON `FeatureCollection`.
pub fn to_geojson(doc: &Document, opts: &TessellationOptions) -> String {
    let scene = tessellate_document(doc, opts);
    let mut features = Vec::new();

    for path in &scene.paths {
        if path.points.len() < 2 {
            continue;
        }
        let mut coords: Vec<[f64; 3]> = path.points.iter().map(|p| [p.x, p.y, p.z]).collect();
        let (geom_type, geom_coords) = if path.closed {
            if let Some(&first) = coords.first() {
                if coords.last() != Some(&first) {
                    coords.push(first);
                }
            }
            ("Polygon", serde_json::json!([coords]))
        } else {
            ("LineString", serde_json::json!(coords))
        };
        features.push(serde_json::json!({
            "type": "Feature",
            "geometry": {
                "type": geom_type,
                "coordinates": geom_coords,
            },
            "properties": {
                "handle": path.handle.to_hex(),
                "layer": path.layer,
                "color": format!("#{:02x}{:02x}{:02x}", path.color[0], path.color[1], path.color[2]),
                "lineweight_mm": path.lineweight_mm,
            }
        }));
    }

    for (pt, color, layer, handle) in &scene.points {
        features.push(serde_json::json!({
            "type": "Feature",
            "geometry": {
                "type": "Point",
                "coordinates": [pt.x, pt.y, pt.z],
            },
            "properties": {
                "handle": handle.to_hex(),
                "layer": layer,
                "color": format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2]),
            }
        }));
    }

    let fc = serde_json::json!({
        "type": "FeatureCollection",
        "features": features,
    });
    serde_json::to_string_pretty(&fc).unwrap_or_else(|_| "{\"type\":\"FeatureCollection\",\"features\":[]}".to_string())
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::LwVertex;
    use crate::version::CadVersion;

    #[test]
    fn svg_and_geojson_export_smoke() {
        let mut doc = Document::new(CadVersion::R2018);
        {
            let mut ms = doc.model_space_mut();
            ms.add_line((0.0, 0.0, 0.0), (100.0, 50.0, 0.0));
            ms.add_lwpolyline(
                [
                    LwVertex::new(10.0, 10.0),
                    LwVertex::new(50.0, 10.0),
                    LwVertex::new(50.0, 40.0),
                    LwVertex::new(10.0, 40.0),
                ],
                true,
            );
            ms.add_circle((25.0, 25.0, 0.0), 10.0);
        }

        let svg = to_svg(&doc, &SvgOptions::light_background());
        assert!(svg.contains("<svg "));
        assert!(svg.contains("</svg>"));
        assert!(svg.contains("data-layer=\"0\""));

        let gj = to_geojson(&doc, &TessellationOptions::default());
        let parsed: serde_json::Value = serde_json::from_str(&gj).unwrap();
        assert_eq!(parsed["type"], "FeatureCollection");
        assert_eq!(parsed["features"].as_array().unwrap().len(), 3);
    }
}
