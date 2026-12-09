use std::collections::HashMap;
use std::fmt::Write as _;

use crate::ctb::{EndCapStyle, JoinStyle};
use crate::error::PlotResult;
use crate::scene::{ClipRegion, DrawCommand, PlotPage};

/// HP-GL/2 metric scale: 40 plotter units per millimeter (0.025 mm per unit).
const PLOTTER_UNITS_PER_MM: f64 = 40.0;
const MAX_STATIC_PENS: usize = 254;
const DYNAMIC_PEN: usize = 255;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PenKey {
    color: [u8; 3],
    width_hundredths_mm: u16,
}

impl PenKey {
    fn from_stroke(color: [u8; 3], width_mm: f64) -> Self {
        let w = (width_mm.max(0.05) * 100.0).round().clamp(5.0, 65000.0) as u16;
        Self {
            color,
            width_hundredths_mm: w,
        }
    }
}

/// Render one or more [`PlotPage`]s to an HP-GL/2 vector plotter stream.
pub fn render_hpgl2(pages: &[PlotPage]) -> PlotResult<Vec<u8>> {
    let mut out = String::with_capacity(4096);
    out.push_str("IN;\nNP256;\n");

    let mut pen_map: HashMap<PenKey, usize> = HashMap::new();
    let mut next_pen = 1usize;

    for page in pages {
        for cmd in &page.commands {
            let key = match cmd {
                DrawCommand::Polyline { stroke, .. } => {
                    Some(PenKey::from_stroke(stroke.color, stroke.width_mm))
                }
                DrawCommand::FillPolygon { color, .. } => Some(PenKey::from_stroke(*color, 0.25)),
                DrawCommand::PushClip(_) | DrawCommand::PopClip => None,
            };
            if let Some(k) = key {
                if !pen_map.contains_key(&k) && next_pen <= MAX_STATIC_PENS {
                    let pen_id = next_pen;
                    next_pen += 1;
                    pen_map.insert(k, pen_id);
                    let _ = writeln!(
                        out,
                        "PC{pen_id},{},{},{};PW{:.2},{pen_id};",
                        k.color[0],
                        k.color[1],
                        k.color[2],
                        f64::from(k.width_hundredths_mm) / 100.0,
                    );
                }
            }
        }
    }

    for page in pages {
        let page_w_pu = mm_to_pu(page.width_mm).max(1);
        let page_h_pu = mm_to_pu(page.height_mm).max(1);
        let _ = writeln!(out, "PS{page_w_pu},{page_h_pu};IP0,0,{page_w_pu},{page_h_pu};");

        let mut clip_stack: Vec<(i64, i64, i64, i64)> = vec![(0, 0, page_w_pu, page_h_pu)];
        let mut active_pen: Option<usize> = None;
        let mut active_la: Option<(u8, u8)> = None;

        for cmd in &page.commands {
            match cmd {
                DrawCommand::PushClip(region) => {
                    let next_rect = match region {
                        ClipRegion::Rect {
                            min_x_mm,
                            min_y_mm,
                            max_x_mm,
                            max_y_mm,
                        } => (
                            mm_to_pu(min_x_mm.min(*max_x_mm)),
                            mm_to_pu(min_y_mm.min(*max_y_mm)),
                            mm_to_pu(min_x_mm.max(*max_x_mm)),
                            mm_to_pu(min_y_mm.max(*max_y_mm)),
                        ),
                        ClipRegion::Polygon { ring_mm } => polygon_bounds_pu(ring_mm),
                    };
                    let parent = clip_stack.last().copied().unwrap_or((0, 0, page_w_pu, page_h_pu));
                    let intersected = (
                        parent.0.max(next_rect.0),
                        parent.1.max(next_rect.1),
                        parent.2.min(next_rect.2),
                        parent.3.min(next_rect.3),
                    );
                    clip_stack.push(intersected);
                    emit_iw(&mut out, intersected);
                }
                DrawCommand::PopClip => {
                    if clip_stack.len() > 1 {
                        clip_stack.pop();
                    }
                    if let Some(&top) = clip_stack.last() {
                        emit_iw(&mut out, top);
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
                    let key = PenKey::from_stroke(stroke.color, stroke.width_mm);
                    select_pen(&mut out, &pen_map, key, &mut active_pen);

                    let cap = match stroke.end_cap {
                        EndCapStyle::Butt => 1u8,
                        EndCapStyle::Square | EndCapStyle::Diamond => 2u8,
                        EndCapStyle::Round | EndCapStyle::UseObject => 4u8,
                    };
                    let join = match stroke.join_style {
                        JoinStyle::Miter => 1u8,
                        JoinStyle::Bevel => 5u8,
                        JoinStyle::Round | JoinStyle::Diamond | JoinStyle::UseObject => 4u8,
                    };
                    if active_la != Some((cap, join)) {
                        let _ = writeln!(out, "LA1,{cap},2,{join};");
                        active_la = Some((cap, join));
                    }

                    let x0 = mm_to_pu(points_mm[0].0);
                    let y0 = mm_to_pu(points_mm[0].1);
                    let _ = write!(out, "PA{x0},{y0};PD");
                    let mut first_pd = true;
                    for &(px, py) in &points_mm[1..] {
                        if !first_pd {
                            out.push(',');
                        }
                        first_pd = false;
                        let _ = write!(out, "{},{}", mm_to_pu(px), mm_to_pu(py));
                    }
                    if *closed && points_mm.len() > 2 {
                        if !first_pd {
                            out.push(',');
                        }
                        let _ = write!(out, "{x0},{y0}");
                    } else if first_pd {
                        let _ = write!(out, "{x0},{y0}");
                    }
                    out.push_str(";PU;\n");
                }
                DrawCommand::FillPolygon {
                    rings_mm,
                    color,
                    even_odd,
                    ..
                } => {
                    let valid_rings: Vec<&Vec<(f64, f64)>> =
                        rings_mm.iter().filter(|r| r.len() >= 3).collect();
                    if valid_rings.is_empty() {
                        continue;
                    }
                    let key = PenKey::from_stroke(*color, 0.25);
                    select_pen(&mut out, &pen_map, key, &mut active_pen);

                    out.push_str("PM0;");
                    for (idx, ring) in valid_rings.iter().enumerate() {
                        let x0 = mm_to_pu(ring[0].0);
                        let y0 = mm_to_pu(ring[0].1);
                        let _ = write!(out, "PU{x0},{y0};PD");
                        for (pt_idx, &(px, py)) in ring[1..].iter().enumerate() {
                            if pt_idx > 0 {
                                out.push(',');
                            }
                            let _ = write!(out, "{},{}", mm_to_pu(px), mm_to_pu(py));
                        }
                        let _ = write!(out, ",{x0},{y0};");
                        if idx + 1 < valid_rings.len() {
                            out.push_str("PM1;");
                        }
                    }
                    let fill_mode = if *even_odd { 0 } else { 1 };
                    let _ = writeln!(out, "PM2;FP{fill_mode};PU;");
                }
            }
        }

        out.push_str("SP0;PG;\n");
    }

    Ok(out.into_bytes())
}

#[inline]
fn mm_to_pu(mm: f64) -> i64 {
    if !mm.is_finite() {
        return 0;
    }
    (mm * PLOTTER_UNITS_PER_MM)
        .round()
        .clamp(-100_000_000.0, 100_000_000.0) as i64
}

fn polygon_bounds_pu(ring_mm: &[(f64, f64)]) -> (i64, i64, i64, i64) {
    if ring_mm.is_empty() {
        return (0, 0, 0, 0);
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(x, y) in ring_mm {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    (
        mm_to_pu(min_x),
        mm_to_pu(min_y),
        mm_to_pu(max_x),
        mm_to_pu(max_y),
    )
}

fn emit_iw(out: &mut String, rect: (i64, i64, i64, i64)) {
    let x0 = rect.0;
    let y0 = rect.1;
    let x1 = rect.2.max(x0);
    let y1 = rect.3.max(y0);
    let _ = writeln!(out, "IW{x0},{y0},{x1},{y1};");
}

fn select_pen(
    out: &mut String,
    pen_map: &HashMap<PenKey, usize>,
    key: PenKey,
    active_pen: &mut Option<usize>,
) {
    if let Some(&pen_id) = pen_map.get(&key) {
        if *active_pen != Some(pen_id) {
            let _ = write!(out, "SP{pen_id};");
            *active_pen = Some(pen_id);
        }
    } else {
        let _ = write!(
            out,
            "PC{DYNAMIC_PEN},{},{},{};PW{:.2},{DYNAMIC_PEN};SP{DYNAMIC_PEN};",
            key.color[0],
            key.color[1],
            key.color[2],
            f64::from(key.width_hundredths_mm) / 100.0,
        );
        *active_pen = Some(DYNAMIC_PEN);
    }
}
