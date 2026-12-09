//! Scene compiler resolving Paper Space layouts, multi-viewport transforms/clips,
//! layer overrides, CTB/STB pen styles, margins, and sheet-space draw commands.

use crate::ctb::{EndCapStyle, JoinStyle, PlotStyleTable};
use crate::error::{PlotError, PlotResult};
use crate::geometry::{
    collect_space_primitives, emit_entity_primitives, ordered_block_entities, WorldPrimitive,
};
use crate::paper::{Margins, Orientation, PaperSize, PlotArea, PlotOptions, PlotScale, PlotTarget};
use crust_core::entities::{Entity, EntityKind, ViewportEntity};
use crust_core::handle::Handle;
use crust_core::math::{Point2, Point3};
use crust_core::objects::CadObjectKind;
use crust_core::tessellate::{
    tessellate_circle_points, tessellate_ellipse_points, tessellate_lwpolyline,
    tessellate_polyline2d, tessellate_spline,
};
use crust_core::Document;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Metadata describing an available layout tab inside a [`Document`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutInfo {
    pub name: String,
    pub block_handle: Handle,
    pub is_model_space: bool,
    pub tab_order: i32,
    pub paper_width_mm: f64,
    pub paper_height_mm: f64,
}

/// Resolved stroke attributes for a single sheet-space vector path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeStyle {
    pub color: [u8; 3],
    pub opacity: f64,
    pub width_mm: f64,
    pub end_cap: EndCapStyle,
    pub join_style: JoinStyle,
}

/// Active clipping boundary pushed onto backend graphics state.
#[derive(Debug, Clone, PartialEq)]
pub enum ClipRegion {
    Rect {
        min_x_mm: f64,
        min_y_mm: f64,
        max_x_mm: f64,
        max_y_mm: f64,
    },
    Polygon {
        ring_mm: Vec<(f64, f64)>,
    },
}

/// Self-contained sheet-space draw instruction (`0,0` = bottom-left corner, units = mm).
#[derive(Debug, Clone, PartialEq)]
pub enum DrawCommand {
    PushClip(ClipRegion),
    PopClip,
    Polyline {
        points_mm: Vec<(f64, f64)>,
        closed: bool,
        stroke: StrokeStyle,
    },
    FillPolygon {
        rings_mm: Vec<Vec<(f64, f64)>>,
        color: [u8; 3],
        opacity: f64,
        even_odd: bool,
    },
}

/// Single resolved plotted sheet ready for any rendering backend.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotPage {
    pub name: String,
    pub width_mm: f64,
    pub height_mm: f64,
    pub background: [u8; 4],
    pub commands: Vec<DrawCommand>,
}

/// Lists Model Space and Paper Space layouts present in `doc` ordered by `tab_order`.
pub fn list_layouts(doc: &Document) -> Vec<LayoutInfo> {
    let ms_h = doc.model_space().block_handle();
    let mut layouts = Vec::new();
    for obj in doc.all_objects() {
        if let CadObjectKind::Layout(lay) = &obj.kind {
            if !lay.block_record_handle.is_null() {
                layouts.push(LayoutInfo {
                    name: lay.name.clone(),
                    block_handle: lay.block_record_handle,
                    is_model_space: lay.block_record_handle == ms_h
                        || lay.name.eq_ignore_ascii_case("Model"),
                    tab_order: lay.tab_order,
                    paper_width_mm: lay.plot_settings.paper_width,
                    paper_height_mm: lay.plot_settings.paper_height,
                });
            }
        }
    }
    if layouts.is_empty() {
        layouts.push(LayoutInfo {
            name: "Model".to_string(),
            block_handle: ms_h,
            is_model_space: true,
            tab_order: 0,
            paper_width_mm: 297.0,
            paper_height_mm: 210.0,
        });
        let ps_h = doc.paper_space().block_handle();
        if !ps_h.is_null() && ps_h != ms_h {
            layouts.push(LayoutInfo {
                name: "Layout1".to_string(),
                block_handle: ps_h,
                is_model_space: false,
                tab_order: 1,
                paper_width_mm: 297.0,
                paper_height_mm: 210.0,
            });
        }
    }
    layouts.sort_by_key(|l| l.tab_order);
    layouts
}

/// Compiles `doc` according to `options` into one or more sheet-space [`PlotPage`]s.
pub fn build_plot_pages(doc: &Document, options: &PlotOptions) -> PlotResult<Vec<PlotPage>> {
    let style_table = resolve_style_table(options)?;
    let layouts = list_layouts(doc);

    match &options.target {
        PlotTarget::ModelSpace => {
            let ms_h = doc.model_space().block_handle();
            Ok(vec![build_model_space_page(doc, ms_h, "Model", options, &style_table)])
        }
        PlotTarget::Layout(name) => {
            let found = layouts
                .iter()
                .find(|l| l.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| PlotError::LayoutNotFound(name.clone()))?;
            if found.is_model_space {
                Ok(vec![build_model_space_page(
                    doc,
                    found.block_handle,
                    &found.name,
                    options,
                    &style_table,
                )])
            } else {
                Ok(vec![build_paper_space_page(doc, found, options, &style_table)])
            }
        }
        PlotTarget::ActiveLayout => {
            if doc.header.tilemode {
                let ms_h = doc.model_space().block_handle();
                Ok(vec![build_model_space_page(doc, ms_h, "Model", options, &style_table)])
            } else if let Some(lay) = layouts.iter().find(|l| !l.is_model_space) {
                Ok(vec![build_paper_space_page(doc, lay, options, &style_table)])
            } else {
                let ms_h = doc.model_space().block_handle();
                Ok(vec![build_model_space_page(doc, ms_h, "Model", options, &style_table)])
            }
        }
        PlotTarget::AllLayouts => {
            let mut pages = Vec::new();
            for lay in &layouts {
                if lay.is_model_space {
                    pages.push(build_model_space_page(
                        doc,
                        lay.block_handle,
                        &lay.name,
                        options,
                        &style_table,
                    ));
                } else {
                    let empty = doc.blocks.get(lay.block_handle).is_none_or(|b| b.entity_handles.is_empty());
                    if !empty {
                        pages.push(build_paper_space_page(doc, lay, options, &style_table));
                    }
                }
            }
            if pages.is_empty() {
                let ms_h = doc.model_space().block_handle();
                pages.push(build_model_space_page(doc, ms_h, "Model", options, &style_table));
            }
            Ok(pages)
        }
    }
}

fn resolve_style_table(options: &PlotOptions) -> PlotResult<PlotStyleTable> {
    if let Some(tbl) = &options.plot_style_table {
        return Ok(tbl.clone());
    }
    if let Some(preset) = &options.plot_style_preset {
        return PlotStyleTable::preset(preset).ok_or_else(|| {
            PlotError::InvalidOptions(format!("unknown built-in plot style preset '{preset}'"))
        });
    }
    Ok(PlotStyleTable::acad())
}

#[derive(Clone, Copy)]
struct PaperProjection {
    area_min_x: f64,
    area_min_y: f64,
    mm_per_unit: f64,
    off_x_mm: f64,
    off_y_mm: f64,
    sheet_w_mm: f64,
    sheet_h_mm: f64,
    upside_down: bool,
}

impl PaperProjection {
    fn map_xy(self, x: f64, y: f64) -> (f64, f64) {
        let px = self.off_x_mm + (x - self.area_min_x) * self.mm_per_unit;
        let py = self.off_y_mm + (y - self.area_min_y) * self.mm_per_unit;
        if self.upside_down {
            (self.sheet_w_mm - px, self.sheet_h_mm - py)
        } else {
            (px, py)
        }
    }
}

fn compute_bounds_from_primitives(prims: &[WorldPrimitive]) -> Option<(Point2, Point2)> {
    let mut min = Point3::ZERO;
    let mut max = Point3::ZERO;
    let mut any = false;
    for p in prims {
        p.accumulate_bounds(&mut min, &mut max, &mut any);
    }
    if any {
        Some((Point2::new(min.x, min.y), Point2::new(max.x, max.y)))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_projection(
    area: PlotArea,
    doc: &Document,
    prims: &[WorldPrimitive],
    paper: PaperSize,
    orientation: Orientation,
    margins: Margins,
    scale: PlotScale,
    center_plot: bool,
    upside_down: bool,
) -> PaperProjection {
    let (area_min, area_max) = match area {
        PlotArea::Extents | PlotArea::Layout => compute_bounds_from_primitives(prims)
            .unwrap_or((Point2::new(0.0, 0.0), Point2::new(100.0, 100.0))),
        PlotArea::Limits => (doc.header.limmin, doc.header.limmax),
        PlotArea::Window { min, max } => (
            Point2::new(min.x.min(max.x), min.y.min(max.y)),
            Point2::new(min.x.max(max.x), min.y.max(max.y)),
        ),
    };
    let area_w = (area_max.x - area_min.x).abs().max(1e-6);
    let area_h = (area_max.y - area_min.y).abs().max(1e-6);

    let (base_w, base_h) = paper.dimensions_mm();
    let (sheet_w_mm, sheet_h_mm) = orientation.resolve_dimensions(base_w, base_h, area_w, area_h);
    let print_w = (sheet_w_mm - margins.left_mm - margins.right_mm).max(1.0);
    let print_h = (sheet_h_mm - margins.bottom_mm - margins.top_mm).max(1.0);
    let mm_per_unit = scale.resolve_mm_per_unit(area_w, area_h, print_w, print_h);

    let (off_x_mm, off_y_mm) = if center_plot {
        (
            margins.left_mm + (print_w - area_w * mm_per_unit) * 0.5,
            margins.bottom_mm + (print_h - area_h * mm_per_unit) * 0.5,
        )
    } else {
        (margins.left_mm, margins.bottom_mm)
    };

    PaperProjection {
        area_min_x: area_min.x,
        area_min_y: area_min.y,
        mm_per_unit,
        off_x_mm,
        off_y_mm,
        sheet_w_mm,
        sheet_h_mm,
        upside_down,
    }
}

fn build_model_space_page(
    doc: &Document,
    space_handle: Handle,
    name: &str,
    options: &PlotOptions,
    style: &PlotStyleTable,
) -> PlotPage {
    let mut prims = Vec::new();
    collect_space_primitives(doc, space_handle, options.curve_segments, None, true, &mut prims);

    let proj = compute_projection(
        options.area,
        doc,
        &prims,
        options.paper,
        options.orientation,
        options.margins,
        options.scale,
        options.center_plot,
        options.plot_upside_down,
    );

    let mut commands = Vec::new();
    emit_projected_primitives(&prims, &|x, y| proj.map_xy(x, y), options, style, &mut commands);

    PlotPage {
        name: name.to_string(),
        width_mm: proj.sheet_w_mm,
        height_mm: proj.sheet_h_mm,
        background: options.background,
        commands,
    }
}

fn build_paper_space_page(
    doc: &Document,
    layout: &LayoutInfo,
    options: &PlotOptions,
    style: &PlotStyleTable,
) -> PlotPage {
    let mut ps_prims = Vec::new();
    collect_space_primitives(
        doc,
        layout.block_handle,
        options.curve_segments,
        None,
        true,
        &mut ps_prims,
    );

    let handles = ordered_block_entities(doc, layout.block_handle);
    let viewports: Vec<(&Entity, &ViewportEntity)> = handles
        .iter()
        .filter_map(|&eh| doc.entity(eh))
        .filter_map(|ent| match &ent.kind {
            EntityKind::Viewport(vp) => Some((ent, vp)),
            _ => None,
        })
        .collect();

    // Include viewport frames in bounds computation for Paper Space fitting
    let mut bounds_prims = ps_prims.clone();
    for (ent, vp) in &viewports {
        if !ent.common.invisible && vp.width > 1e-6 && vp.height > 1e-6 && !is_overall_ps_viewport(vp, viewports.len()) {
            let hw = vp.width * 0.5;
            let hh = vp.height * 0.5;
            bounds_prims.push(WorldPrimitive::Polyline {
                points: vec![
                    Point3::new(vp.center.x - hw, vp.center.y - hh, 0.0),
                    Point3::new(vp.center.x + hw, vp.center.y + hh, 0.0),
                ],
                closed: false,
                color: [0, 0, 0],
                raw_color: None,
                opacity: 1.0,
                lineweight_mm: 0.25,
                plot_style_name: None,
            });
        }
    }

    let paper = match options.area {
        PlotArea::Layout if layout.paper_width_mm > 10.0 && layout.paper_height_mm > 10.0 => {
            PaperSize::Custom {
                width_mm: layout.paper_width_mm,
                height_mm: layout.paper_height_mm,
            }
        }
        _ => options.paper,
    };

    let proj = compute_projection(
        options.area,
        doc,
        &bounds_prims,
        paper,
        options.orientation,
        options.margins,
        options.scale,
        options.center_plot,
        options.plot_upside_down,
    );

    let mut commands = Vec::new();
    let ms_h = doc.model_space().block_handle();

    // Render active floating viewports (Model Space projected & clipped inside each viewport)
    for (idx, (ent, vp)) in viewports.iter().enumerate() {
        if ent.common.invisible || vp.width <= 1e-6 || vp.height <= 1e-6 || vp.view_height <= 1e-6 {
            continue;
        }
        if vp.status < 0 || (idx == 0 && is_overall_ps_viewport(vp, viewports.len())) {
            continue;
        }
        if !vp.clip_boundary_handle.is_null() {
            // Note: boundary entities live inside Paper Space; only clip if resolvable
        }

        let frozen: HashSet<Handle> = vp.frozen_layers.iter().copied().collect();
        let mut ms_prims = Vec::new();
        collect_space_primitives(
            doc,
            ms_h,
            options.curve_segments,
            if frozen.is_empty() { None } else { Some(&frozen) },
            true,
            &mut ms_prims,
        );

        let clip_poly_ps = resolve_viewport_clip_ring(doc, vp, options.curve_segments);
        let clip_region = if let Some(ring_ps) = clip_poly_ps.as_ref() {
            ClipRegion::Polygon {
                ring_mm: ring_ps.iter().map(|&(x, y)| proj.map_xy(x, y)).collect(),
            }
        } else {
            let (ax, ay) = proj.map_xy(vp.center.x - vp.width * 0.5, vp.center.y - vp.height * 0.5);
            let (bx, by) = proj.map_xy(vp.center.x + vp.width * 0.5, vp.center.y + vp.height * 0.5);
            ClipRegion::Rect {
                min_x_mm: ax.min(bx),
                min_y_mm: ay.min(by),
                max_x_mm: ax.max(bx),
                max_y_mm: ay.max(by),
            }
        };

        commands.push(DrawCommand::PushClip(clip_region));
        let vp_scale = vp.height / vp.view_height;
        let (sin_t, cos_t) = vp.twist_angle.sin_cos();
        let view_cx = vp.view_target.x + vp.view_center.x;
        let view_cy = vp.view_target.y + vp.view_center.y;

        let map_ms_pt = |mx: f64, my: f64| -> (f64, f64) {
            let dx = mx - view_cx;
            let dy = my - view_cy;
            let rx = dx * cos_t - dy * sin_t;
            let ry = dx * sin_t + dy * cos_t;
            let ps_x = vp.center.x + rx * vp_scale;
            let ps_y = vp.center.y + ry * vp_scale;
            proj.map_xy(ps_x, ps_y)
        };

        emit_projected_primitives(&ms_prims, &map_ms_pt, options, style, &mut commands);
        commands.push(DrawCommand::PopClip);

        if options.show_viewport_borders {
            let rgb = doc.resolve_entity_color(ent, None);
            let pen = style.resolve(
                rgb,
                Some(&ent.common.color),
                doc.resolve_entity_lineweight_mm(ent),
                None,
                [options.background[0], options.background[1], options.background[2]],
                options.plot_lineweights,
                options.lineweight_scale,
                options.default_lineweight_mm,
            );
            let ring_mm = if let Some(ring_ps) = clip_poly_ps {
                ring_ps.into_iter().map(|(x, y)| proj.map_xy(x, y)).collect()
            } else {
                let hw = vp.width * 0.5;
                let hh = vp.height * 0.5;
                vec![
                    proj.map_xy(vp.center.x - hw, vp.center.y - hh),
                    proj.map_xy(vp.center.x + hw, vp.center.y - hh),
                    proj.map_xy(vp.center.x + hw, vp.center.y + hh),
                    proj.map_xy(vp.center.x - hw, vp.center.y + hh),
                ]
            };
            commands.push(DrawCommand::Polyline {
                points_mm: ring_mm,
                closed: true,
                stroke: StrokeStyle {
                    color: pen.color,
                    opacity: 1.0,
                    width_mm: pen.width_mm,
                    end_cap: pen.end_cap,
                    join_style: pen.join_style,
                },
            });
        }
    }

    // Paper Space entities (title block, border, annotations) rendered on top
    emit_projected_primitives(&ps_prims, &|x, y| proj.map_xy(x, y), options, style, &mut commands);

    PlotPage {
        name: layout.name.clone(),
        width_mm: proj.sheet_w_mm,
        height_mm: proj.sheet_h_mm,
        background: options.background,
        commands,
    }
}

fn is_overall_ps_viewport(vp: &ViewportEntity, total_vps: usize) -> bool {
    if vp.id == 1 {
        return true;
    }
    vp.id == 0
        && total_vps > 1
        && vp.frozen_layers.is_empty()
        && vp.clip_boundary_handle.is_null()
        && vp.view_target == Point3::ZERO
        && (vp.height - vp.view_height).abs() < 1e-2
        && vp.center.xy().distance(vp.view_center) < 1e-2
}

fn resolve_viewport_clip_ring(
    doc: &Document,
    vp: &ViewportEntity,
    curve_segments: usize,
) -> Option<Vec<(f64, f64)>> {
    if vp.clip_boundary_handle.is_null() {
        return None;
    }
    let ent = doc.entity(vp.clip_boundary_handle)?;
    let ring: Vec<(f64, f64)> = match &ent.kind {
        EntityKind::LwPolyline(lp) => tessellate_lwpolyline(lp, curve_segments)
            .into_iter()
            .map(|p| (p.x, p.y))
            .collect(),
        EntityKind::Polyline2D(p2) => tessellate_polyline2d(p2, curve_segments)
            .into_iter()
            .map(|p| (p.x, p.y))
            .collect(),
        EntityKind::Circle(c) => tessellate_circle_points(c, curve_segments)
            .into_iter()
            .map(|p| (p.x, p.y))
            .collect(),
        EntityKind::Ellipse(e) => tessellate_ellipse_points(e, curve_segments)
            .into_iter()
            .map(|p| (p.x, p.y))
            .collect(),
        EntityKind::Spline(sp) => tessellate_spline(sp, (curve_segments / 4).max(8))
            .into_iter()
            .map(|p| (p.x, p.y))
            .collect(),
        _ => return None,
    };
    if ring.len() >= 3 {
        Some(ring)
    } else {
        None
    }
}

fn emit_projected_primitives<F>(
    prims: &[WorldPrimitive],
    map_xy: &F,
    options: &PlotOptions,
    style: &PlotStyleTable,
    commands: &mut Vec<DrawCommand>,
) where
    F: Fn(f64, f64) -> (f64, f64),
{
    let bg_rgb = [options.background[0], options.background[1], options.background[2]];
    let bg_alpha = if options.plot_transparency {
        f64::from(options.background[3]) / 255.0
    } else {
        1.0
    };

    for prim in prims {
        match prim {
            WorldPrimitive::Polyline {
                points,
                closed,
                color,
                raw_color,
                opacity,
                lineweight_mm,
                plot_style_name,
            } => {
                let pen = style.resolve(
                    *color,
                    raw_color.as_ref(),
                    *lineweight_mm,
                    plot_style_name.as_deref(),
                    bg_rgb,
                    options.plot_lineweights,
                    options.lineweight_scale,
                    options.default_lineweight_mm,
                );
                let eff_op = if options.plot_transparency {
                    (*opacity).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let pts_mm: Vec<(f64, f64)> = points.iter().map(|p| map_xy(p.x, p.y)).collect();
                commands.push(DrawCommand::Polyline {
                    points_mm: pts_mm,
                    closed: *closed,
                    stroke: StrokeStyle {
                        color: pen.color,
                        opacity: eff_op,
                        width_mm: pen.width_mm,
                        end_cap: pen.end_cap,
                        join_style: pen.join_style,
                    },
                });
            }
            WorldPrimitive::FillPolygon {
                rings,
                color,
                raw_color,
                opacity,
                plot_style_name,
                even_odd,
            } => {
                let pen = style.resolve(
                    *color,
                    raw_color.as_ref(),
                    options.default_lineweight_mm,
                    plot_style_name.as_deref(),
                    bg_rgb,
                    options.plot_lineweights,
                    options.lineweight_scale,
                    options.default_lineweight_mm,
                );
                let eff_op = if options.plot_transparency {
                    (*opacity).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let rings_mm: Vec<Vec<(f64, f64)>> = rings
                    .iter()
                    .map(|r| r.iter().map(|p| map_xy(p.x, p.y)).collect())
                    .collect();
                commands.push(DrawCommand::FillPolygon {
                    rings_mm,
                    color: pen.color,
                    opacity: eff_op,
                    even_odd: *even_odd,
                });
            }
            WorldPrimitive::WipeoutPolygon {
                ring,
                draw_border,
                border_color,
                border_lw_mm,
            } => {
                let ring_mm: Vec<(f64, f64)> = ring.iter().map(|p| map_xy(p.x, p.y)).collect();
                commands.push(DrawCommand::FillPolygon {
                    rings_mm: vec![ring_mm.clone()],
                    color: bg_rgb,
                    opacity: bg_alpha.max(1.0),
                    even_odd: true,
                });
                if *draw_border {
                    let pen = style.resolve(
                        *border_color,
                        None,
                        *border_lw_mm,
                        None,
                        bg_rgb,
                        options.plot_lineweights,
                        options.lineweight_scale,
                        options.default_lineweight_mm,
                    );
                    commands.push(DrawCommand::Polyline {
                        points_mm: ring_mm,
                        closed: true,
                        stroke: StrokeStyle {
                            color: pen.color,
                            opacity: 1.0,
                            width_mm: pen.width_mm,
                            end_cap: pen.end_cap,
                            join_style: pen.join_style,
                        },
                    });
                }
            }
            WorldPrimitive::PointMarker {
                position,
                color,
                raw_color,
                opacity,
                lineweight_mm,
                plot_style_name,
            } => {
                let (cx, cy) = map_xy(position.x, position.y);
                let pen = style.resolve(
                    *color,
                    raw_color.as_ref(),
                    *lineweight_mm,
                    plot_style_name.as_deref(),
                    bg_rgb,
                    options.plot_lineweights,
                    options.lineweight_scale,
                    options.default_lineweight_mm,
                );
                let r = (pen.width_mm * 0.75).max(0.2);
                let eff_op = if options.plot_transparency {
                    (*opacity).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let stroke = StrokeStyle {
                    color: pen.color,
                    opacity: eff_op,
                    width_mm: pen.width_mm,
                    end_cap: pen.end_cap,
                    join_style: pen.join_style,
                };
                commands.push(DrawCommand::Polyline {
                    points_mm: vec![(cx - r, cy), (cx + r, cy)],
                    closed: false,
                    stroke,
                });
                commands.push(DrawCommand::Polyline {
                    points_mm: vec![(cx, cy - r), (cx, cy + r)],
                    closed: false,
                    stroke,
                });
            }
        }
    }
    let _ = emit_entity_primitives;
}
