//! Embedded single-stroke Simplex-style CAD vector font & MTEXT formatting engine.

use crust_core::entities::{MTextEntity, TextEntity};
use crust_core::math::{Point3, Vec3};

/// Stroked text geometry in 3D WCS (`Vec` of open/closed polyline runs).
#[derive(Debug, Clone, PartialEq)]
pub struct StrokedText {
    pub strokes: Vec<Vec<Point3>>,
    pub min: Point3,
    pub max: Point3,
}

#[derive(Debug, Clone)]
struct FormattedSpan {
    text: String,
    height_scale: f64,
    width_scale: f64,
    underline: bool,
    overline: bool,
}

#[derive(Debug, Clone)]
struct TextLine {
    spans: Vec<FormattedSpan>,
}

/// Converts AutoCAD `%%c`, `%%d`, `%%p` and unicode CAD symbols into drawable glyphs.
pub fn expand_control_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if i + 2 < chars.len() && chars[i] == '%' && chars[i + 1] == '%' {
            let code = chars[i + 2];
            match code {
                'c' | 'C' => {
                    out.push('Ø');
                    i += 3;
                    continue;
                }
                'd' | 'D' => {
                    out.push('°');
                    i += 3;
                    continue;
                }
                'p' | 'P' => {
                    out.push('±');
                    i += 3;
                    continue;
                }
                'u' | 'U' | 'o' | 'O' => {
                    i += 3;
                    continue;
                }
                _ => {}
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Parses MTEXT inline codes (`\P`, `\~`, `\H...;`, `\W...;`, `\Snum/den;`, `\O`, `\L`, `{...}`) into formatted lines.
fn parse_mtext_lines(raw: &str) -> Vec<TextLine> {
    let expanded = expand_control_codes(raw);
    let chars: Vec<char> = expanded.chars().collect();
    let mut lines = vec![TextLine { spans: Vec::new() }];

    #[derive(Clone, Copy)]
    struct StyleState {
        h: f64,
        w: f64,
        ul: bool,
        ol: bool,
    }
    let mut state = StyleState {
        h: 1.0,
        w: 1.0,
        ul: false,
        ol: false,
    };
    let mut stack = Vec::new();
    let mut buf = String::new();

    let flush = |lines: &mut Vec<TextLine>, buf: &mut String, st: StyleState| {
        if !buf.is_empty() {
            if let Some(last) = lines.last_mut() {
                last.spans.push(FormattedSpan {
                    text: std::mem::take(buf),
                    height_scale: st.h,
                    width_scale: st.w,
                    underline: st.ul,
                    overline: st.ol,
                });
            }
        }
    };

    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        match ch {
            '{' => {
                flush(&mut lines, &mut buf, state);
                stack.push(state);
                i += 1;
            }
            '}' => {
                flush(&mut lines, &mut buf, state);
                if let Some(prev) = stack.pop() {
                    state = prev;
                }
                i += 1;
            }
            '\n' => {
                flush(&mut lines, &mut buf, state);
                lines.push(TextLine { spans: Vec::new() });
                i += 1;
            }
            '\\' if i + 1 < chars.len() => {
                let next = chars[i + 1];
                match next {
                    'P' | 'p' => {
                        flush(&mut lines, &mut buf, state);
                        lines.push(TextLine { spans: Vec::new() });
                        i += 2;
                    }
                    '~' => {
                        buf.push(' ');
                        i += 2;
                    }
                    '\\' | '{' | '}' => {
                        buf.push(next);
                        i += 2;
                    }
                    'L' => {
                        flush(&mut lines, &mut buf, state);
                        state.ul = true;
                        i += 2;
                    }
                    'l' => {
                        flush(&mut lines, &mut buf, state);
                        state.ul = false;
                        i += 2;
                    }
                    'O' => {
                        flush(&mut lines, &mut buf, state);
                        state.ol = true;
                        i += 2;
                    }
                    'o' => {
                        flush(&mut lines, &mut buf, state);
                        state.ol = false;
                        i += 2;
                    }
                    'S' | 's' => {
                        i += 2;
                        let mut arg = String::new();
                        while i < chars.len() && chars[i] != ';' {
                            arg.push(chars[i]);
                            i += 1;
                        }
                        if i < chars.len() && chars[i] == ';' {
                            i += 1;
                        }
                        let clean = arg.replace(['^', '#'], "/");
                        buf.push_str(clean.trim());
                    }
                    'H' | 'h' | 'W' | 'w' => {
                        flush(&mut lines, &mut buf, state);
                        i += 2;
                        let mut arg = String::new();
                        while i < chars.len() && chars[i] != ';' {
                            arg.push(chars[i]);
                            i += 1;
                        }
                        if i < chars.len() && chars[i] == ';' {
                            i += 1;
                        }
                        let is_rel = arg.ends_with(['x', 'X']);
                        if let Ok(v) = arg.trim_end_matches(['x', 'X']).parse::<f64>() {
                            if v.is_finite() && v > 0.05 && v < 20.0 {
                                if next == 'H' || next == 'h' {
                                    state.h = if is_rel { state.h * v } else { 1.0 };
                                } else {
                                    state.w = if is_rel { state.w * v } else { v };
                                }
                            }
                        }
                    }
                    'A' | 'a' | 'C' | 'c' | 'F' | 'f' | 'Q' | 'q' | 'T' | 't' => {
                        i += 2;
                        while i < chars.len() && chars[i] != ';' {
                            i += 1;
                        }
                        if i < chars.len() && chars[i] == ';' {
                            i += 1;
                        }
                    }
                    _ => {
                        i += 2;
                    }
                }
            }
            _ => {
                buf.push(ch);
                i += 1;
            }
        }
    }
    flush(&mut lines, &mut buf, state);
    lines
}

/// Strokes a single-line [`TextEntity`] into OCS/WCS polylines.
pub fn stroke_text_entity(t: &TextEntity, ocs_basis_x: Vec3, ocs_basis_y: Vec3, ocs_basis_z: Vec3) -> StrokedText {
    let text = expand_control_codes(&t.value);
    if text.trim().is_empty() || t.height <= 0.0 {
        return empty_stroked(t.insertion_point);
    }

    let h = t.height;
    let wf = if t.width_factor > 1e-6 { t.width_factor } else { 1.0 };
    let adv_w = measure_string_advance(&text) * wf * h;

    let base_pt = match (t.h_align != 0 || t.v_align != 0, t.alignment_point) {
        (true, Some(ap)) => ap,
        _ => t.insertion_point,
    };

    let dx = match t.h_align {
        1 | 4 => -adv_w * 0.5,
        2 => -adv_w,
        _ => 0.0,
    };
    let dy = match t.v_align {
        2 => -h * 0.5,
        3 => -h,
        _ => 0.0,
    };
    let mut final_wf = wf;
    let mut final_rot = t.rotation;
    if matches!(t.h_align, 3 | 5) {
        if let Some(ap) = t.alignment_point {
            let v = ap - t.insertion_point;
            let dist = (v.x * v.x + v.y * v.y).sqrt();
            if dist > 1e-6 && adv_w > 1e-6 {
                final_wf = wf * (dist / adv_w);
                final_rot = v.y.atan2(v.x);
            }
        }
    }

    let (sr, cr) = final_rot.sin_cos();
    let shear = t.oblique_angle.tan();
    let ox = ocs_basis_x;
    let oy = ocs_basis_y;
    let oz = ocs_basis_z;

    let map_pt = |lx: f64, ly: f64| -> Point3 {
        let sx = dx + lx + ly * shear;
        let sy = dy + ly;
        let rx = base_pt.x + sx * cr - sy * sr;
        let ry = base_pt.y + sx * sr + sy * cr;
        let rz = base_pt.z;
        Point3::new(
            rx * ox.x + ry * oy.x + rz * oz.x,
            rx * ox.y + ry * oy.y + rz * oz.y,
            rx * ox.z + ry * oy.z + rz * oz.z,
        )
    };

    let mut strokes = Vec::new();
    stroke_line_chars(&text, h, final_wf, false, false, 0.0, 0.0, &map_pt, &mut strokes);
    finalize_stroked(strokes, base_pt)
}

/// Strokes a formatted multi-line [`MTextEntity`] into WCS polylines.
pub fn stroke_mtext_entity(m: &MTextEntity) -> StrokedText {
    if m.text_height <= 0.0 {
        return empty_stroked(m.insertion_point);
    }
    let raw_lines = parse_mtext_lines(&m.value);
    let h = m.text_height;
    let wrapped = wrap_mtext_lines(&raw_lines, h, m.rect_width);
    if wrapped.is_empty() {
        return empty_stroked(m.insertion_point);
    }

    let line_step = h * (5.0 / 3.0) * m.line_spacing_factor.max(0.5);
    let max_w = wrapped
        .iter()
        .map(|l| measure_text_line(l, h))
        .fold(0.0f64, f64::max)
        .max(m.rect_width.max(0.0));
    let total_h = h + ((wrapped.len().saturating_sub(1)) as f64) * line_step;

    let x_dir = if m.x_axis_dir.length_sq() > 1e-12 {
        m.x_axis_dir.normalized_or_z()
    } else {
        Vec3::X_AXIS
    };
    let z_dir = m.extrusion.normalized_or_z();
    let y_dir = z_dir.cross(x_dir).normalized_or_z();

    let box_x_off = match m.attachment_point {
        2 | 5 | 8 => -max_w * 0.5,
        3 | 6 | 9 => -max_w,
        _ => 0.0,
    };
    let box_top_y = match m.attachment_point {
        1..=3 => 0.0,
        4..=6 => total_h * 0.5,
        _ => total_h,
    };

    let mut strokes = Vec::new();
    for (li, line) in wrapped.iter().enumerate() {
        let lw = measure_text_line(line, h);
        let align_x = match m.attachment_point {
            2 | 5 | 8 => (max_w - lw) * 0.5,
            3 | 6 | 9 => max_w - lw,
            _ => 0.0,
        };
        let baseline_y = box_top_y - h - (li as f64) * line_step;
        let mut pen_x = box_x_off + align_x;

        let map_pt = |lx: f64, ly: f64| -> Point3 {
            Point3::new(
                m.insertion_point.x + lx * x_dir.x + ly * y_dir.x,
                m.insertion_point.y + lx * x_dir.y + ly * y_dir.y,
                m.insertion_point.z + lx * x_dir.z + ly * y_dir.z,
            )
        };

        for span in &line.spans {
            let sh = h * span.height_scale;
            let sw = span.width_scale;
            pen_x += stroke_line_chars(
                &span.text,
                sh,
                sw,
                span.underline,
                span.overline,
                pen_x,
                baseline_y,
                &map_pt,
                &mut strokes,
            );
        }
    }

    finalize_stroked(strokes, m.insertion_point)
}

fn wrap_mtext_lines(lines: &[TextLine], h: f64, rect_width: f64) -> Vec<TextLine> {
    if rect_width <= 1e-6 {
        return lines.to_vec();
    }
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let full_w = measure_text_line(line, h);
        if full_w <= rect_width || line.spans.is_empty() {
            out.push(line.clone());
            continue;
        }
        let mut cur = TextLine { spans: Vec::new() };
        let mut cur_w = 0.0;
        for span in &line.spans {
            let mut cur_buf = String::new();
            for word in span.text.split_inclusive(' ') {
                let ww = measure_string_advance(word) * span.width_scale * (h * span.height_scale);
                if cur_w + ww > rect_width && (!cur_buf.is_empty() || !cur.spans.is_empty()) {
                    if !cur_buf.is_empty() {
                        cur.spans.push(FormattedSpan {
                            text: std::mem::take(&mut cur_buf),
                            height_scale: span.height_scale,
                            width_scale: span.width_scale,
                            underline: span.underline,
                            overline: span.overline,
                        });
                    }
                    out.push(cur);
                    cur = TextLine { spans: Vec::new() };
                    cur_w = 0.0;
                }
                cur_buf.push_str(word);
                cur_w += ww;
            }
            if !cur_buf.is_empty() {
                cur.spans.push(FormattedSpan {
                    text: cur_buf,
                    height_scale: span.height_scale,
                    width_scale: span.width_scale,
                    underline: span.underline,
                    overline: span.overline,
                });
            }
        }
        if !cur.spans.is_empty() {
            out.push(cur);
        }
    }
    out
}

fn measure_text_line(line: &TextLine, base_h: f64) -> f64 {
    line.spans
        .iter()
        .map(|s| measure_string_advance(&s.text) * s.width_scale * (base_h * s.height_scale))
        .sum()
}

fn measure_string_advance(s: &str) -> f64 {
    let mut adv = 0.0;
    for ch in s.chars() {
        adv += glyph_def(ch).0;
    }
    adv
}

#[allow(clippy::too_many_arguments)]
fn stroke_line_chars<F: Fn(f64, f64) -> Point3>(
    text: &str,
    h: f64,
    wf: f64,
    underline: bool,
    overline: bool,
    start_x: f64,
    base_y: f64,
    map_pt: &F,
    out: &mut Vec<Vec<Point3>>,
) -> f64 {
    let mut x = 0.0;
    let scale_x = h * wf;
    for ch in text.chars() {
        let (adv, polylines) = glyph_def(ch);
        for poly in polylines {
            if poly.len() < 2 {
                continue;
            }
            let pts: Vec<Point3> = poly
                .iter()
                .map(|&(gx, gy)| map_pt(start_x + (x + gx) * scale_x, base_y + gy * h))
                .collect();
            out.push(pts);
        }
        x += adv;
    }
    let total_dx = x * scale_x;
    if underline && total_dx > 1e-6 {
        out.push(vec![
            map_pt(start_x, base_y - 0.15 * h),
            map_pt(start_x + total_dx, base_y - 0.15 * h),
        ]);
    }
    if overline && total_dx > 1e-6 {
        out.push(vec![
            map_pt(start_x, base_y + 1.15 * h),
            map_pt(start_x + total_dx, base_y + 1.15 * h),
        ]);
    }
    total_dx
}

fn empty_stroked(p: Point3) -> StrokedText {
    StrokedText {
        strokes: Vec::new(),
        min: p,
        max: p,
    }
}

fn finalize_stroked(strokes: Vec<Vec<Point3>>, anchor: Point3) -> StrokedText {
    if strokes.is_empty() {
        return empty_stroked(anchor);
    }
    let mut min = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut max = Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for s in &strokes {
        for &p in s {
            min = Point3::new(min.x.min(p.x), min.y.min(p.y), min.z.min(p.z));
            max = Point3::new(max.x.max(p.x), max.y.max(p.y), max.z.max(p.z));
        }
    }
    StrokedText { strokes, min, max }
}

type Poly<'a> = &'a [(f64, f64)];
type Glyph = (f64, &'static [Poly<'static>]);

/// Normalized Simplex single-stroke vector glyph definitions (`advance_width`, `polylines` on `1.0` cap height).
fn glyph_def(ch: char) -> Glyph {
    match ch {
        ' ' => (0.55, &[]),
        '\t' => (1.6, &[]),
        '!' => (0.35, &[&[(0.18, 0.3), (0.18, 1.0)], &[(0.18, 0.0), (0.18, 0.08)]]),
        '"' => (0.45, &[&[(0.14, 0.72), (0.14, 1.0)], &[(0.30, 0.72), (0.30, 1.0)]]),
        '#' => (
            0.75,
            &[
                &[(0.22, 0.0), (0.32, 1.0)],
                &[(0.48, 0.0), (0.58, 1.0)],
                &[(0.06, 0.34), (0.70, 0.34)],
                &[(0.08, 0.66), (0.72, 0.66)],
            ],
        ),
        '$' => (
            0.70,
            &[
                &[(0.60, 0.85), (0.48, 0.96), (0.20, 0.96), (0.08, 0.80), (0.08, 0.62), (0.20, 0.52), (0.50, 0.48), (0.62, 0.36), (0.62, 0.16), (0.50, 0.04), (0.20, 0.04), (0.08, 0.16)],
                &[(0.35, -0.08), (0.35, 1.08)],
            ],
        ),
        '%' => (
            0.85,
            &[
                &[(0.15, 0.0), (0.70, 1.0)],
                &[(0.14, 0.80), (0.22, 0.92), (0.32, 0.80), (0.22, 0.68), (0.14, 0.80)],
                &[(0.52, 0.20), (0.60, 0.32), (0.70, 0.20), (0.60, 0.08), (0.52, 0.20)],
            ],
        ),
        '&' => (
            0.75,
            &[&[(0.66, 0.0), (0.12, 0.66), (0.12, 0.88), (0.26, 1.0), (0.44, 0.88), (0.44, 0.72), (0.08, 0.34), (0.08, 0.12), (0.24, 0.0), (0.46, 0.0), (0.66, 0.34)]],
        ),
        '\'' => (0.28, &[&[(0.14, 0.72), (0.14, 1.0)]]),
        '(' => (0.42, &[&[(0.34, -0.15), (0.18, 0.15), (0.14, 0.50), (0.18, 0.85), (0.34, 1.15)]]),
        ')' => (0.42, &[&[(0.08, -0.15), (0.24, 0.15), (0.28, 0.50), (0.24, 0.85), (0.08, 1.15)]]),
        '*' => (0.60, &[&[(0.30, 0.25), (0.30, 0.85)], &[(0.05, 0.40), (0.55, 0.70)], &[(0.55, 0.40), (0.05, 0.70)]]),
        '+' => (0.70, &[&[(0.35, 0.20), (0.35, 0.80)], &[(0.06, 0.50), (0.64, 0.50)]]),
        ',' => (0.32, &[&[(0.18, 0.10), (0.10, -0.14)]]),
        '-' => (0.60, &[&[(0.06, 0.50), (0.54, 0.50)]]),
        '.' => (0.30, &[&[(0.14, 0.0), (0.18, 0.06)]]),
        '/' => (0.60, &[&[(0.06, -0.10), (0.54, 1.10)]]),
        '0' => (
            0.70,
            &[
                &[(0.20, 0.0), (0.50, 0.0), (0.62, 0.18), (0.62, 0.82), (0.50, 1.0), (0.20, 1.0), (0.08, 0.82), (0.08, 0.18), (0.20, 0.0)],
                &[(0.10, 0.14), (0.60, 0.86)],
            ],
        ),
        '1' => (0.55, &[&[(0.16, 0.80), (0.34, 1.0), (0.34, 0.0)], &[(0.14, 0.0), (0.52, 0.0)]]),
        '2' => (0.70, &[&[(0.08, 0.76), (0.20, 1.0), (0.48, 1.0), (0.62, 0.82), (0.62, 0.62), (0.08, 0.0), (0.62, 0.0)]]),
        '3' => (0.70, &[&[(0.08, 0.84), (0.20, 1.0), (0.48, 1.0), (0.62, 0.82), (0.62, 0.64), (0.48, 0.52), (0.28, 0.52), (0.48, 0.52), (0.62, 0.38), (0.62, 0.18), (0.48, 0.0), (0.20, 0.0), (0.08, 0.16)]]),
        '4' => (0.70, &[&[(0.48, 0.0), (0.48, 1.0), (0.06, 0.34), (0.64, 0.34)]]),
        '5' => (0.70, &[&[(0.60, 1.0), (0.12, 1.0), (0.10, 0.58), (0.48, 0.58), (0.62, 0.42), (0.62, 0.16), (0.48, 0.0), (0.20, 0.0), (0.08, 0.14)]]),
        '6' => (0.70, &[&[(0.58, 0.86), (0.46, 1.0), (0.20, 1.0), (0.08, 0.80), (0.08, 0.18), (0.20, 0.0), (0.48, 0.0), (0.62, 0.16), (0.62, 0.38), (0.48, 0.52), (0.08, 0.52)]]),
        '7' => (0.70, &[&[(0.08, 1.0), (0.62, 1.0), (0.26, 0.0)]]),
        '8' => (0.70, &[&[(0.20, 0.52), (0.08, 0.66), (0.08, 0.84), (0.20, 1.0), (0.48, 1.0), (0.62, 0.84), (0.62, 0.66), (0.48, 0.52), (0.20, 0.52), (0.08, 0.36), (0.08, 0.16), (0.20, 0.0), (0.48, 0.0), (0.62, 0.16), (0.62, 0.36), (0.48, 0.52)]]),
        '9' => (0.70, &[&[(0.10, 0.14), (0.22, 0.0), (0.48, 0.0), (0.62, 0.20), (0.62, 0.82), (0.48, 1.0), (0.20, 1.0), (0.08, 0.84), (0.08, 0.62), (0.20, 0.48), (0.62, 0.48)]]),
        ':' => (0.32, &[&[(0.14, 0.0), (0.18, 0.06)], &[(0.14, 0.54), (0.18, 0.60)]]),
        ';' => (0.32, &[&[(0.18, 0.10), (0.10, -0.14)], &[(0.14, 0.54), (0.18, 0.60)]]),
        '<' => (0.65, &[&[(0.58, 0.20), (0.10, 0.50), (0.58, 0.80)]]),
        '=' => (0.68, &[&[(0.08, 0.36), (0.60, 0.36)], &[(0.08, 0.64), (0.60, 0.64)]]),
        '>' => (0.65, &[&[(0.08, 0.20), (0.56, 0.50), (0.08, 0.80)]]),
        '?' => (0.66, &[&[(0.10, 0.78), (0.22, 1.0), (0.46, 1.0), (0.58, 0.82), (0.58, 0.64), (0.34, 0.46), (0.34, 0.28)], &[(0.34, 0.0), (0.34, 0.08)]]),
        '@' => (0.90, &[&[(0.72, 0.12), (0.56, 0.0), (0.26, 0.0), (0.10, 0.18), (0.10, 0.82), (0.26, 1.0), (0.62, 1.0), (0.78, 0.82), (0.78, 0.32), (0.62, 0.26), (0.54, 0.34), (0.54, 0.66), (0.34, 0.66), (0.26, 0.56), (0.26, 0.36), (0.34, 0.26), (0.54, 0.26)]]),
        'A' => (0.74, &[&[(0.04, 0.0), (0.37, 1.0), (0.70, 0.0)], &[(0.16, 0.34), (0.58, 0.34)]]),
        'B' => (0.72, &[&[(0.08, 0.0), (0.08, 1.0), (0.48, 1.0), (0.60, 0.88), (0.60, 0.64), (0.48, 0.52), (0.08, 0.52)], &[(0.48, 0.52), (0.62, 0.40), (0.62, 0.14), (0.48, 0.0), (0.08, 0.0)]]),
        'C' => (0.72, &[&[(0.64, 0.82), (0.50, 1.0), (0.22, 1.0), (0.08, 0.82), (0.08, 0.18), (0.22, 0.0), (0.50, 0.0), (0.64, 0.18)]]),
        'D' => (0.74, &[&[(0.08, 0.0), (0.08, 1.0), (0.44, 1.0), (0.64, 0.80), (0.64, 0.20), (0.44, 0.0), (0.08, 0.0)]]),
        'E' => (0.68, &[&[(0.60, 1.0), (0.08, 1.0), (0.08, 0.0), (0.60, 0.0)], &[(0.08, 0.52), (0.46, 0.52)]]),
        'F' => (0.66, &[&[(0.08, 0.0), (0.08, 1.0), (0.58, 1.0)], &[(0.08, 0.52), (0.44, 0.52)]]),
        'G' => (0.74, &[&[(0.64, 0.82), (0.50, 1.0), (0.22, 1.0), (0.08, 0.82), (0.08, 0.18), (0.22, 0.0), (0.50, 0.0), (0.64, 0.18), (0.64, 0.48), (0.40, 0.48)]]),
        'H' => (0.74, &[&[(0.08, 0.0), (0.08, 1.0)], &[(0.64, 0.0), (0.64, 1.0)], &[(0.08, 0.52), (0.64, 0.52)]]),
        'I' => (0.40, &[&[(0.20, 0.0), (0.20, 1.0)], &[(0.08, 1.0), (0.32, 1.0)], &[(0.08, 0.0), (0.32, 0.0)]]),
        'J' => (0.60, &[&[(0.50, 1.0), (0.50, 0.20), (0.36, 0.0), (0.18, 0.0), (0.06, 0.18)]]),
        'K' => (0.72, &[&[(0.08, 0.0), (0.08, 1.0)], &[(0.62, 1.0), (0.08, 0.42)], &[(0.26, 0.60), (0.64, 0.0)]]),
        'L' => (0.64, &[&[(0.08, 1.0), (0.08, 0.0), (0.58, 0.0)]]),
        'M' => (0.86, &[&[(0.08, 0.0), (0.08, 1.0), (0.43, 0.24), (0.78, 1.0), (0.78, 0.0)]]),
        'N' => (0.74, &[&[(0.08, 0.0), (0.08, 1.0), (0.64, 0.0), (0.64, 1.0)]]),
        'O' => (0.76, &[&[(0.24, 0.0), (0.52, 0.0), (0.68, 0.20), (0.68, 0.80), (0.52, 1.0), (0.24, 1.0), (0.08, 0.80), (0.08, 0.20), (0.24, 0.0)]]),
        'P' => (0.70, &[&[(0.08, 0.0), (0.08, 1.0), (0.48, 1.0), (0.62, 0.84), (0.62, 0.62), (0.48, 0.48), (0.08, 0.48)]]),
        'Q' => (0.76, &[&[(0.24, 0.0), (0.52, 0.0), (0.68, 0.20), (0.68, 0.80), (0.52, 1.0), (0.24, 1.0), (0.08, 0.80), (0.08, 0.20), (0.24, 0.0)], &[(0.44, 0.24), (0.72, -0.10)]]),
        'R' => (0.72, &[&[(0.08, 0.0), (0.08, 1.0), (0.48, 1.0), (0.62, 0.84), (0.62, 0.64), (0.48, 0.50), (0.08, 0.50)], &[(0.40, 0.50), (0.64, 0.0)]]),
        'S' => (0.70, &[&[(0.62, 0.86), (0.48, 1.0), (0.20, 1.0), (0.08, 0.84), (0.08, 0.64), (0.20, 0.54), (0.48, 0.48), (0.62, 0.34), (0.62, 0.16), (0.48, 0.0), (0.20, 0.0), (0.08, 0.16)]]),
        'T' => (0.68, &[&[(0.04, 1.0), (0.64, 1.0)], &[(0.34, 1.0), (0.34, 0.0)]]),
        'U' => (0.74, &[&[(0.08, 1.0), (0.08, 0.20), (0.22, 0.0), (0.50, 0.0), (0.64, 0.20), (0.64, 1.0)]]),
        'V' => (0.72, &[&[(0.04, 1.0), (0.36, 0.0), (0.68, 1.0)]]),
        'W' => (0.94, &[&[(0.06, 1.0), (0.24, 0.0), (0.47, 0.68), (0.70, 0.0), (0.88, 1.0)]]),
        'X' => (0.72, &[&[(0.06, 0.0), (0.64, 1.0)], &[(0.06, 1.0), (0.64, 0.0)]]),
        'Y' => (0.70, &[&[(0.06, 1.0), (0.35, 0.48), (0.64, 1.0)], &[(0.35, 0.48), (0.35, 0.0)]]),
        'Z' => (0.70, &[&[(0.06, 1.0), (0.62, 1.0), (0.06, 0.0), (0.62, 0.0)]]),
        '[' => (0.42, &[&[(0.32, -0.15), (0.14, -0.15), (0.14, 1.15), (0.32, 1.15)]]),
        '\\' => (0.60, &[&[(0.06, 1.10), (0.54, -0.10)]]),
        ']' => (0.42, &[&[(0.10, -0.15), (0.28, -0.15), (0.28, 1.15), (0.10, 1.15)]]),
        '^' => (0.56, &[&[(0.10, 0.72), (0.28, 1.02), (0.46, 0.72)]]),
        '_' => (0.65, &[&[(0.04, -0.12), (0.60, -0.12)]]),
        '`' => (0.36, &[&[(0.10, 1.02), (0.24, 0.78)]]),
        'a' => (0.62, &[&[(0.10, 0.56), (0.24, 0.66), (0.44, 0.66), (0.54, 0.54), (0.54, 0.0)], &[(0.54, 0.36), (0.20, 0.36), (0.08, 0.24), (0.08, 0.10), (0.20, 0.0), (0.42, 0.0), (0.54, 0.14)]]),
        'b' => (0.64, &[&[(0.08, 0.0), (0.08, 1.0)], &[(0.08, 0.52), (0.22, 0.66), (0.44, 0.66), (0.56, 0.50), (0.56, 0.16), (0.44, 0.0), (0.22, 0.0), (0.08, 0.16)]]),
        'c' => (0.60, &[&[(0.54, 0.54), (0.42, 0.66), (0.20, 0.66), (0.08, 0.50), (0.08, 0.16), (0.20, 0.0), (0.42, 0.0), (0.54, 0.14)]]),
        'd' => (0.64, &[&[(0.56, 0.0), (0.56, 1.0)], &[(0.56, 0.52), (0.42, 0.66), (0.20, 0.66), (0.08, 0.50), (0.08, 0.16), (0.20, 0.0), (0.42, 0.0), (0.56, 0.16)]]),
        'e' => (0.62, &[&[(0.08, 0.34), (0.56, 0.34), (0.56, 0.52), (0.42, 0.66), (0.22, 0.66), (0.08, 0.50), (0.08, 0.16), (0.22, 0.0), (0.46, 0.0), (0.54, 0.12)]]),
        'f' => (0.48, &[&[(0.22, 0.0), (0.22, 0.88), (0.34, 1.0), (0.44, 0.94)], &[(0.08, 0.64), (0.38, 0.64)]]),
        'g' => (0.64, &[&[(0.56, 0.66), (0.56, -0.18), (0.42, -0.32), (0.18, -0.32), (0.08, -0.20)], &[(0.56, 0.52), (0.42, 0.66), (0.20, 0.66), (0.08, 0.50), (0.08, 0.16), (0.20, 0.0), (0.42, 0.0), (0.56, 0.16)]]),
        'h' => (0.64, &[&[(0.08, 0.0), (0.08, 1.0)], &[(0.08, 0.48), (0.24, 0.66), (0.44, 0.66), (0.56, 0.52), (0.56, 0.0)]]),
        'i' => (0.30, &[&[(0.15, 0.0), (0.15, 0.66)], &[(0.15, 0.84), (0.15, 0.92)]]),
        'j' => (0.38, &[&[(0.26, 0.66), (0.26, -0.18), (0.16, -0.30), (0.06, -0.22)], &[(0.26, 0.84), (0.26, 0.92)]]),
        'k' => (0.60, &[&[(0.08, 0.0), (0.08, 1.0)], &[(0.52, 0.66), (0.08, 0.24)], &[(0.24, 0.38), (0.54, 0.0)]]),
        'l' => (0.32, &[&[(0.16, 0.0), (0.16, 1.0)]]),
        'm' => (0.90, &[&[(0.08, 0.0), (0.08, 0.66)], &[(0.08, 0.50), (0.22, 0.66), (0.36, 0.66), (0.46, 0.50), (0.46, 0.0)], &[(0.46, 0.50), (0.60, 0.66), (0.72, 0.66), (0.82, 0.50), (0.82, 0.0)]]),
        'n' => (0.64, &[&[(0.08, 0.0), (0.08, 0.66)], &[(0.08, 0.48), (0.24, 0.66), (0.44, 0.66), (0.56, 0.52), (0.56, 0.0)]]),
        'o' => (0.64, &[&[(0.22, 0.0), (0.42, 0.0), (0.56, 0.16), (0.56, 0.50), (0.42, 0.66), (0.22, 0.66), (0.08, 0.50), (0.08, 0.16), (0.22, 0.0)]]),
        'p' => (0.64, &[&[(0.08, -0.32), (0.08, 0.66)], &[(0.08, 0.52), (0.22, 0.66), (0.44, 0.66), (0.56, 0.50), (0.56, 0.16), (0.44, 0.0), (0.22, 0.0), (0.08, 0.16)]]),
        'q' => (0.64, &[&[(0.56, -0.32), (0.56, 0.66)], &[(0.56, 0.52), (0.42, 0.66), (0.20, 0.66), (0.08, 0.50), (0.08, 0.16), (0.20, 0.0), (0.42, 0.0), (0.56, 0.16)]]),
        'r' => (0.48, &[&[(0.08, 0.0), (0.08, 0.66)], &[(0.08, 0.46), (0.24, 0.66), (0.38, 0.66), (0.44, 0.56)]]),
        's' => (0.56, &[&[(0.48, 0.56), (0.36, 0.66), (0.18, 0.66), (0.08, 0.54), (0.08, 0.42), (0.18, 0.34), (0.38, 0.30), (0.50, 0.20), (0.50, 0.10), (0.38, 0.0), (0.18, 0.0), (0.06, 0.10)]]),
        't' => (0.46, &[&[(0.20, 1.0), (0.20, 0.12), (0.30, 0.0), (0.42, 0.04)], &[(0.06, 0.66), (0.36, 0.66)]]),
        'u' => (0.64, &[&[(0.08, 0.66), (0.08, 0.16), (0.22, 0.0), (0.42, 0.0), (0.56, 0.16)], &[(0.56, 0.66), (0.56, 0.0)]]),
        'v' => (0.60, &[&[(0.06, 0.66), (0.30, 0.0), (0.54, 0.66)]]),
        'w' => (0.82, &[&[(0.06, 0.66), (0.22, 0.0), (0.41, 0.46), (0.60, 0.0), (0.76, 0.66)]]),
        'x' => (0.58, &[&[(0.06, 0.0), (0.52, 0.66)], &[(0.06, 0.66), (0.52, 0.0)]]),
        'y' => (0.60, &[&[(0.06, 0.66), (0.30, 0.0)], &[(0.54, 0.66), (0.20, -0.32), (0.08, -0.32)]]),
        'z' => (0.58, &[&[(0.08, 0.66), (0.50, 0.66), (0.08, 0.0), (0.50, 0.0)]]),
        '{' => (0.46, &[&[(0.38, -0.15), (0.24, -0.10), (0.24, 0.40), (0.12, 0.50), (0.24, 0.60), (0.24, 1.10), (0.38, 1.15)]]),
        '|' => (0.32, &[&[(0.16, -0.15), (0.16, 1.15)]]),
        '}' => (0.46, &[&[(0.08, -0.15), (0.22, -0.10), (0.22, 0.40), (0.34, 0.50), (0.22, 0.60), (0.22, 1.10), (0.08, 1.15)]]),
        '~' => (0.68, &[&[(0.06, 0.46), (0.20, 0.60), (0.46, 0.42), (0.60, 0.56)]]),
        // AutoCAD special symbols
        '°' => (0.44, &[&[(0.14, 0.80), (0.22, 0.94), (0.32, 0.80), (0.22, 0.66), (0.14, 0.80)]]),
        'Ø' | 'ø' => (
            0.76,
            &[
                &[(0.24, 0.0), (0.52, 0.0), (0.68, 0.20), (0.68, 0.80), (0.52, 1.0), (0.24, 1.0), (0.08, 0.80), (0.08, 0.20), (0.24, 0.0)],
                &[(0.08, 0.0), (0.68, 1.0)],
            ],
        ),
        '±' => (
            0.70,
            &[
                &[(0.35, 0.34), (0.35, 0.94)],
                &[(0.06, 0.64), (0.64, 0.64)],
                &[(0.06, 0.10), (0.64, 0.10)],
            ],
        ),
        _ => (0.62, &[&[(0.08, 0.0), (0.08, 0.85), (0.52, 0.85), (0.52, 0.0), (0.08, 0.0)]]),
    }
}
