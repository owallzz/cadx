//! Geometry conversion, linetype dash expansion, non-solid hatch generation,
//! wipeout masking, raster images, tables, dimensions, and compound entities.

use crate::font::{stroke_mtext_entity, stroke_text_entity};
use crust_core::entities::{
    AttributeCommon, DimensionEntity, DimensionKind, Entity, EntityKind, HatchEntity, InsertEntity,
    Polyline3DEntity, RasterImageEntity, TableEntity, TextEntity,
};
use crust_core::handle::Handle;
use crust_core::math::{Mat4, Ocs, Point2, Point3, Vec3};
use crust_core::style::Color;
use crust_core::tessellate::{
    tessellate_arc_points, tessellate_circle_points, tessellate_ellipse_points,
    tessellate_hatch_loop, tessellate_lwpolyline, tessellate_polyline2d, tessellate_spline,
};
use crust_core::Document;
use std::collections::HashSet;

const MAX_ENTITY_DEPTH: usize = 32;
const MAX_HATCH_LINES: usize = 2000;
const MAX_DASH_SUBSEGS: usize = 10_000;

/// Unprojected world-space drawing primitive produced for plotting.
#[derive(Debug, Clone)]
pub enum WorldPrimitive {
    Polyline {
        points: Vec<Point3>,
        closed: bool,
        color: [u8; 3],
        raw_color: Option<Color>,
        opacity: f64,
        lineweight_mm: f64,
        plot_style_name: Option<String>,
    },
    FillPolygon {
        rings: Vec<Vec<Point3>>,
        color: [u8; 3],
        raw_color: Option<Color>,
        opacity: f64,
        plot_style_name: Option<String>,
        even_odd: bool,
    },
    WipeoutPolygon {
        ring: Vec<Point3>,
        draw_border: bool,
        border_color: [u8; 3],
        border_lw_mm: f64,
    },
    PointMarker {
        position: Point3,
        color: [u8; 3],
        raw_color: Option<Color>,
        opacity: f64,
        lineweight_mm: f64,
        plot_style_name: Option<String>,
    },
}

impl WorldPrimitive {
    /// Expands an axis-aligned 3D bounding box using finite primitive coordinates.
    pub fn accumulate_bounds(&self, min: &mut Point3, max: &mut Point3, any: &mut bool) {
        let mut push = |p: Point3| {
            if p.x.is_finite()
                && p.y.is_finite()
                && p.z.is_finite()
                && p.x.abs() < 1e12
                && p.y.abs() < 1e12
                && p.z.abs() < 1e12
            {
                if *any {
                    *min = Point3::new(min.x.min(p.x), min.y.min(p.y), min.z.min(p.z));
                    *max = Point3::new(max.x.max(p.x), max.y.max(p.y), max.z.max(p.z));
                } else {
                    *min = p;
                    *max = p;
                    *any = true;
                }
            }
        };
        match self {
            Self::Polyline { points, .. } => {
                for &p in points {
                    push(p);
                }
            }
            Self::FillPolygon { rings, .. } => {
                for r in rings {
                    for &p in r {
                        push(p);
                    }
                }
            }
            Self::WipeoutPolygon { ring, .. } => {
                for &p in ring {
                    push(p);
                }
            }
            Self::PointMarker { position, .. } => {
                push(*position);
            }
        }
    }
}

/// Checks whether an entity's layer is visible, thawed, plottable, and not viewport-frozen.
pub fn is_entity_plottable(
    doc: &Document,
    entity: &Entity,
    vp_frozen_layers: Option<&HashSet<Handle>>,
) -> bool {
    if entity.common.invisible {
        return false;
    }
    let layer = doc
        .layers
        .get(entity.common.layer_handle)
        .or_else(|| doc.layers.get_by_name(&entity.common.layer));
    if let Some(l) = layer {
        if !l.is_on || l.is_frozen || !l.plottable {
            return false;
        }
        if let Some(frozen) = vp_frozen_layers {
            if !l.handle.is_null() && frozen.contains(&l.handle) {
                return false;
            }
        }
    }
    true
}

/// Resolves ordered entity handles for a block record, honoring `SORTENTSTABLE` when present.
pub fn ordered_block_entities(doc: &Document, block_handle: Handle) -> Vec<Handle> {
    let Some(blk) = doc.blocks.get(block_handle) else {
        return Vec::new();
    };
    let mut sort_entries: Option<&Vec<(Handle, Handle)>> = None;
    for obj in doc.all_objects() {
        if let crust_core::objects::CadObjectKind::SortEntsTable(se) = &obj.kind {
            if se.block_handle == block_handle && !se.entries.is_empty() {
                sort_entries = Some(&se.entries);
                break;
            }
        }
    }
    let Some(entries) = sort_entries else {
        return blk.entity_handles.clone();
    };
    let rank: std::collections::HashMap<Handle, Handle> = entries
        .iter()
        .map(|&(sort_h, ent_h)| (ent_h, sort_h))
        .collect();
    let mut indexed: Vec<(usize, Handle, Handle)> = blk
        .entity_handles
        .iter()
        .enumerate()
        .map(|(i, &eh)| (i, rank.get(&eh).copied().unwrap_or(eh), eh))
        .collect();
    indexed.sort_by(|a, b| a.1 .0.cmp(&b.1 .0).then_with(|| a.0.cmp(&b.0)));
    indexed.into_iter().map(|x| x.2).collect()
}

/// Collects unprojected world-space primitives for all entities in `block_handle`.
pub fn collect_space_primitives(
    doc: &Document,
    block_handle: Handle,
    curve_segments: usize,
    vp_frozen_layers: Option<&HashSet<Handle>>,
    skip_viewports: bool,
    out: &mut Vec<WorldPrimitive>,
) {
    let handles = ordered_block_entities(doc, block_handle);
    for eh in handles {
        if let Some(ent) = doc.entity(eh) {
            if skip_viewports && matches!(ent.kind, EntityKind::Viewport(_)) {
                continue;
            }
            emit_entity_primitives(
                doc,
                ent,
                Mat4::IDENTITY,
                None,
                None,
                curve_segments,
                vp_frozen_layers,
                0,
                out,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn emit_entity_primitives(
    doc: &Document,
    entity: &Entity,
    xform: Mat4,
    block_color: Option<&Color>,
    block_linetype: Option<&[f64]>,
    curve_segments: usize,
    vp_frozen_layers: Option<&HashSet<Handle>>,
    depth: usize,
    out: &mut Vec<WorldPrimitive>,
) {
    if depth > MAX_ENTITY_DEPTH || !is_entity_plottable(doc, entity, vp_frozen_layers) {
        return;
    }

    let raw_color = resolve_effective_raw_color(doc, entity, block_color);
    let rgb = doc.resolve_entity_color(entity, block_color);
    let opacity = entity.common.transparency.opacity().unwrap_or(1.0);
    let lw_mm = doc.resolve_entity_lineweight_mm(entity);
    let plot_style_name = resolve_plot_style_name(doc, entity);
    let dashes = resolve_entity_dashes(doc, entity, block_linetype);
    let lt_scale = (doc.header.ltscale.abs().max(1e-6))
        * (doc.header.celtscale.abs().max(1e-6))
        * (entity.common.linetype_scale.abs().max(1e-6));

    let push_path = |points: Vec<Point3>, closed: bool, use_lt: bool, out: &mut Vec<WorldPrimitive>| {
        if points.len() < 2 {
            return;
        }
        let world_pts: Vec<Point3> = points.into_iter().map(|p| xform.transform_point(p)).collect();
        if !all_finite(&world_pts) {
            return;
        }
        if use_lt && !dashes.is_empty() {
            for seg_pts in expand_dashed_polyline(&world_pts, closed, &dashes, lt_scale) {
                out.push(WorldPrimitive::Polyline {
                    points: seg_pts,
                    closed: false,
                    color: rgb,
                    raw_color: raw_color.clone(),
                    opacity,
                    lineweight_mm: lw_mm,
                    plot_style_name: plot_style_name.clone(),
                });
            }
        } else {
            out.push(WorldPrimitive::Polyline {
                points: world_pts,
                closed,
                color: rgb,
                raw_color: raw_color.clone(),
                opacity,
                lineweight_mm: lw_mm,
                plot_style_name: plot_style_name.clone(),
            });
        }
    };

    match &entity.kind {
        EntityKind::Point(p) => {
            let wp = xform.transform_point(p.position);
            if is_sane_pt(wp) {
                out.push(WorldPrimitive::PointMarker {
                    position: wp,
                    color: rgb,
                    raw_color,
                    opacity,
                    lineweight_mm: lw_mm,
                    plot_style_name,
                });
            }
        }
        EntityKind::Line(l) => {
            push_path(vec![l.start, l.end], false, true, out);
        }
        EntityKind::Circle(c) => {
            let ocs = Ocs::from_normal(c.extrusion);
            let pts: Vec<Point3> = tessellate_circle_points(c, curve_segments)
                .into_iter()
                .map(|p| ocs.ocs_to_wcs(p))
                .collect();
            push_path(pts, true, true, out);
        }
        EntityKind::Arc(a) => {
            let ocs = Ocs::from_normal(a.extrusion);
            let pts: Vec<Point3> = tessellate_arc_points(a, curve_segments)
                .into_iter()
                .map(|p| ocs.ocs_to_wcs(p))
                .collect();
            push_path(pts, false, true, out);
        }
        EntityKind::Ellipse(e) => {
            let pts = tessellate_ellipse_points(e, curve_segments);
            let full = (e.end_param - e.start_param).abs() >= std::f64::consts::TAU - 1e-4;
            push_path(pts, full, true, out);
        }
        EntityKind::LwPolyline(lp) => {
            let ocs = Ocs::from_normal(lp.extrusion);
            let pts: Vec<Point3> = tessellate_lwpolyline(lp, curve_segments)
                .into_iter()
                .map(|p| ocs.ocs_to_wcs(Point3::new(p.x, p.y, lp.elevation)))
                .collect();
            push_path(pts, lp.is_closed(), true, out);
        }
        EntityKind::Polyline2D(p2) => {
            let ocs = Ocs::from_normal(p2.extrusion);
            let pts: Vec<Point3> = tessellate_polyline2d(p2, curve_segments)
                .into_iter()
                .map(|p| ocs.ocs_to_wcs(Point3::new(p.x, p.y, p2.elevation)))
                .collect();
            push_path(pts, p2.is_closed(), true, out);
        }
        EntityKind::Polyline3D(p3) => {
            emit_polyline3d(p3, &push_path, out);
        }
        EntityKind::Spline(sp) => {
            let pts = tessellate_spline(sp, (curve_segments / 4).max(8));
            push_path(pts, sp.is_closed(), true, out);
        }
        EntityKind::Solid(s) => {
            emit_solid_or_trace(
                &s.corners,
                s.elevation,
                s.extrusion,
                xform,
                rgb,
                raw_color,
                opacity,
                plot_style_name,
                out,
            );
        }
        EntityKind::Trace(t) => {
            emit_solid_or_trace(
                &t.corners,
                t.elevation,
                t.extrusion,
                xform,
                rgb,
                raw_color,
                opacity,
                plot_style_name,
                out,
            );
        }
        EntityKind::Face3D(f) => {
            let pts = vec![f.corners[0], f.corners[1], f.corners[2], f.corners[3]];
            push_path(pts, true, false, out);
        }
        EntityKind::PolyfaceMesh(pf) => {
            for face in &pf.faces {
                let ring: Vec<Point3> = face
                    .indices
                    .iter()
                    .filter(|&&i| i != 0)
                    .filter_map(|&i| pf.vertices.get((i.unsigned_abs() - 1) as usize).copied())
                    .collect();
                if ring.len() >= 2 {
                    push_path(ring, true, false, out);
                }
            }
        }
        EntityKind::PolygonMesh(pm) => {
            let m = usize::from(pm.m_count);
            let n = usize::from(pm.n_count);
            if m >= 2 && n >= 2 && pm.vertices.len() >= m * n {
                for r in 0..m {
                    let row: Vec<Point3> = (0..n).map(|c| pm.vertices[r * n + c]).collect();
                    push_path(row, (pm.flags & 1) != 0, false, out);
                }
                for c in 0..n {
                    let col: Vec<Point3> = (0..m).map(|r| pm.vertices[r * n + c]).collect();
                    push_path(col, (pm.flags & 32) != 0, false, out);
                }
            }
        }
        EntityKind::Mesh(mesh) => {
            for face in &mesh.faces {
                let ring: Vec<Point3> = face
                    .iter()
                    .filter_map(|&idx| mesh.vertices.get(idx as usize).copied())
                    .collect();
                if ring.len() >= 2 {
                    push_path(ring, true, false, out);
                }
            }
        }
        EntityKind::Hatch(h) => {
            emit_hatch(
                h,
                xform,
                curve_segments,
                rgb,
                raw_color,
                opacity,
                lw_mm,
                plot_style_name,
                out,
            );
        }
        EntityKind::Text(t) => {
            let ocs = Ocs::from_normal(t.extrusion);
            let stroked = stroke_text_entity(t, ocs.x_axis, ocs.y_axis, ocs.z_axis);
            for s in stroked.strokes {
                push_path(s, false, false, out);
            }
        }
        EntityKind::MText(m) => {
            let stroked = stroke_mtext_entity(m);
            for s in stroked.strokes {
                push_path(s, false, false, out);
            }
        }
        EntityKind::Attrib(a) => {
            emit_attribute_common(&a.attr, &push_path, out);
        }
        EntityKind::Attdef(a) => {
            // Render visible non-constant ATTDEF tags outside blocks only if helpful & non-invisible
            if (a.attr.flags & 1) == 0 && depth == 0 {
                let mut ac = a.attr.clone();
                if ac.value.is_empty() {
                    ac.value = ac.tag.clone();
                }
                emit_attribute_common(&ac, &push_path, out);
            }
        }
        EntityKind::Insert(ins) => {
            emit_insert(
                doc,
                entity,
                ins,
                xform,
                block_color,
                &dashes,
                curve_segments,
                vp_frozen_layers,
                depth,
                rgb,
                raw_color,
                opacity,
                lw_mm,
                plot_style_name,
                out,
            );
        }
        EntityKind::Dimension(dim) => {
            emit_dimension(
                doc,
                dim,
                xform,
                block_color,
                &dashes,
                curve_segments,
                vp_frozen_layers,
                depth,
                rgb,
                raw_color,
                opacity,
                lw_mm,
                plot_style_name,
                out,
            );
        }
        EntityKind::Leader(l) => {
            push_path(l.vertices.clone(), false, true, out);
            if l.has_arrowhead && l.vertices.len() >= 2 {
                let tip = l.vertices[0];
                let next = l.vertices[1];
                let d = (next - tip).normalized_or_z();
                let aw = l.text_height.max(1.5).min(tip.distance(next) * 0.4);
                let ortho = Vec3::new(-d.y, d.x, 0.0);
                let base = tip + d * aw;
                let tri = vec![tip, base + ortho * (aw * 0.35), base - ortho * (aw * 0.35)];
                let world_tri: Vec<Point3> = tri.into_iter().map(|p| xform.transform_point(p)).collect();
                if all_finite(&world_tri) {
                    out.push(WorldPrimitive::FillPolygon {
                        rings: vec![world_tri],
                        color: rgb,
                        raw_color: raw_color.clone(),
                        opacity,
                        plot_style_name,
                        even_odd: true,
                    });
                }
            }
        }
        EntityKind::MLeader(ml) => {
            for br in &ml.branches {
                for ln in &br.lines {
                    push_path(ln.vertices.clone(), false, true, out);
                    if ln.vertices.len() >= 2 && ml.arrow_size > 0.0 {
                        let tip = ln.vertices[0];
                        let next = ln.vertices[1];
                        let d = (next - tip).normalized_or_z();
                        let aw = (ml.arrow_size * ml.scale.max(1e-6)).min(tip.distance(next) * 0.4);
                        if aw > 1e-6 {
                            let ortho = Vec3::new(-d.y, d.x, 0.0);
                            let base = tip + d * aw;
                            let tri = vec![tip, base + ortho * (aw * 0.35), base - ortho * (aw * 0.35)];
                            let world_tri: Vec<Point3> =
                                tri.into_iter().map(|p| xform.transform_point(p)).collect();
                            if all_finite(&world_tri) {
                                out.push(WorldPrimitive::FillPolygon {
                                    rings: vec![world_tri],
                                    color: rgb,
                                    raw_color: raw_color.clone(),
                                    opacity,
                                    plot_style_name: plot_style_name.clone(),
                                    even_odd: true,
                                });
                            }
                        }
                    }
                }
            }
            if let Some(mt) = &ml.mtext {
                let m = crust_core::entities::MTextEntity {
                    insertion_point: mt.location,
                    extrusion: ml.normal,
                    x_axis_dir: mt.direction,
                    text_height: mt.height,
                    rect_width: mt.width,
                    attachment_point: mt.alignment.max(1),
                    line_spacing_factor: mt.line_spacing_factor,
                    line_spacing_style: mt.line_spacing_style,
                    value: mt.text.clone(),
                    ..Default::default()
                };
                let stroked = stroke_mtext_entity(&m);
                for s in stroked.strokes {
                    push_path(s, false, false, out);
                }
            }
            if let Some(blk_ref) = &ml.block {
                if let Some(blk) = doc.blocks.get(blk_ref.block_handle) {
                    let mat = Mat4::translation(blk_ref.location.x, blk_ref.location.y, blk_ref.location.z)
                        * Ocs::from_normal(blk_ref.normal).to_mat4()
                        * Mat4::rotation_z(blk_ref.rotation)
                        * Mat4::scale(blk_ref.scale.x, blk_ref.scale.y, blk_ref.scale.z)
                        * Mat4::translation(-blk.origin.x, -blk.origin.y, -blk.origin.z);
                    let combined = xform * mat;
                    for &ch in &blk.entity_handles {
                        if let Some(child) = doc.entity(ch) {
                            emit_entity_primitives(
                                doc,
                                child,
                                combined,
                                Some(&blk_ref.color),
                                None,
                                curve_segments,
                                vp_frozen_layers,
                                depth + 1,
                                out,
                            );
                        }
                    }
                }
            }
        }
        EntityKind::Tolerance(tol) => {
            let txt = tol.text.replace("{\\Fgdt;", "").replace('}', " ").replace("%%v", " | ");
            let ang = tol.x_axis_dir.y.atan2(tol.x_axis_dir.x);
            let t = TextEntity {
                insertion_point: tol.insertion_point,
                height: 2.5,
                value: txt,
                rotation: ang,
                extrusion: tol.extrusion,
                ..Default::default()
            };
            let ocs = Ocs::from_normal(tol.extrusion);
            let stroked = stroke_text_entity(&t, ocs.x_axis, ocs.y_axis, ocs.z_axis);
            for s in stroked.strokes {
                push_path(s, false, false, out);
            }
        }
        EntityKind::MLine(ml) => {
            if ml.vertices.len() >= 2 {
                let pts: Vec<Point3> = ml.vertices.iter().map(|v| v.position).collect();
                push_path(pts, (ml.flags & 2) != 0, true, out);
            }
        }
        EntityKind::Wipeout(w) => {
            let ring = raster_clip_or_box(w);
            let world_ring: Vec<Point3> = ring.into_iter().map(|p| xform.transform_point(p)).collect();
            if world_ring.len() >= 3 && all_finite(&world_ring) {
                let draw_border = (w.display_flags & 1) != 0;
                out.push(WorldPrimitive::WipeoutPolygon {
                    ring: world_ring,
                    draw_border,
                    border_color: rgb,
                    border_lw_mm: lw_mm,
                });
            }
        }
        EntityKind::Image(img) => {
            let rect = raster_clip_or_box(img);
            let world_rect: Vec<Point3> = rect.into_iter().map(|p| xform.transform_point(p)).collect();
            if world_rect.len() >= 3 && all_finite(&world_rect) {
                if (img.display_flags & 2) != 0 {
                    out.push(WorldPrimitive::Polyline {
                        points: world_rect.clone(),
                        closed: true,
                        color: rgb,
                        raw_color: raw_color.clone(),
                        opacity,
                        lineweight_mm: lw_mm,
                        plot_style_name: plot_style_name.clone(),
                    });
                }
                if world_rect.len() >= 4 {
                    out.push(WorldPrimitive::Polyline {
                        points: vec![world_rect[0], world_rect[2]],
                        closed: false,
                        color: rgb,
                        raw_color: raw_color.clone(),
                        opacity: opacity * 0.5,
                        lineweight_mm: lw_mm.min(0.15),
                        plot_style_name: plot_style_name.clone(),
                    });
                    out.push(WorldPrimitive::Polyline {
                        points: vec![world_rect[1], world_rect[3]],
                        closed: false,
                        color: rgb,
                        raw_color,
                        opacity: opacity * 0.5,
                        lineweight_mm: lw_mm.min(0.15),
                        plot_style_name,
                    });
                }
            }
        }
        EntityKind::Table(tbl) => {
            emit_table(
                doc,
                tbl,
                xform,
                block_color,
                &dashes,
                curve_segments,
                vp_frozen_layers,
                depth,
                rgb,
                raw_color,
                opacity,
                lw_mm,
                plot_style_name,
                out,
            );
        }
        _ => {}
    }
}

fn emit_polyline3d<F>(p3: &Polyline3DEntity, push_path: &F, out: &mut Vec<WorldPrimitive>)
where
    F: Fn(Vec<Point3>, bool, bool, &mut Vec<WorldPrimitive>),
{
    push_path(p3.vertices.clone(), p3.is_closed(), true, out);
}

#[allow(clippy::too_many_arguments)]
fn emit_solid_or_trace(
    corners: &[Point2; 4],
    elevation: f64,
    extrusion: Vec3,
    xform: Mat4,
    rgb: [u8; 3],
    raw_color: Option<Color>,
    opacity: f64,
    plot_style_name: Option<String>,
    out: &mut Vec<WorldPrimitive>,
) {
    // AutoCAD SOLID / TRACE swaps corner 2 & 3 order: 0 -> 1 -> 3 -> 2
    let ocs = Ocs::from_normal(extrusion);
    let raw = [corners[0], corners[1], corners[3], corners[2]];
    let mut ring = Vec::with_capacity(4);
    for pt in raw {
        let wp = xform.transform_point(ocs.ocs_to_wcs(Point3::new(pt.x, pt.y, elevation)));
        if ring.last().is_none_or(|p: &Point3| p.distance(wp) > 1e-9) {
            ring.push(wp);
        }
    }
    if ring.len() >= 3 && all_finite(&ring) {
        out.push(WorldPrimitive::FillPolygon {
            rings: vec![ring],
            color: rgb,
            raw_color,
            opacity,
            plot_style_name,
            even_odd: true,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_hatch(
    h: &HatchEntity,
    xform: Mat4,
    curve_segments: usize,
    rgb: [u8; 3],
    raw_color: Option<Color>,
    opacity: f64,
    lw_mm: f64,
    plot_style_name: Option<String>,
    out: &mut Vec<WorldPrimitive>,
) {
    if h.loops.is_empty() {
        return;
    }
    let ocs = Ocs::from_normal(h.extrusion);
    let ocs_rings: Vec<Vec<Point2>> = h
        .loops
        .iter()
        .map(|lp| tessellate_hatch_loop(lp, curve_segments))
        .filter(|r| r.len() >= 3)
        .collect();
    if ocs_rings.is_empty() {
        return;
    }

    if h.is_solid || h.gradient.is_some() {
        let mut fill_rgb = rgb;
        if let Some(grad) = &h.gradient {
            if let Some((_, gc)) = grad.colors.first() {
                fill_rgb = gc.resolve_rgb(None, None);
            }
        }
        let world_rings: Vec<Vec<Point3>> = ocs_rings
            .iter()
            .map(|r| {
                r.iter()
                    .map(|p| xform.transform_point(ocs.ocs_to_wcs(Point3::new(p.x, p.y, h.elevation))))
                    .collect()
            })
            .collect();
        if world_rings.iter().all(|r| all_finite(r)) {
            out.push(WorldPrimitive::FillPolygon {
                rings: world_rings,
                color: fill_rgb,
                raw_color,
                opacity,
                plot_style_name,
                even_odd: h.hatch_style != 2,
            });
        }
        return;
    }

    // Non-solid patterned hatch: generate & clip pattern lines against boundary loops in OCS
    let segs_2d = generate_hatch_pattern_lines(h, &ocs_rings);
    for (p0, p1) in segs_2d {
        let w0 = xform.transform_point(ocs.ocs_to_wcs(Point3::new(p0.x, p0.y, h.elevation)));
        let w1 = xform.transform_point(ocs.ocs_to_wcs(Point3::new(p1.x, p1.y, h.elevation)));
        if is_sane_pt(w0) && is_sane_pt(w1) {
            out.push(WorldPrimitive::Polyline {
                points: vec![w0, w1],
                closed: false,
                color: rgb,
                raw_color: raw_color.clone(),
                opacity,
                lineweight_mm: lw_mm,
                plot_style_name: plot_style_name.clone(),
            });
        }
    }
}

/// Generates clipped 2D hatch pattern line segments against even-odd OCS boundary loops.
pub fn generate_hatch_pattern_lines(h: &HatchEntity, rings: &[Vec<Point2>]) -> Vec<(Point2, Point2)> {
    let mut all_segs = Vec::new();
    let lines = if h.pattern_lines.is_empty() {
        let mut synth = vec![crust_core::entities::HatchPatternLine {
            angle: h.pattern_angle,
            base_point: Point2::ZERO,
            offset: Point2::new(
                -h.pattern_angle.sin() * (3.175 * h.pattern_scale.abs().max(0.05)),
                h.pattern_angle.cos() * (3.175 * h.pattern_scale.abs().max(0.05)),
            ),
            dashes: Vec::new(),
        }];
        if h.double_hatch {
            let a2 = h.pattern_angle + std::f64::consts::FRAC_PI_2;
            synth.push(crust_core::entities::HatchPatternLine {
                angle: a2,
                base_point: Point2::ZERO,
                offset: Point2::new(
                    -a2.sin() * (3.175 * h.pattern_scale.abs().max(0.05)),
                    a2.cos() * (3.175 * h.pattern_scale.abs().max(0.05)),
                ),
                dashes: Vec::new(),
            });
        }
        synth
    } else {
        h.pattern_lines.clone()
    };

    for pl in &lines {
        let ang = pl.angle;
        let dir = (ang.cos(), ang.sin());
        let perp = (-ang.sin(), ang.cos());

        let step_perp_raw = pl.offset.x * perp.0 + pl.offset.y * perp.1;
        let (ox, oy, step_perp) = if step_perp_raw.abs() > 1e-6 {
            (pl.offset.x, pl.offset.y, step_perp_raw)
        } else {
            let sp = 3.175 * h.pattern_scale.abs().max(0.05);
            (perp.0 * sp, perp.1 * sp, sp)
        };
        let step_dir = ox * dir.0 + oy * dir.1;

        let mut p_min = f64::INFINITY;
        let mut p_max = f64::NEG_INFINITY;
        for r in rings {
            for &v in r {
                let d = (v.x - pl.base_point.x) * perp.0 + (v.y - pl.base_point.y) * perp.1;
                p_min = p_min.min(d);
                p_max = p_max.max(d);
            }
        }
        if !p_min.is_finite() || !p_max.is_finite() {
            continue;
        }
        let mut k0 = (p_min / step_perp).floor() as i64 - 1;
        let mut k1 = (p_max / step_perp).ceil() as i64 + 1;
        if k0 > k1 {
            std::mem::swap(&mut k0, &mut k1);
        }
        if (k1 - k0) as usize > MAX_HATCH_LINES {
            k1 = k0 + MAX_HATCH_LINES as i64;
        }

        let mut dashes_clean: Vec<f64> = pl.dashes.iter().copied().filter(|d| d.abs() > 1e-9).collect();
        let dash_cycle: f64 = dashes_clean.iter().map(|d| d.abs()).sum();
        if dash_cycle <= 1e-9 {
            dashes_clean.clear();
        }

        for k in k0..=k1 {
            let line_x = pl.base_point.x + (k as f64) * ox;
            let line_y = pl.base_point.y + (k as f64) * oy;
            let mut ts = Vec::new();
            for ring in rings {
                let n = ring.len();
                for i in 0..n {
                    let a = ring[i];
                    let b = ring[(i + 1) % n];
                    let va = (a.x - line_x) * perp.0 + (a.y - line_y) * perp.1;
                    let vb = (b.x - line_x) * perp.0 + (b.y - line_y) * perp.1;
                    if (va <= 0.0 && vb > 0.0) || (vb <= 0.0 && va > 0.0) {
                        let frac = va / (va - vb);
                        let ix = a.x + (b.x - a.x) * frac;
                        let iy = a.y + (b.y - a.y) * frac;
                        let t = (ix - line_x) * dir.0 + (iy - line_y) * dir.1;
                        ts.push(t);
                    }
                }
            }
            ts.sort_by(|a, b| a.total_cmp(b));
            for pair in ts.chunks_exact(2) {
                let t0 = pair[0];
                let t1 = pair[1];
                if t1 - t0 <= 1e-9 {
                    continue;
                }
                if dashes_clean.is_empty() {
                    all_segs.push((
                        Point2::new(line_x + t0 * dir.0, line_y + t0 * dir.1),
                        Point2::new(line_x + t1 * dir.0, line_y + t1 * dir.1),
                    ));
                } else {
                    let cycle_origin = (k as f64) * step_dir;
                    let shift = ((t0 - cycle_origin) / dash_cycle).floor() * dash_cycle + cycle_origin;
                    let mut cursor = shift;
                    let mut idx = 0usize;
                    let mut guard = 0usize;
                    while cursor < t1 && guard < MAX_DASH_SUBSEGS {
                        guard += 1;
                        let len = dashes_clean[idx % dashes_clean.len()];
                        let end = cursor + len.abs();
                        if len > 0.0 {
                            let s = cursor.max(t0);
                            let e = end.min(t1);
                            if e > s + 1e-9 {
                                all_segs.push((
                                    Point2::new(line_x + s * dir.0, line_y + s * dir.1),
                                    Point2::new(line_x + e * dir.0, line_y + e * dir.1),
                                ));
                            }
                        }
                        cursor = end;
                        idx += 1;
                    }
                }
            }
        }
    }
    all_segs
}

/// Expands a dashed polyline into solid sub-polylines using `LinetypeDash` pattern lengths.
pub fn expand_dashed_polyline(
    pts: &[Point3],
    closed: bool,
    dashes: &[f64],
    scale: f64,
) -> Vec<Vec<Point3>> {
    if pts.len() < 2 || dashes.is_empty() {
        return vec![pts.to_vec()];
    }
    let scaled: Vec<f64> = dashes.iter().map(|&d| d * scale).collect();
    let cycle: f64 = scaled.iter().map(|d| d.abs().max(1e-6)).sum();
    if cycle <= 1e-9 {
        return vec![pts.to_vec()];
    }

    let seg_count = if closed { pts.len() } else { pts.len() - 1 };
    let total_len: f64 = (0..seg_count)
        .map(|i| pts[i].distance(pts[(i + 1) % pts.len()]))
        .sum();
    if total_len <= 1e-9 || total_len / cycle > (MAX_DASH_SUBSEGS as f64) {
        return vec![pts.to_vec()];
    }

    let mut result = Vec::new();
    let mut pat_idx = 0usize;
    let mut pat_rem = scaled[0].abs();
    let mut pen_down = scaled[0] >= 0.0;
    let mut current: Vec<Point3> = Vec::new();

    for si in 0..seg_count {
        let a = pts[si];
        let b = pts[(si + 1) % pts.len()];
        let seg_len = a.distance(b);
        if seg_len <= 1e-12 {
            continue;
        }
        let mut s_pos = 0.0;
        let dir = (b - a) * (1.0 / seg_len);
        if pen_down && current.is_empty() {
            current.push(a);
        }

        let mut guard = 0usize;
        while s_pos < seg_len - 1e-12 && guard < MAX_DASH_SUBSEGS {
            guard += 1;
            let take = pat_rem.min(seg_len - s_pos);
            let next_pos = s_pos + take;
            let p_end = a + dir * next_pos;
            if pen_down {
                if current.is_empty() {
                    current.push(a + dir * s_pos);
                }
                current.push(p_end);
            }
            s_pos = next_pos;
            pat_rem -= take;
            if pat_rem <= 1e-12 {
                if pen_down && current.len() >= 2 {
                    result.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
                pat_idx = (pat_idx + 1) % scaled.len();
                let next_d = scaled[pat_idx];
                pen_down = next_d >= 0.0;
                pat_rem = if next_d == 0.0 { cycle * 0.02 } else { next_d.abs() };
                if pen_down && s_pos < seg_len - 1e-12 {
                    current.push(p_end);
                }
            }
        }
    }

    if pen_down && current.len() >= 2 {
        result.push(current);
    }
    result
}

fn emit_attribute_common<F>(
    ac: &AttributeCommon,
    push_path: &F,
    out: &mut Vec<WorldPrimitive>,
) where
    F: Fn(Vec<Point3>, bool, bool, &mut Vec<WorldPrimitive>),
{
    if let Some(mt) = &ac.mtext {
        let stroked = stroke_mtext_entity(mt);
        for s in stroked.strokes {
            push_path(s, false, false, out);
        }
        return;
    }
    if ac.value.trim().is_empty() {
        return;
    }
    let t = TextEntity {
        insertion_point: ac.insertion_point,
        alignment_point: ac.alignment_point,
        height: ac.height,
        value: ac.value.clone(),
        rotation: ac.rotation,
        oblique_angle: ac.oblique_angle,
        width_factor: ac.width_factor,
        thickness: ac.thickness,
        extrusion: ac.extrusion,
        generation_flags: ac.generation_flags,
        h_align: ac.h_align,
        v_align: ac.v_align,
        style_name: ac.style_name.clone(),
        style_handle: ac.style_handle,
    };
    let ocs = Ocs::from_normal(t.extrusion);
    let stroked = stroke_text_entity(&t, ocs.x_axis, ocs.y_axis, ocs.z_axis);
    for s in stroked.strokes {
        push_path(s, false, false, out);
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_insert(
    doc: &Document,
    entity: &Entity,
    ins: &InsertEntity,
    xform: Mat4,
    block_color: Option<&Color>,
    entity_dashes: &[f64],
    curve_segments: usize,
    vp_frozen_layers: Option<&HashSet<Handle>>,
    depth: usize,
    rgb: [u8; 3],
    raw_color: Option<Color>,
    opacity: f64,
    lw_mm: f64,
    plot_style_name: Option<String>,
    out: &mut Vec<WorldPrimitive>,
) {
    let eff_color = match &entity.common.color {
        Color::ByBlock => block_color,
        other => Some(other),
    };
    let eff_lt: Option<&[f64]> = if entity_dashes.is_empty() {
        None
    } else {
        Some(entity_dashes)
    };
    if let Some(blk) = doc
        .blocks
        .get(ins.block_handle)
        .or_else(|| doc.blocks.get_by_name(&ins.block_name))
    {
        for mat in insert_matrices(ins, blk.origin) {
            let combined = xform * mat;
            for ch in ordered_block_entities(doc, blk.handle) {
                if let Some(child) = doc.entity(ch) {
                    emit_entity_primitives(
                        doc,
                        child,
                        combined,
                        eff_color,
                        eff_lt,
                        curve_segments,
                        vp_frozen_layers,
                        depth + 1,
                        out,
                    );
                }
            }
        }
    }
    let push_att = |pts: Vec<Point3>, closed: bool, _: bool, o: &mut Vec<WorldPrimitive>| {
        let wp: Vec<Point3> = pts.into_iter().map(|p| xform.transform_point(p)).collect();
        if wp.len() >= 2 && all_finite(&wp) {
            o.push(WorldPrimitive::Polyline {
                points: wp,
                closed,
                color: rgb,
                raw_color: raw_color.clone(),
                opacity,
                lineweight_mm: lw_mm,
                plot_style_name: plot_style_name.clone(),
            });
        }
    };
    for att in &ins.attribs {
        if !att.common.invisible && (att.attr.flags & 1) == 0 {
            emit_attribute_common(&att.attr, &push_att, out);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_dimension(
    doc: &Document,
    dim: &DimensionEntity,
    xform: Mat4,
    block_color: Option<&Color>,
    entity_dashes: &[f64],
    curve_segments: usize,
    vp_frozen_layers: Option<&HashSet<Handle>>,
    depth: usize,
    rgb: [u8; 3],
    raw_color: Option<Color>,
    opacity: f64,
    lw_mm: f64,
    plot_style_name: Option<String>,
    out: &mut Vec<WorldPrimitive>,
) {
    let eff_lt: Option<&[f64]> = if entity_dashes.is_empty() {
        None
    } else {
        Some(entity_dashes)
    };
    if let Some(blk) = doc
        .blocks
        .get(dim.common.block_handle)
        .or_else(|| doc.blocks.get_by_name(&dim.common.block_name))
    {
        if !blk.entity_handles.is_empty() {
            for ch in ordered_block_entities(doc, blk.handle) {
                if let Some(child) = doc.entity(ch) {
                    emit_entity_primitives(
                        doc,
                        child,
                        xform,
                        block_color,
                        eff_lt,
                        curve_segments,
                        vp_frozen_layers,
                        depth + 1,
                        out,
                    );
                }
            }
            return;
        }
    }

    // Fallback wireframe witness/dimension lines if anonymous *D block is absent
    let mut segs: Vec<(Point3, Point3)> = Vec::new();
    let dp = dim.common.definition_point;
    match &dim.kind {
        DimensionKind::Rotated { ext_line1_start, ext_line2_start, .. }
        | DimensionKind::Aligned { ext_line1_start, ext_line2_start, .. }
        | DimensionKind::ArcLength { ext_line1_start, ext_line2_start, .. } => {
            segs.push((*ext_line1_start, dp));
            segs.push((*ext_line2_start, dp));
            segs.push((*ext_line1_start, dim.common.text_midpoint));
            segs.push((dim.common.text_midpoint, *ext_line2_start));
        }
        DimensionKind::Radius { chord_point, .. }
        | DimensionKind::Diameter { chord_point, .. } => {
            segs.push((dp, *chord_point));
        }
        DimensionKind::Ordinate { feature_location, leader_endpoint, .. } => {
            segs.push((*feature_location, *leader_endpoint));
        }
        DimensionKind::Angular2Line { line1_start, line1_end, line2_start, arc_point } => {
            segs.push((*line1_start, *line1_end));
            segs.push((*line2_start, dp));
            segs.push((*arc_point, dim.common.text_midpoint));
        }
        DimensionKind::Angular3Point { ext_line1_start, ext_line2_start, vertex_point } => {
            segs.push((*vertex_point, *ext_line1_start));
            segs.push((*vertex_point, *ext_line2_start));
        }
    }
    for (a, b) in segs {
        let wa = xform.transform_point(a);
        let wb = xform.transform_point(b);
        if is_sane_pt(wa) && is_sane_pt(wb) {
            out.push(WorldPrimitive::Polyline {
                points: vec![wa, wb],
                closed: false,
                color: rgb,
                raw_color: raw_color.clone(),
                opacity,
                lineweight_mm: lw_mm,
                plot_style_name: plot_style_name.clone(),
            });
        }
    }
    let val = if dim.common.user_text == "<>" || dim.common.user_text.is_empty() {
        if dim.common.actual_measurement > 0.0 {
            format!("{:.2}", dim.common.actual_measurement)
        } else {
            String::new()
        }
    } else {
        dim.common.user_text.clone()
    };
    if !val.is_empty() {
        let t = TextEntity {
            insertion_point: dim.common.text_midpoint,
            height: 2.5,
            value: val,
            rotation: dim.common.text_rotation,
            extrusion: dim.common.extrusion,
            h_align: 1,
            v_align: 2,
            alignment_point: Some(dim.common.text_midpoint),
            ..Default::default()
        };
        let ocs = Ocs::from_normal(t.extrusion);
        let stroked = stroke_text_entity(&t, ocs.x_axis, ocs.y_axis, ocs.z_axis);
        for s in stroked.strokes {
            let wp: Vec<Point3> = s.into_iter().map(|p| xform.transform_point(p)).collect();
            if wp.len() >= 2 && all_finite(&wp) {
                out.push(WorldPrimitive::Polyline {
                    points: wp,
                    closed: false,
                    color: rgb,
                    raw_color: raw_color.clone(),
                    opacity,
                    lineweight_mm: lw_mm,
                    plot_style_name: plot_style_name.clone(),
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_table(
    doc: &Document,
    tbl: &TableEntity,
    xform: Mat4,
    block_color: Option<&Color>,
    entity_dashes: &[f64],
    curve_segments: usize,
    vp_frozen_layers: Option<&HashSet<Handle>>,
    depth: usize,
    rgb: [u8; 3],
    raw_color: Option<Color>,
    opacity: f64,
    lw_mm: f64,
    plot_style_name: Option<String>,
    out: &mut Vec<WorldPrimitive>,
) {
    let eff_lt: Option<&[f64]> = if entity_dashes.is_empty() {
        None
    } else {
        Some(entity_dashes)
    };
    if let Some(blk) = doc.blocks.get(tbl.block_handle) {
        if !blk.entity_handles.is_empty() {
            let mat = Mat4::translation(tbl.insertion_point.x, tbl.insertion_point.y, tbl.insertion_point.z)
                * Mat4::translation(-blk.origin.x, -blk.origin.y, -blk.origin.z);
            let combined = xform * mat;
            for ch in ordered_block_entities(doc, blk.handle) {
                if let Some(child) = doc.entity(ch) {
                    emit_entity_primitives(
                        doc,
                        child,
                        combined,
                        block_color,
                        eff_lt,
                        curve_segments,
                        vp_frozen_layers,
                        depth + 1,
                        out,
                    );
                }
            }
            return;
        }
    }

    // Synthesize grid + cell text when *T block is absent
    let nr = tbl.num_rows.max(tbl.row_heights.len());
    let nc = tbl.num_cols.max(tbl.col_widths.len());
    if nr == 0 || nc == 0 {
        return;
    }
    let dir = if tbl.direction.length_sq() > 1e-12 {
        tbl.direction.normalized_or_z()
    } else {
        Vec3::X_AXIS
    };
    let nrm = tbl.normal.normalized_or_z();
    let down = nrm.cross(dir).normalized_or_z() * -1.0;

    let mut xs = vec![0.0];
    for c in 0..nc {
        let w = tbl.col_widths.get(c).copied().unwrap_or(20.0).max(1.0);
        xs.push(xs.last().unwrap() + w);
    }
    let mut ys = vec![0.0];
    for r in 0..nr {
        let h = tbl.row_heights.get(r).copied().unwrap_or(6.0).max(1.0);
        ys.push(ys.last().unwrap() + h);
    }
    let pt_at = |gx: f64, gy: f64| -> Point3 {
        xform.transform_point(tbl.insertion_point + dir * gx + down * gy)
    };
    let total_w = *xs.last().unwrap();
    let total_h = *ys.last().unwrap();

    for &gy in &ys {
        out.push(WorldPrimitive::Polyline {
            points: vec![pt_at(0.0, gy), pt_at(total_w, gy)],
            closed: false,
            color: rgb,
            raw_color: raw_color.clone(),
            opacity,
            lineweight_mm: lw_mm,
            plot_style_name: plot_style_name.clone(),
        });
    }
    for &gx in &xs {
        out.push(WorldPrimitive::Polyline {
            points: vec![pt_at(gx, 0.0), pt_at(gx, total_h)],
            closed: false,
            color: rgb,
            raw_color: raw_color.clone(),
            opacity,
            lineweight_mm: lw_mm,
            plot_style_name: plot_style_name.clone(),
        });
    }
    for cell in &tbl.cells {
        if cell.text.is_empty() || cell.row >= nr || cell.col >= nc {
            continue;
        }
        let cx = (xs[cell.col] + xs[cell.col + 1]) * 0.5;
        let cy = (ys[cell.row] + ys[cell.row + 1]) * 0.5;
        let ch_h = ((ys[cell.row + 1] - ys[cell.row]) * 0.5).clamp(0.5, 5.0);
        let pos = tbl.insertion_point + dir * cx + down * cy;
        let t = TextEntity {
            insertion_point: pos,
            alignment_point: Some(pos),
            height: ch_h,
            value: cell.text.clone(),
            h_align: 1,
            v_align: 2,
            rotation: dir.y.atan2(dir.x),
            extrusion: nrm,
            ..Default::default()
        };
        let ocs = Ocs::from_normal(t.extrusion);
        let stroked = stroke_text_entity(&t, ocs.x_axis, ocs.y_axis, ocs.z_axis);
        for s in stroked.strokes {
            let wp: Vec<Point3> = s.into_iter().map(|p| xform.transform_point(p)).collect();
            if wp.len() >= 2 && all_finite(&wp) {
                out.push(WorldPrimitive::Polyline {
                    points: wp,
                    closed: false,
                    color: rgb,
                    raw_color: raw_color.clone(),
                    opacity,
                    lineweight_mm: lw_mm,
                    plot_style_name: plot_style_name.clone(),
                });
            }
        }
    }
}

fn raster_clip_or_box(r: &RasterImageEntity) -> Vec<Point3> {
    let w = r.image_size.x.abs().max(1.0);
    let h = r.image_size.y.abs().max(1.0);
    let map_px = |px: f64, py: f64| -> Point3 {
        r.insertion_point + r.u_vector * (px + 0.5) + r.v_vector * (h - 0.5 - py)
    };
    if r.clipping_enabled && !r.clip_vertices.is_empty() {
        if r.clip_boundary_type == 1 && r.clip_vertices.len() >= 2 {
            let a = r.clip_vertices[0];
            let b = r.clip_vertices[1];
            return vec![
                map_px(a.x, a.y),
                map_px(b.x, a.y),
                map_px(b.x, b.y),
                map_px(a.x, b.y),
            ];
        }
        return r.clip_vertices.iter().map(|v| map_px(v.x, v.y)).collect();
    }
    vec![
        r.insertion_point,
        r.insertion_point + r.u_vector * w,
        r.insertion_point + r.u_vector * w + r.v_vector * h,
        r.insertion_point + r.v_vector * h,
    ]
}

fn insert_matrices(ins: &InsertEntity, block_origin: Point3) -> Vec<Mat4> {
    let cols = ins.columns.max(1) as usize;
    let rows = ins.rows.max(1) as usize;
    let ocs = Ocs::from_normal(ins.extrusion);
    let base = ocs.to_mat4()
        * Mat4::translation(ins.position.x, ins.position.y, ins.position.z)
        * Mat4::rotation_z(ins.rotation)
        * Mat4::scale(ins.scale.x, ins.scale.y, ins.scale.z)
        * Mat4::translation(-block_origin.x, -block_origin.y, -block_origin.z);

    let mut out = Vec::with_capacity(cols * rows);
    for r in 0..rows {
        for c in 0..cols {
            let dx = (c as f64) * ins.column_spacing;
            let dy = (r as f64) * ins.row_spacing;
            if c == 0 && r == 0 {
                out.push(base);
            } else {
                let offset = ocs.to_mat4() * Mat4::rotation_z(ins.rotation) * Mat4::translation(dx, dy, 0.0);
                out.push(offset * base);
            }
        }
    }
    out
}

fn resolve_effective_raw_color(
    doc: &Document,
    entity: &Entity,
    block_color: Option<&Color>,
) -> Option<Color> {
    match &entity.common.color {
        Color::ByLayer => doc
            .layers
            .get(entity.common.layer_handle)
            .or_else(|| doc.layers.get_by_name(&entity.common.layer))
            .map(|l| l.color.clone()),
        Color::ByBlock => block_color.cloned(),
        other => Some(other.clone()),
    }
}

fn resolve_plot_style_name(doc: &Document, entity: &Entity) -> Option<String> {
    match entity.common.plotstyle_mode {
        crust_core::style::PlotStyleMode::ByLayer => None,
        _ => {
            if entity.common.plotstyle_handle.is_null() {
                None
            } else if let Some(obj) = doc.object(entity.common.plotstyle_handle) {
                if let crust_core::objects::CadObjectKind::XRecord(_) = obj.kind {
                    None
                } else {
                    Some(format!("{:?}", entity.common.plotstyle_mode))
                }
            } else {
                None
            }
        }
    }
}

fn resolve_entity_dashes(
    doc: &Document,
    entity: &Entity,
    block_linetype: Option<&[f64]>,
) -> Vec<f64> {
    let mut lt = doc.linetypes.get(entity.common.linetype_handle);
    if lt.is_none() {
        let name = entity.common.linetype.trim();
        if name.eq_ignore_ascii_case("BYLAYER") {
            let layer = doc
                .layers
                .get(entity.common.layer_handle)
                .or_else(|| doc.layers.get_by_name(&entity.common.layer));
            if let Some(l) = layer {
                lt = doc
                    .linetypes
                    .get(l.linetype_handle)
                    .or_else(|| doc.linetypes.get_by_name(&l.linetype_name));
            }
        } else if name.eq_ignore_ascii_case("BYBLOCK") {
            if let Some(d) = block_linetype {
                return d.to_vec();
            }
        } else if !name.is_empty() && !name.eq_ignore_ascii_case("CONTINUOUS") {
            lt = doc.linetypes.get_by_name(name);
        }
    }
    let Some(linetype) = lt else {
        return Vec::new();
    };
    if linetype.name.eq_ignore_ascii_case("CONTINUOUS") || linetype.dashes.is_empty() {
        return Vec::new();
    }
    linetype.dashes.iter().map(|d| d.length).collect()
}

fn is_sane_pt(p: Point3) -> bool {
    p.x.is_finite()
        && p.y.is_finite()
        && p.z.is_finite()
        && p.x.abs() < 1e12
        && p.y.abs() < 1e12
        && p.z.abs() < 1e12
}

fn all_finite(pts: &[Point3]) -> bool {
    pts.iter().all(|&p| is_sane_pt(p))
}
