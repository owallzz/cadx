//! Curve tessellation, NURBS evaluation, ear-clipping polygon triangulation, and block flattening.

use crate::document::{bulge_to_arc_params, insert_grid_matrices, Document};
use crate::entities::*;
use crate::handle::Handle;
use crate::math::{BoundingBox3, Mat4, Ocs, Point2, Point3};
use crate::style::Color;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

/// Configuration controlling tessellation fidelity and visibility filtering.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TessellationOptions {
    /// Target number of segments per full 360-degree circle/ellipse.
    pub curve_segments: usize,
    /// Minimum number of samples per NURBS knot span.
    pub spline_samples_per_span: usize,
    /// Whether to recursively expand `INSERT` / `MINSERT` blocks.
    pub expand_inserts: bool,
    /// Whether to omit entities on hidden/frozen layers or marked `invisible`.
    pub respect_visibility: bool,
    /// Include Paper Space entities instead of Model Space when set.
    pub paper_space: bool,
}

impl Default for TessellationOptions {
    fn default() -> Self {
        Self {
            curve_segments: 64,
            spline_samples_per_span: 12,
            expand_inserts: true,
            respect_visibility: true,
            paper_space: false,
        }
    }
}

/// Tessellated polyline path emitted for rendering or export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TessellatedPath {
    pub handle: Handle,
    pub layer: String,
    pub color: [u8; 3],
    pub opacity: f64,
    pub lineweight_mm: f64,
    pub closed: bool,
    pub points: Vec<Point3>,
}

/// Triangulated surface mesh emitted from filled primitives (`HATCH`, `SOLID`, `3DFACE`, `MESH`, `POLYLINE` meshes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TessellatedMesh {
    pub handle: Handle,
    pub layer: String,
    pub color: [u8; 3],
    pub opacity: f64,
    pub vertices: Vec<Point3>,
    pub indices: Vec<[u32; 3]>,
}

/// Extracted text/annotation label in world coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TessellatedText {
    pub handle: Handle,
    pub layer: String,
    pub color: [u8; 3],
    pub position: Point3,
    pub text: String,
    pub height: f64,
    pub rotation: f64,
}

/// Complete flattened render scene for a drawing space.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TessellatedScene {
    pub paths: Vec<TessellatedPath>,
    pub meshes: Vec<TessellatedMesh>,
    pub texts: Vec<TessellatedText>,
    pub points: Vec<(Point3, [u8; 3], String, Handle)>,
    pub bounds: Option<BoundingBox3>,
}

impl TessellatedScene {
    fn push_point_bound(&mut self, p: Point3) {
        match &mut self.bounds {
            Some(b) => b.expand(p),
            None => self.bounds = Some(BoundingBox3::from_point(p)),
        }
    }

    /// Exports all paths as a packed flat `f64` segment buffer `[x0, y0, z0, x1, y1, z1, ...]`
    /// ideal for WebGL / GPU / typed-array FFI transfer.
    pub fn flat_line_segments(&self) -> Vec<f64> {
        let mut out = Vec::new();
        for path in &self.paths {
            if path.points.len() < 2 {
                continue;
            }
            for win in path.points.windows(2) {
                out.extend_from_slice(&[
                    win[0].x, win[0].y, win[0].z, win[1].x, win[1].y, win[1].z,
                ]);
            }
            if path.closed && path.points.len() >= 2 {
                let first = path.points[0];
                let last = path.points[path.points.len() - 1];
                if first.distance(last) > 1e-9 {
                    out.extend_from_slice(&[last.x, last.y, last.z, first.x, first.y, first.z]);
                }
            }
        }
        out
    }

    /// Exports all triangulated mesh vertices as `[x0, y0, z0, x1, y1, z1, ...]` (`3` coords per triangle vertex).
    pub fn flat_triangle_positions(&self) -> Vec<f64> {
        let mut out = Vec::new();
        for mesh in &self.meshes {
            for tri in &mesh.indices {
                for &vi in tri {
                    if let Some(&v) = mesh.vertices.get(vi as usize) {
                        out.extend_from_slice(&[v.x, v.y, v.z]);
                    }
                }
            }
        }
        out
    }
}

/// Tessellates a [`Document`] into polylines, triangulated meshes, and text labels.
pub fn tessellate_document(doc: &Document, opts: &TessellationOptions) -> TessellatedScene {
    let mut scene = TessellatedScene::default();
    let space = if opts.paper_space {
        doc.paper_space()
    } else {
        doc.model_space()
    };
    for entity in space.entities() {
        tessellate_entity_recursive(doc, entity, Mat4::IDENTITY, None, opts, 0, &mut scene);
    }
    scene
}

fn is_layer_visible(doc: &Document, layer_name: &str) -> bool {
    doc.layers
        .get_by_name(layer_name)
        .is_none_or(|l| l.is_on && !l.is_frozen)
}

fn tessellate_entity_recursive(
    doc: &Document,
    entity: &Entity,
    xform: Mat4,
    block_color: Option<&Color>,
    opts: &TessellationOptions,
    depth: usize,
    scene: &mut TessellatedScene,
) {
    if depth > 32 {
        return;
    }
    if opts.respect_visibility && (entity.common.invisible || !is_layer_visible(doc, &entity.common.layer)) {
        return;
    }

    let color = doc.resolve_entity_color(entity, block_color);
    let opacity = entity.common.transparency.opacity().unwrap_or(1.0);
    let lw_mm = doc.resolve_entity_lineweight_mm(entity);
    let handle = entity.common.handle;
    let layer = entity.common.layer.clone();

    let mut push_path = |points: Vec<Point3>, closed: bool| {
        if points.len() < 2 {
            return;
        }
        let world_pts: Vec<Point3> = points.into_iter().map(|p| xform.transform_point(p)).collect();
        for &p in &world_pts {
            scene.push_point_bound(p);
        }
        scene.paths.push(TessellatedPath {
            handle,
            layer: layer.clone(),
            color,
            opacity,
            lineweight_mm: lw_mm,
            closed,
            points: world_pts,
        });
    };

    match &entity.kind {
        EntityKind::Point(p) => {
            let wp = xform.transform_point(p.position);
            scene.push_point_bound(wp);
            scene.points.push((wp, color, layer, handle));
        }
        EntityKind::Line(l) => {
            push_path(vec![l.start, l.end], false);
        }
        EntityKind::Circle(c) => {
            let ocs = Ocs::from_normal(c.extrusion);
            let pts: Vec<Point3> = tessellate_circle_points(c, opts.curve_segments)
                .into_iter()
                .map(|p| ocs.ocs_to_wcs(p))
                .collect();
            push_path(pts, true);
        }
        EntityKind::Arc(a) => {
            let ocs = Ocs::from_normal(a.extrusion);
            let pts: Vec<Point3> = tessellate_arc_points(a, opts.curve_segments)
                .into_iter()
                .map(|p| ocs.ocs_to_wcs(p))
                .collect();
            push_path(pts, false);
        }
        EntityKind::Ellipse(e) => {
            let closed = (e.end_param - e.start_param).abs() >= TAU - 1e-6;
            let pts = tessellate_ellipse_points(e, opts.curve_segments);
            push_path(pts, closed);
        }
        EntityKind::Ray(r) => {
            push_path(vec![r.base_point, r.base_point + r.direction.normalized_or_z() * 100.0], false);
        }
        EntityKind::XLine(x) => {
            let d = x.direction.normalized_or_z() * 100.0;
            push_path(vec![x.base_point - d, x.base_point + d], false);
        }
        EntityKind::LwPolyline(lp) => {
            let ocs = Ocs::from_normal(lp.extrusion);
            let pts: Vec<Point3> = tessellate_lwpolyline(lp, opts.curve_segments / 2)
                .into_iter()
                .map(|p| ocs.ocs_to_wcs(Point3::new(p.x, p.y, lp.elevation)))
                .collect();
            push_path(pts, lp.is_closed());
        }
        EntityKind::Polyline2D(p2) => {
            let ocs = Ocs::from_normal(p2.extrusion);
            let pts: Vec<Point3> = tessellate_polyline2d(p2, opts.curve_segments / 2)
                .into_iter()
                .map(|p| ocs.ocs_to_wcs(Point3::new(p.x, p.y, p2.elevation)))
                .collect();
            push_path(pts, p2.is_closed());
        }
        EntityKind::Polyline3D(p3) => {
            push_path(p3.vertices.clone(), p3.is_closed());
        }
        EntityKind::Spline(sp) => {
            let pts = tessellate_spline(sp, opts.spline_samples_per_span);
            push_path(pts, sp.is_closed());
        }
        EntityKind::Solid(s) => {
            let ocs = Ocs::from_normal(s.extrusion);
            let c: Vec<Point3> = s
                .corners
                .iter()
                .map(|p| xform.transform_point(ocs.ocs_to_wcs(Point3::new(p.x, p.y, s.elevation))))
                .collect();
            for &p in &c {
                scene.push_point_bound(p);
            }
            // DXF SOLID / TRACE vertex order is zig-zag: 0, 1, 2, 3 -> triangles (0,1,2) & (1,2,3)
            let indices = if c[2].distance(c[3]) < 1e-9 {
                vec![[0, 1, 2]]
            } else {
                vec![[0, 1, 2], [1, 3, 2]]
            };
            scene.meshes.push(TessellatedMesh {
                handle,
                layer,
                color,
                opacity,
                vertices: c,
                indices,
            });
        }
        EntityKind::Trace(t) => {
            let ocs = Ocs::from_normal(t.extrusion);
            let c: Vec<Point3> = t
                .corners
                .iter()
                .map(|p| xform.transform_point(ocs.ocs_to_wcs(Point3::new(p.x, p.y, t.elevation))))
                .collect();
            for &p in &c {
                scene.push_point_bound(p);
            }
            scene.meshes.push(TessellatedMesh {
                handle,
                layer,
                color,
                opacity,
                vertices: c,
                indices: vec![[0, 1, 2], [1, 3, 2]],
            });
        }
        EntityKind::Face3D(f) => {
            let c: Vec<Point3> = f.corners.iter().map(|&p| xform.transform_point(p)).collect();
            for &p in &c {
                scene.push_point_bound(p);
            }
            let indices = if c[2].distance(c[3]) < 1e-9 {
                vec![[0, 1, 2]]
            } else {
                vec![[0, 1, 2], [0, 2, 3]]
            };
            scene.meshes.push(TessellatedMesh {
                handle,
                layer,
                color,
                opacity,
                vertices: c,
                indices,
            });
        }
        EntityKind::PolyfaceMesh(pf) => {
            let verts: Vec<Point3> = pf.vertices.iter().map(|&p| xform.transform_point(p)).collect();
            for &p in &verts {
                scene.push_point_bound(p);
            }
            let mut indices = Vec::new();
            for face in &pf.faces {
                let idxs: Vec<u32> = face
                    .indices
                    .iter()
                    .filter(|&&i| i != 0)
                    .map(|&i| i.unsigned_abs() - 1)
                    .collect();
                if idxs.len() >= 3 {
                    indices.push([idxs[0], idxs[1], idxs[2]]);
                }
                if idxs.len() >= 4 {
                    indices.push([idxs[0], idxs[2], idxs[3]]);
                }
            }
            if !indices.is_empty() {
                scene.meshes.push(TessellatedMesh {
                    handle,
                    layer,
                    color,
                    opacity,
                    vertices: verts,
                    indices,
                });
            }
        }
        EntityKind::PolygonMesh(pm) => {
            let m = pm.m_count as usize;
            let n = pm.n_count as usize;
            if m >= 2 && n >= 2 && pm.vertices.len() >= m * n {
                let verts: Vec<Point3> = pm.vertices.iter().map(|&p| xform.transform_point(p)).collect();
                for &p in &verts {
                    scene.push_point_bound(p);
                }
                let mut indices = Vec::new();
                for r in 0..(m - 1) {
                    for c in 0..(n - 1) {
                        let a = (r * n + c) as u32;
                        let b = (r * n + c + 1) as u32;
                        let d = ((r + 1) * n + c) as u32;
                        let e = ((r + 1) * n + c + 1) as u32;
                        indices.push([a, b, e]);
                        indices.push([a, e, d]);
                    }
                }
                scene.meshes.push(TessellatedMesh {
                    handle,
                    layer,
                    color,
                    opacity,
                    vertices: verts,
                    indices,
                });
            }
        }
        EntityKind::Mesh(mesh) => {
            let verts: Vec<Point3> = mesh.vertices.iter().map(|&p| xform.transform_point(p)).collect();
            for &p in &verts {
                scene.push_point_bound(p);
            }
            let mut indices = Vec::new();
            for face in &mesh.faces {
                for i in 1..(face.len().saturating_sub(1)) {
                    indices.push([face[0], face[i], face[i + 1]]);
                }
            }
            if !indices.is_empty() {
                scene.meshes.push(TessellatedMesh {
                    handle,
                    layer,
                    color,
                    opacity,
                    vertices: verts,
                    indices,
                });
            }
        }
        EntityKind::Hatch(h) => {
            let ocs = Ocs::from_normal(h.extrusion);
            let mut rings2d = Vec::new();
            for lp in &h.loops {
                let r2 = tessellate_hatch_loop(lp, opts.curve_segments / 2);
                if r2.len() >= 3 {
                    let ring3d: Vec<Point3> = r2
                        .iter()
                        .map(|p| ocs.ocs_to_wcs(Point3::new(p.x, p.y, h.elevation)))
                        .collect();
                    push_path(ring3d, true);
                    rings2d.push(r2);
                }
            }
            if h.is_solid && !rings2d.is_empty() {
                let (pts2, tris) = triangulate_polygon_with_holes(&rings2d);
                if !tris.is_empty() {
                    let verts: Vec<Point3> = pts2
                        .into_iter()
                        .map(|p| xform.transform_point(ocs.ocs_to_wcs(Point3::new(p.x, p.y, h.elevation))))
                        .collect();
                    scene.meshes.push(TessellatedMesh {
                        handle,
                        layer,
                        color,
                        opacity,
                        vertices: verts,
                        indices: tris,
                    });
                }
            }
        }
        EntityKind::Text(t) => {
            let ocs = Ocs::from_normal(t.extrusion);
            let wp = xform.transform_point(ocs.ocs_to_wcs(t.insertion_point));
            scene.push_point_bound(wp);
            scene.texts.push(TessellatedText {
                handle,
                layer,
                color,
                position: wp,
                text: t.value.clone(),
                height: t.height,
                rotation: t.rotation,
            });
        }
        EntityKind::MText(m) => {
            let wp = xform.transform_point(m.insertion_point);
            scene.push_point_bound(wp);
            scene.texts.push(TessellatedText {
                handle,
                layer,
                color,
                position: wp,
                text: strip_mtext_formatting(&m.value),
                height: m.text_height,
                rotation: m.x_axis_dir.y.atan2(m.x_axis_dir.x),
            });
        }
        EntityKind::Insert(ins) => {
            if !opts.expand_inserts {
                return;
            }
            let effective_block_color = match &entity.common.color {
                Color::ByBlock => block_color,
                other => Some(other),
            };
            if let Some(blk) = doc
                .blocks
                .get(ins.block_handle)
                .or_else(|| doc.blocks.get_by_name(&ins.block_name))
            {
                for mat in insert_grid_matrices(ins, blk.origin) {
                    let combined = xform * mat;
                    for &child_h in &blk.entity_handles {
                        if let Some(child) = doc.entity(child_h) {
                            tessellate_entity_recursive(
                                doc,
                                child,
                                combined,
                                effective_block_color,
                                opts,
                                depth + 1,
                                scene,
                            );
                        }
                    }
                }
            }
        }
        EntityKind::Leader(l) => {
            push_path(l.vertices.clone(), false);
        }
        EntityKind::MLine(ml) => {
            let pts: Vec<Point3> = ml.vertices.iter().map(|v| v.position).collect();
            push_path(pts, (ml.flags & 2) != 0);
        }
        _ => {}
    }
}

/// Samples a [`CircleEntity`] in OCS coordinates.
pub fn tessellate_circle_points(circle: &CircleEntity, segments: usize) -> Vec<Point3> {
    let n = segments.max(8);
    let mut pts = Vec::with_capacity(n);
    for i in 0..n {
        let ang = (i as f64) * TAU / (n as f64);
        pts.push(Point3::new(
            circle.center.x + circle.radius * ang.cos(),
            circle.center.y + circle.radius * ang.sin(),
            circle.center.z,
        ));
    }
    pts
}

/// Samples an [`ArcEntity`] in OCS coordinates.
pub fn tessellate_arc_points(arc: &ArcEntity, segments_per_circle: usize) -> Vec<Point3> {
    let mut sweep = arc.end_angle - arc.start_angle;
    while sweep <= 0.0 {
        sweep += TAU;
    }
    if sweep > TAU {
        sweep %= TAU;
        if sweep < 1e-9 {
            sweep = TAU;
        }
    }
    let steps = ((segments_per_circle.max(8) as f64) * sweep / TAU).ceil().max(2.0) as usize;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let ang = arc.start_angle + sweep * (i as f64) / (steps as f64);
        pts.push(Point3::new(
            arc.center.x + arc.radius * ang.cos(),
            arc.center.y + arc.radius * ang.sin(),
            arc.center.z,
        ));
    }
    pts
}

/// Samples an [`EllipseEntity`] in WCS coordinates.
pub fn tessellate_ellipse_points(ellipse: &EllipseEntity, segments_per_circle: usize) -> Vec<Point3> {
    let normal = ellipse.extrusion.normalized_or_z();
    let minor = normal.cross(ellipse.major_axis) * ellipse.minor_ratio;
    let mut sweep = ellipse.end_param - ellipse.start_param;
    while sweep <= 0.0 {
        sweep += TAU;
    }
    let steps = ((segments_per_circle.max(8) as f64) * sweep / TAU).ceil().max(2.0) as usize;
    let closed = (sweep - TAU).abs() < 1e-6;
    let count = if closed { steps } else { steps + 1 };
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let t = ellipse.start_param + sweep * (i as f64) / (steps as f64);
        pts.push(ellipse.center + ellipse.major_axis * t.cos() + minor * t.sin());
    }
    pts
}

/// Tessellates a bulged segment list `(x, y, bulge)` into 2D points.
fn tessellate_bulged_2d(
    pts: impl Iterator<Item = (f64, f64, f64)> + Clone,
    closed: bool,
    arc_segments: usize,
) -> Vec<Point2> {
    let raw: Vec<(f64, f64, f64)> = pts.collect();
    let n = raw.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![Point2::new(raw[0].0, raw[0].1)];
    }
    let mut out = Vec::with_capacity(n);
    let seg_count = if closed { n } else { n - 1 };
    for i in 0..seg_count {
        let a = raw[i];
        let b = raw[(i + 1) % n];
        let p1 = Point2::new(a.0, a.1);
        let p2 = Point2::new(b.0, b.1);
        out.push(p1);
        if a.2.abs() > 1e-9 && p1.distance(p2) > 1e-12 {
            let (center, radius, _, _) = bulge_to_arc_params(p1, p2, a.2);
            let sweep = 4.0 * a.2.atan();
            let a_start = (p1.y - center.y).atan2(p1.x - center.x);
            let steps = ((arc_segments.max(8) as f64) * sweep.abs() / PI)
                .ceil()
                .max(2.0) as usize;
            for s in 1..steps {
                let ang = a_start + sweep * (s as f64) / (steps as f64);
                out.push(Point2::new(
                    center.x + radius * ang.cos(),
                    center.y + radius * ang.sin(),
                ));
            }
        }
    }
    if !closed {
        let last = raw[n - 1];
        out.push(Point2::new(last.0, last.1));
    }
    out
}

/// Samples an `LWPOLYLINE` into 2D OCS points, expanding bulge arcs.
pub fn tessellate_lwpolyline(lp: &LwPolylineEntity, arc_segments: usize) -> Vec<Point2> {
    tessellate_bulged_2d(
        lp.vertices.iter().map(|v| (v.x, v.y, v.bulge)),
        lp.is_closed(),
        arc_segments,
    )
}

/// Samples a 2D `POLYLINE` into 2D OCS points, expanding bulge arcs.
pub fn tessellate_polyline2d(p2: &Polyline2DEntity, arc_segments: usize) -> Vec<Point2> {
    tessellate_bulged_2d(
        p2.vertices.iter().map(|v| (v.position.x, v.position.y, v.bulge)),
        p2.is_closed(),
        arc_segments,
    )
}

/// Samples a `HATCH` boundary loop into a 2D OCS ring.
pub fn tessellate_hatch_loop(loop_path: &HatchBoundaryLoop, arc_segments: usize) -> Vec<Point2> {
    if !loop_path.polyline_vertices.is_empty() {
        return tessellate_bulged_2d(
            loop_path.polyline_vertices.iter().map(|v| (v.x, v.y, v.bulge)),
            loop_path.polyline_closed,
            arc_segments,
        );
    }
    let mut pts = Vec::new();
    for edge in &loop_path.edges {
        match edge {
            HatchEdge::Line { start, end } => {
                if pts.last().is_none_or(|p: &Point2| p.distance(*start) > 1e-6) {
                    pts.push(*start);
                }
                pts.push(*end);
            }
            HatchEdge::Arc {
                center,
                radius,
                start_angle,
                end_angle,
                ccw,
            } => {
                let mut sweep = if *ccw {
                    end_angle - start_angle
                } else {
                    start_angle - end_angle
                };
                while sweep <= 0.0 {
                    sweep += TAU;
                }
                let dir = if *ccw { 1.0 } else { -1.0 };
                let steps = ((arc_segments.max(8) as f64) * sweep / PI).ceil().max(2.0) as usize;
                for i in 0..=steps {
                    let ang = start_angle + dir * sweep * (i as f64) / (steps as f64);
                    let pt = Point2::new(center.x + radius * ang.cos(), center.y + radius * ang.sin());
                    if i > 0 || pts.last().is_none_or(|p| p.distance(pt) > 1e-6) {
                        pts.push(pt);
                    }
                }
            }
            HatchEdge::Ellipse {
                center,
                major_axis,
                minor_ratio,
                start_angle,
                end_angle,
                ccw,
            } => {
                let minor = Point2::new(-major_axis.y * minor_ratio, major_axis.x * minor_ratio);
                let mut sweep = if *ccw {
                    end_angle - start_angle
                } else {
                    start_angle - end_angle
                };
                while sweep <= 0.0 {
                    sweep += TAU;
                }
                let dir = if *ccw { 1.0 } else { -1.0 };
                let steps = ((arc_segments.max(8) as f64) * sweep / PI).ceil().max(4.0) as usize;
                for i in 0..=steps {
                    let t = start_angle + dir * sweep * (i as f64) / (steps as f64);
                    let pt = Point2::new(
                        center.x + major_axis.x * t.cos() + minor.x * t.sin(),
                        center.y + major_axis.y * t.cos() + minor.y * t.sin(),
                    );
                    if i > 0 || pts.last().is_none_or(|p| p.distance(pt) > 1e-6) {
                        pts.push(pt);
                    }
                }
            }
            HatchEdge::Spline {
                degree,
                knots,
                control_points,
                weights,
                fit_points,
                ..
            } => {
                let sp = SplineEntity {
                    degree: *degree,
                    knots: knots.clone(),
                    control_points: control_points.iter().map(|p| p.to_3d(0.0)).collect(),
                    weights: weights.clone(),
                    fit_points: fit_points.iter().map(|p| p.to_3d(0.0)).collect(),
                    ..Default::default()
                };
                for p in tessellate_spline(&sp, arc_segments.max(6)) {
                    pts.push(p.xy());
                }
            }
        }
    }
    if pts.len() >= 2 && pts.first().unwrap().distance(*pts.last().unwrap()) < 1e-6 {
        pts.pop();
    }
    pts
}

/// Evaluates a rational or non-rational B-spline [`SplineEntity`], falling back to
/// smooth Catmull-Rom interpolation through `fit_points` when only fit points are stored.
pub fn tessellate_spline(spline: &SplineEntity, samples_per_span: usize) -> Vec<Point3> {
    let n = spline.control_points.len();
    let p = spline.degree.max(1) as usize;
    if n > p && spline.knots.len() > n + p {
        let knots = &spline.knots;
        let t_min = knots[p];
        let t_max = knots[n];
        if (t_max - t_min).abs() < 1e-14 {
            return spline.control_points.clone();
        }
        let span_count = (n - p).max(1);
        let total_samples = (span_count * samples_per_span.max(4)).min(4096);
        let has_weights = spline.weights.len() == n;
        let mut out = Vec::with_capacity(total_samples + 1);
        for i in 0..=total_samples {
            let u = t_min + (t_max - t_min) * (i as f64) / (total_samples as f64);
            let u_clamped = if i == total_samples { t_max - 1e-12 } else { u };
            out.push(de_boor_eval(
                p,
                knots,
                &spline.control_points,
                if has_weights { Some(&spline.weights) } else { None },
                u_clamped.clamp(t_min, t_max),
            ));
        }
        return out;
    }

    if spline.fit_points.len() >= 2 {
        return evaluate_catmull_rom(&spline.fit_points, spline.is_closed(), samples_per_span.max(6));
    }
    spline.control_points.clone()
}

fn de_boor_eval(
    degree: usize,
    knots: &[f64],
    ctrl: &[Point3],
    weights: Option<&[f64]>,
    u: f64,
) -> Point3 {
    let n = ctrl.len();
    // Find knot span k such that knots[k] <= u < knots[k+1]
    let mut k = degree;
    for i in degree..n {
        if u >= knots[i] && (i + 1 >= knots.len() || u < knots[i + 1]) {
            k = i;
            break;
        }
    }
    k = k.min(n - 1);

    // Homogeneous weighted points [w*x, w*y, w*z, w]
    let mut d: Vec<[f64; 4]> = (0..=degree)
        .map(|j| {
            let idx = (k + j).saturating_sub(degree).min(n - 1);
            let w = weights.map(|ws| ws[idx]).unwrap_or(1.0);
            let pt = ctrl[idx];
            [pt.x * w, pt.y * w, pt.z * w, w]
        })
        .collect();

    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let i_idx = (k + j).saturating_sub(degree);
            let left = knots[i_idx];
            let right = knots.get(i_idx + degree + 1 - r).copied().unwrap_or(left);
            let denom = right - left;
            let alpha = if denom.abs() > 1e-14 {
                (u - left) / denom
            } else {
                0.0
            };
            for c in 0..4 {
                d[j][c] = (1.0 - alpha) * d[j - 1][c] + alpha * d[j][c];
            }
        }
    }

    let h = d[degree];
    let w = if h[3].abs() > 1e-14 { h[3] } else { 1.0 };
    Point3::new(h[0] / w, h[1] / w, h[2] / w)
}

fn evaluate_catmull_rom(pts: &[Point3], closed: bool, samples_per_seg: usize) -> Vec<Point3> {
    let n = pts.len();
    if n < 2 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(n * samples_per_seg);
    let segs = if closed { n } else { n - 1 };
    for i in 0..segs {
        let p0 = if closed {
            pts[(i + n - 1) % n]
        } else if i == 0 {
            pts[0]
        } else {
            pts[i - 1]
        };
        let p1 = pts[i];
        let p2 = pts[(i + 1) % n];
        let p3 = if closed {
            pts[(i + 2) % n]
        } else if i + 2 < n {
            pts[i + 2]
        } else {
            pts[n - 1]
        };

        let steps = samples_per_seg.max(4);
        for s in 0..steps {
            let t = (s as f64) / (steps as f64);
            let t2 = t * t;
            let t3 = t2 * t;
            let x = 0.5
                * ((2.0 * p1.x)
                    + (-p0.x + p2.x) * t
                    + (2.0 * p0.x - 5.0 * p1.x + 4.0 * p2.x - p3.x) * t2
                    + (-p0.x + 3.0 * p1.x - 3.0 * p2.x + p3.x) * t3);
            let y = 0.5
                * ((2.0 * p1.y)
                    + (-p0.y + p2.y) * t
                    + (2.0 * p0.y - 5.0 * p1.y + 4.0 * p2.y - p3.y) * t2
                    + (-p0.y + 3.0 * p1.y - 3.0 * p2.y + p3.y) * t3);
            let z = 0.5
                * ((2.0 * p1.z)
                    + (-p0.z + p2.z) * t
                    + (2.0 * p0.z - 5.0 * p1.z + 4.0 * p2.z - p3.z) * t2
                    + (-p0.z + 3.0 * p1.z - 3.0 * p2.z + p3.z) * t3);
            out.push(Point3::new(x, y, z));
        }
    }
    if !closed {
        out.push(pts[n - 1]);
    }
    out
}

/// Triangulates one or more 2D closed loops (supporting outer islands + nested holes)
/// via mutually-visible hole bridging and ear-clipping.
pub fn triangulate_polygon_with_holes(loops: &[Vec<Point2>]) -> (Vec<Point2>, Vec<[u32; 3]>) {
    if loops.is_empty() {
        return (Vec::new(), Vec::new());
    }

    // Separate and classify loops by nesting parity (even nesting = solid outer ring, odd = hole)
    let mut cleaned: Vec<Vec<Point2>> = loops
        .iter()
        .map(|l| deduplicate_ring(l))
        .filter(|l| l.len() >= 3)
        .collect();
    if cleaned.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let mut depth = vec![0usize; cleaned.len()];
    for i in 0..cleaned.len() {
        let probe = cleaned[i][0];
        for (j, other) in cleaned.iter().enumerate() {
            if i != j && point_in_polygon(probe, other) {
                depth[i] += 1;
            }
        }
    }

    let mut all_verts = Vec::new();
    let mut all_tris = Vec::new();

    // Pair each outer boundary (even depth) with its direct child holes (depth + 1)
    for outer_idx in 0..cleaned.len() {
        if depth[outer_idx] % 2 != 0 {
            continue;
        }
        let mut outer = cleaned[outer_idx].clone();
        ensure_ccw(&mut outer, true);

        let mut holes: Vec<Vec<Point2>> = Vec::new();
        for hole_idx in 0..cleaned.len() {
            if depth[hole_idx] == depth[outer_idx] + 1
                && point_in_polygon(cleaned[hole_idx][0], &outer)
            {
                let mut h = cleaned[hole_idx].clone();
                ensure_ccw(&mut h, false);
                holes.push(h);
            }
        }

        // Bridge holes ordered from rightmost max-X downward so earlier bridges don't cross later ones
        holes.sort_by(|a, b| {
            let max_xa = a.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
            let max_xb = b.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
            max_xb.total_cmp(&max_xa)
        });

        for hole in holes {
            outer = bridge_hole_to_outer(&outer, &hole);
        }

        let base = all_verts.len() as u32;
        let tris = ear_clip_polygon(&outer);
        all_verts.extend(outer);
        for tri in tris {
            all_tris.push([base + tri[0], base + tri[1], base + tri[2]]);
        }
    }

    // Consume unused mutable binding warning cleanly
    cleaned.clear();
    (all_verts, all_tris)
}

fn deduplicate_ring(ring: &[Point2]) -> Vec<Point2> {
    let mut out: Vec<Point2> = Vec::with_capacity(ring.len());
    for &p in ring {
        if out.last().is_none_or(|prev| prev.distance(p) > 1e-8) {
            out.push(p);
        }
    }
    if out.len() >= 2 && out.first().unwrap().distance(*out.last().unwrap()) < 1e-8 {
        out.pop();
    }
    out
}

fn signed_area(ring: &[Point2]) -> f64 {
    let n = ring.len();
    let mut a = 0.0;
    for i in 0..n {
        let p = ring[i];
        let q = ring[(i + 1) % n];
        a += p.x * q.y - q.x * p.y;
    }
    a * 0.5
}

fn ensure_ccw(ring: &mut [Point2], ccw: bool) {
    let sa = signed_area(ring);
    if (ccw && sa < 0.0) || (!ccw && sa > 0.0) {
        ring.reverse();
    }
}

fn point_in_polygon(p: Point2, poly: &[Point2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let a = poly[i];
        let b = poly[j];
        if ((a.y > p.y) != (b.y > p.y))
            && (p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y + 1e-30) + a.x)
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn bridge_hole_to_outer(outer: &[Point2], hole: &[Point2]) -> Vec<Point2> {
    // 1. Find vertex M of hole with maximum X
    let mut hole_idx = 0usize;
    for (i, p) in hole.iter().enumerate() {
        if p.x > hole[hole_idx].x {
            hole_idx = i;
        }
    }
    let m = hole[hole_idx];

    // 2. Ray cast +X from M against outer edges to find closest visible intersection I
    let mut best_t = f64::INFINITY;
    let mut best_edge = 0usize;
    let mut inter_pt = m;
    let on = outer.len();
    for i in 0..on {
        let a = outer[i];
        let b = outer[(i + 1) % on];
        if (a.y <= m.y && b.y > m.y) || (b.y <= m.y && a.y > m.y) {
            let t = (m.y - a.y) / (b.y - a.y);
            let ix = a.x + t * (b.x - a.x);
            if ix >= m.x && (ix - m.x) < best_t {
                best_t = ix - m.x;
                best_edge = i;
                inter_pt = Point2::new(ix, m.y);
            }
        }
    }

    if !best_t.is_finite() {
        // Fallback: closest outer vertex
        let mut closest_i = 0usize;
        let mut best_d = f64::INFINITY;
        for (i, &p) in outer.iter().enumerate() {
            let d = p.distance(m);
            if d < best_d {
                best_d = d;
                closest_i = i;
            }
        }
        return splice_rings(outer, closest_i, hole, hole_idx);
    }

    let a = outer[best_edge];
    let b = outer[(best_edge + 1) % on];
    let p_cand = if a.x >= b.x { best_edge } else { (best_edge + 1) % on };

    // Verify no outer reflex vertex inside triangle (M, I, P)
    let mut outer_idx = p_cand;
    let p_pt = outer[p_cand];
    let mut min_ang = f64::INFINITY;
    for (i, &v) in outer.iter().enumerate() {
        if i == p_cand {
            continue;
        }
        if point_in_triangle(v, m, inter_pt, p_pt) {
            let ang = ((v.y - m.y).atan2(v.x - m.x)).abs();
            if ang < min_ang {
                min_ang = ang;
                outer_idx = i;
            }
        }
    }

    splice_rings(outer, outer_idx, hole, hole_idx)
}

fn splice_rings(outer: &[Point2], outer_idx: usize, hole: &[Point2], hole_idx: usize) -> Vec<Point2> {
    let mut merged = Vec::with_capacity(outer.len() + hole.len() + 2);
    for (i, &p) in outer.iter().enumerate() {
        merged.push(p);
        if i == outer_idx {
            for k in 0..hole.len() {
                merged.push(hole[(hole_idx + k) % hole.len()]);
            }
            merged.push(hole[hole_idx]);
            merged.push(outer[outer_idx]);
        }
    }
    merged
}

fn ear_clip_polygon(pts: &[Point2]) -> Vec<[u32; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let mut active: Vec<u32> = (0..n as u32).collect();
    let mut tris = Vec::with_capacity(n.saturating_sub(2));
    let mut guard = 0usize;
    let max_iters = n * n * 2;

    while active.len() > 3 && guard < max_iters {
        guard += 1;
        let len = active.len();
        let mut clipped = false;

        for i in 0..len {
            let prev = active[(i + len - 1) % len] as usize;
            let curr = active[i] as usize;
            let next = active[(i + 1) % len] as usize;

            let a = pts[prev];
            let b = pts[curr];
            let c = pts[next];

            // Must be strictly convex (CCW positive cross) or non-degenerate
            if cross_2d(a, b, c) <= 1e-12 {
                continue;
            }

            let mut contains_other = false;
            for &idx in &active {
                let ui = idx as usize;
                if ui == prev || ui == curr || ui == next {
                    continue;
                }
                let p = pts[ui];
                if p.distance(a) < 1e-9 || p.distance(b) < 1e-9 || p.distance(c) < 1e-9 {
                    continue;
                }
                if point_in_triangle(p, a, b, c) {
                    contains_other = true;
                    break;
                }
            }
            if contains_other {
                continue;
            }

            tris.push([prev as u32, curr as u32, next as u32]);
            active.remove(i);
            clipped = true;
            break;
        }

        if !clipped {
            break;
        }
    }

    if active.len() == 3 {
        tris.push([active[0], active[1], active[2]]);
    }
    tris
}

fn cross_2d(a: Point2, b: Point2, c: Point2) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn point_in_triangle(p: Point2, a: Point2, b: Point2, c: Point2) -> bool {
    let c1 = cross_2d(a, b, p);
    let c2 = cross_2d(b, c, p);
    let c3 = cross_2d(c, a, p);
    let has_neg = c1 < -1e-10 || c2 < -1e-10 || c3 < -1e-10;
    let has_pos = c1 > 1e-10 || c2 > 1e-10 || c3 > 1e-10;
    !(has_neg && has_pos)
}

/// Strips AutoCAD MTEXT formatting escape sequences (`\P`, `\f...|...;`, `\C...;`, `{`, `}`)
/// into readable plain text.
pub fn strip_mtext_formatting(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            match next {
                'P' | 'p' => {
                    out.push('\n');
                    i += 2;
                    continue;
                }
                '~' => {
                    out.push(' ');
                    i += 2;
                    continue;
                }
                '\\' | '{' | '}' => {
                    out.push(next);
                    i += 2;
                    continue;
                }
                'f' | 'F' | 'C' | 'H' | 'W' | 'T' | 'Q' | 'A' => {
                    if let Some(semi) = chars[i + 2..].iter().position(|&c| c == ';') {
                        i += 2 + semi + 1;
                        continue;
                    }
                }
                'S' => {
                    // Stacked fraction `\S1^2;` -> `1/2`
                    if let Some(semi) = chars[i + 2..].iter().position(|&c| c == ';') {
                        let frac: String = chars[i + 2..i + 2 + semi]
                            .iter()
                            .map(|&c| if c == '^' || c == '#' { '/' } else { c })
                            .collect();
                        out.push_str(&frac);
                        i += 2 + semi + 1;
                        continue;
                    }
                }
                _ => {}
            }
        } else if ch == '{' || ch == '}' {
            i += 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangulate_square_with_hole() {
        let outer = vec![
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 10.0),
            Point2::new(0.0, 10.0),
        ];
        let hole = vec![
            Point2::new(3.0, 3.0),
            Point2::new(7.0, 3.0),
            Point2::new(7.0, 7.0),
            Point2::new(3.0, 7.0),
        ];
        let (verts, tris) = triangulate_polygon_with_holes(&[outer, hole]);
        assert!(!verts.is_empty());
        assert_eq!(tris.len(), 8);
        let mut area = 0.0;
        for tri in &tris {
            let a = verts[tri[0] as usize];
            let b = verts[tri[1] as usize];
            let c = verts[tri[2] as usize];
            area += cross_2d(a, b, c).abs() * 0.5;
        }
        assert!((area - 84.0).abs() < 1e-6);
    }

    #[test]
    fn nurbs_quadratic_curve_endpoints() {
        let sp = SplineEntity {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            control_points: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(5.0, 10.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
            ],
            ..Default::default()
        };
        let pts = tessellate_spline(&sp, 10);
        assert!(pts.first().unwrap().distance(Point3::new(0.0, 0.0, 0.0)) < 1e-9);
        assert!(pts.last().unwrap().distance(Point3::new(10.0, 0.0, 0.0)) < 1e-9);
        let mid = pts[pts.len() / 2];
        assert!((mid.x - 5.0).abs() < 1e-6 && (mid.y - 5.0).abs() < 1e-6);
    }

    #[test]
    fn strip_mtext_removes_inline_codes() {
        let s = r"{\fArial|b0|i0;Hello\PWorld \S1^2;}";
        assert_eq!(strip_mtext_formatting(s), "Hello\nWorld 1/2");
    }
}
