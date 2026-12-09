//! Pure-Rust, WASM-safe CAD vector and raster plotting engine for `crust`.
//!
//! Renders Model Space or Paper Space [`crust_core::document::Document`] layouts
//! into PDF 1.4, PNG, SVG, and HP-GL/2 outputs with CTB/STB plot-style tables,
//! Paper Space viewport clipping, linetype dash expansion, hatch patterns,
//! wipeout masking, and a built-in Simplex stroke font for `TEXT`, `MTEXT`,
//! `ATTRIB`, `ATTDEF`, and dimension labels.

pub mod ctb;
pub mod error;
pub mod font;
pub mod geometry;
pub mod hpgl;
pub mod paper;
pub mod pdf;
pub mod raster;
pub mod scene;
pub mod svg;

pub use ctb::{EndCapStyle, JoinStyle, PlotStyleEntry, PlotStyleTable, ResolvedPen};
pub use error::{PlotError, PlotResult};
pub use hpgl::render_hpgl2;
pub use paper::{
    Margins, Orientation, PaperSize, PlotArea, PlotOptions, PlotOutputFormat, PlotScale, PlotTarget,
    parse_hex_color,
};
pub use pdf::render_pdf;
pub use raster::render_png;
pub use scene::{
    ClipRegion, DrawCommand, LayoutInfo, PlotPage, StrokeStyle, build_plot_pages, list_layouts,
};
pub use svg::render_svg;

use crust_core::document::Document;

/// Plot a CAD document according to [`PlotOptions`], encoding into `options.format`.
pub fn plot_document(doc: &Document, options: &PlotOptions) -> PlotResult<Vec<u8>> {
    let pages = build_plot_pages(doc, options)?;
    match options.format {
        PlotOutputFormat::Pdf => render_pdf(&pages),
        PlotOutputFormat::Png => {
            let page = single_page(&pages, "PNG")?;
            render_png(page, options.dpi, options.plot_transparency)
        }
        PlotOutputFormat::Svg => {
            let page = single_page(&pages, "SVG")?;
            render_svg(page, options.plot_transparency)
        }
        PlotOutputFormat::Hpgl2 => render_hpgl2(&pages),
    }
}

/// Plot all selected pages of a CAD document into a multi-page PDF byte buffer.
pub fn plot_to_pdf(doc: &Document, options: &PlotOptions) -> PlotResult<Vec<u8>> {
    let pages = build_plot_pages(doc, options)?;
    render_pdf(&pages)
}

/// Plot a single-page view of a CAD document to PNG bytes.
pub fn plot_to_png(doc: &Document, options: &PlotOptions) -> PlotResult<Vec<u8>> {
    let pages = build_plot_pages(doc, options)?;
    let page = single_page(&pages, "PNG")?;
    render_png(page, options.dpi, options.plot_transparency)
}

/// Plot all selected pages to separate `(layout_name, png_bytes)` pairs.
pub fn plot_pages_to_png(
    doc: &Document,
    options: &PlotOptions,
) -> PlotResult<Vec<(String, Vec<u8>)>> {
    let pages = build_plot_pages(doc, options)?;
    pages
        .into_iter()
        .map(|p| {
            let bytes = render_png(&p, options.dpi, options.plot_transparency)?;
            Ok((p.name, bytes))
        })
        .collect()
}

/// Plot a single-page view of a CAD document to SVG bytes.
pub fn plot_to_svg(doc: &Document, options: &PlotOptions) -> PlotResult<Vec<u8>> {
    let pages = build_plot_pages(doc, options)?;
    let page = single_page(&pages, "SVG")?;
    render_svg(page, options.plot_transparency)
}

/// Plot all selected pages to separate `(layout_name, svg_bytes)` pairs.
pub fn plot_pages_to_svg(
    doc: &Document,
    options: &PlotOptions,
) -> PlotResult<Vec<(String, Vec<u8>)>> {
    let pages = build_plot_pages(doc, options)?;
    pages
        .into_iter()
        .map(|p| {
            let bytes = render_svg(&p, options.plot_transparency)?;
            Ok((p.name, bytes))
        })
        .collect()
}

/// Plot all selected pages of a CAD document to HP-GL/2 bytes.
pub fn plot_to_hpgl2(doc: &Document, options: &PlotOptions) -> PlotResult<Vec<u8>> {
    let pages = build_plot_pages(doc, options)?;
    render_hpgl2(&pages)
}

fn single_page<'a>(pages: &'a [PlotPage], format_name: &str) -> PlotResult<&'a PlotPage> {
    if pages.len() > 1 {
        return Err(PlotError::InvalidOptions(format!(
            "{format_name} output supports one page per file; select a single layout or export multi-page PDF/HP-GL/2"
        )));
    }
    pages
        .first()
        .ok_or_else(|| PlotError::RenderError("no pages generated".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crust_core::entities::{
        Entity, EntityCommon, EntityKind, HatchBoundaryLoop, HatchEntity, HatchPolyVertex,
        LwVertex, RasterImageEntity, TextEntity, ViewportEntity,
    };
    use crust_core::math::{Point2, Point3, Vec3};
    use crust_core::objects::{CadObject, CadObjectKind, LayoutObject, PlotSettingsObject};
    use crust_core::style::{Color, LineWeight};
    use crust_core::tables::{Layer, Linetype, LinetypeDash};
    use crust_core::{CadVersion, Handle};
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn sample_doc() -> Document {
        let mut doc = Document::new(CadVersion::R2018);

        let mut layer = Layer {
            name: "WALLS".into(),
            color: Color::from_aci(1),
            lineweight: LineWeight::from_dxf_i16(50),
            ..Default::default()
        };
        layer.linetype_name = "CONTINUOUS".into();
        doc.add_layer(layer);

        let hidden_lt = Linetype {
            name: "HIDDEN".into(),
            pattern_length: 6.0,
            dashes: vec![
                LinetypeDash {
                    length: 4.0,
                    ..Default::default()
                },
                LinetypeDash {
                    length: -2.0,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        doc.add_linetype(hidden_lt);

        {
            let mut ms = doc.model_space_mut();
            ms.add_line((0.0, 0.0, 0.0), (100.0, 0.0, 0.0))
                .layer("WALLS");

            ms.add_lwpolyline(
                [
                    LwVertex::new(0.0, 0.0),
                    LwVertex::new(100.0, 0.0),
                    LwVertex::new(100.0, 60.0),
                    LwVertex::new(0.0, 60.0),
                ],
                true,
            )
            .layer("WALLS")
            .linetype("HIDDEN");

            ms.add_circle((50.0, 30.0, 0.0), 15.0);
            ms.add_arc((50.0, 30.0, 0.0), 20.0, 0.0, std::f64::consts::PI);

            ms.add_hatch(HatchEntity {
                pattern_name: "ANSI31".into(),
                is_solid: false,
                pattern_type: 1,
                pattern_angle: 45.0_f64.to_radians(),
                pattern_scale: 2.0,
                loops: vec![HatchBoundaryLoop {
                    flags: 2,
                    polyline_closed: true,
                    polyline_vertices: vec![
                        HatchPolyVertex {
                            x: 10.0,
                            y: 10.0,
                            bulge: 0.0,
                        },
                        HatchPolyVertex {
                            x: 30.0,
                            y: 10.0,
                            bulge: 0.0,
                        },
                        HatchPolyVertex {
                            x: 30.0,
                            y: 25.0,
                            bulge: 0.0,
                        },
                        HatchPolyVertex {
                            x: 10.0,
                            y: 25.0,
                            bulge: 0.0,
                        },
                    ],
                    edges: Vec::new(),
                    source_handles: Vec::new(),
                }],
                ..Default::default()
            });

            ms.add_entity(Entity {
                common: EntityCommon::default(),
                kind: EntityKind::Wipeout(RasterImageEntity {
                    insertion_point: Point3::new(70.0, 10.0, 0.0),
                    u_vector: Vec3::new(20.0, 0.0, 0.0),
                    v_vector: Vec3::new(0.0, 15.0, 0.0),
                    image_size: Point2::new(1.0, 1.0),
                    clipping_enabled: true,
                    clip_boundary_type: 1,
                    clip_vertices: vec![Point2::new(-0.5, -0.5), Point2::new(0.5, 0.5)],
                    ..Default::default()
                }),
            });

            ms.add_text((12.0, 48.0, 0.0), "%%c20 %%p0.1 45%%d", 4.0);
            ms.add_mtext((12.0, 40.0, 0.0), r"\LPlan\l\PLine 2", 3.0, 40.0);
        }

        doc
    }

    #[test]
    fn paper_sizes_margins_and_scales_parse() {
        assert_eq!(PaperSize::from_name("A3").unwrap(), PaperSize::A3);
        assert_eq!(PaperSize::from_name("ansi d").unwrap(), PaperSize::AnsiD);
        assert_eq!(
            PaperSize::from_name("120x80").unwrap(),
            PaperSize::Custom {
                width_mm: 120.0,
                height_mm: 80.0
            }
        );
        assert_eq!(
            PlotScale::from_str_spec("fit").unwrap(),
            PlotScale::FitToPaper
        );
        assert_eq!(
            PlotScale::from_str_spec("1:100").unwrap(),
            PlotScale::Custom {
                paper_mm: 1.0,
                drawing_units: 100.0
            }
        );
    }

    #[test]
    fn ctb_presets_text_and_zlib_pia_resolve_pens() {
        let mono = PlotStyleTable::monochrome();
        let entry = mono.resolve(
            [255, 0, 0],
            Some(&Color::from_aci(1)),
            0.35,
            None,
            [255, 255, 255],
            true,
            1.0,
            0.25,
        );
        assert_eq!(entry.color, [0, 0, 0]);
        assert!((entry.width_mm - 0.35).abs() < 1e-6);

        let text_ctb = r#"
description="Custom test CTB"
custom_lineweight_table{
  0=0.0
  1=0.75
}
plot_style{
  0{
    name="Color_1"
    color=16711680
    lineweight=1
    screening=50
    end_cap_style=0
    join_style=1
  }
}
"#;
        let parsed = PlotStyleTable::from_bytes(text_ctb.as_bytes()).unwrap();
        let red = parsed.resolve(
            [255, 0, 0],
            Some(&Color::from_aci(1)),
            0.1,
            None,
            [0, 0, 0],
            true,
            1.0,
            0.25,
        );
        // 50% screening on black background -> [128, 0, 0]
        assert_eq!(red.color, [128, 0, 0]);
        assert!((red.width_mm - 0.75).abs() < 1e-6);
        assert_eq!(red.end_cap, EndCapStyle::Butt);
        assert_eq!(red.join_style, JoinStyle::Bevel);

        // Compress with AutoCAD PIA header + pmzlibcodec + zlib stream
        let mut pia = Vec::new();
        pia.extend_from_slice(b"PIAFILEVERSION_2.0,CTBVER1,compress\r\npmzlibcodec");
        pia.extend_from_slice(&[0u8; 12]);
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(text_ctb.as_bytes()).unwrap();
        pia.extend_from_slice(&enc.finish().unwrap());

        let parsed_bin = PlotStyleTable::from_bytes(&pia).unwrap();
        assert_eq!(parsed_bin.description, "Custom test CTB");
    }

    #[test]
    fn json_options_parse_snake_and_camel_case() {
        let json = r##"{
            "format": "png",
            "paper": "A3",
            "orientation": "landscape",
            "margins": [5, 10, 5, 10],
            "layout": "Sheet1",
            "scale": "1:50",
            "window": [0, 0, 100, 50],
            "centerPlot": false,
            "dpi": 150,
            "background": "#102030",
            "plotStyle": "monochrome",
            "lineweightScale": 1.5,
            "plotLineweights": true,
            "plotTransparency": false,
            "plotUpsideDown": true,
            "defaultLineweightMm": 0.18,
            "curveSegments": 32,
            "showViewportBorders": false
        }"##;
        let opts = PlotOptions::from_json_with_ctb(Some(json), None).unwrap();
        assert_eq!(opts.format, PlotOutputFormat::Png);
        assert_eq!(opts.paper, PaperSize::A3);
        assert_eq!(opts.orientation, Orientation::Landscape);
        assert_eq!(
            opts.margins,
            Margins {
                top_mm: 5.0,
                right_mm: 10.0,
                bottom_mm: 5.0,
                left_mm: 10.0
            }
        );
        assert_eq!(opts.target, PlotTarget::Layout("Sheet1".into()));
        assert_eq!(
            opts.scale,
            PlotScale::Custom {
                paper_mm: 1.0,
                drawing_units: 50.0
            }
        );
        assert!(!opts.center_plot);
        assert_eq!(opts.dpi, 150);
        assert_eq!(opts.background, [0x10, 0x20, 0x30, 0xFF]);
        assert_eq!(opts.plot_style_preset.as_deref(), Some("monochrome"));
        assert!(!opts.show_viewport_borders);
    }

    #[test]
    fn simplex_font_and_control_codes() {
        assert_eq!(font::expand_control_codes("%%c12%%p0.1%%d"), "Ø12±0.1°");
        let text = TextEntity {
            insertion_point: Point3::ZERO,
            value: "ABC 123".into(),
            height: 5.0,
            ..Default::default()
        };
        let stroked =
            font::stroke_text_entity(&text, Vec3::X_AXIS, Vec3::Y_AXIS, Vec3::Z_AXIS);
        assert!(stroked.strokes.len() >= 6);
    }

    #[test]
    fn render_all_four_formats_on_sample_document() {
        let doc = sample_doc();

        let pdf = plot_to_pdf(
            &doc,
            &PlotOptions {
                format: PlotOutputFormat::Pdf,
                paper: PaperSize::A4,
                orientation: Orientation::Landscape,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.ends_with(b"%%EOF\n"));

        let png = plot_to_png(
            &doc,
            &PlotOptions {
                format: PlotOutputFormat::Png,
                dpi: 150,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let svg_bytes = plot_to_svg(
            &doc,
            &PlotOptions {
                format: PlotOutputFormat::Svg,
                plot_style_preset: Some("monochrome".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let svg_text = String::from_utf8(svg_bytes).unwrap();
        assert!(svg_text.contains("<svg "));
        assert!(svg_text.contains("stroke=\"rgb(0,0,0)\""));

        let hpgl = plot_to_hpgl2(
            &doc,
            &PlotOptions {
                format: PlotOutputFormat::Hpgl2,
                ..Default::default()
            },
        )
        .unwrap();
        let hpgl_text = String::from_utf8(hpgl).unwrap();
        assert!(hpgl_text.starts_with("IN;"));
        assert!(hpgl_text.contains("PG;"));
    }

    #[test]
    fn paper_space_viewport_and_frozen_layer_clipping() {
        let mut doc = sample_doc();

        let frozen_handle = doc.ensure_layer("FROZEN_ONLY", Color::from_aci(3));
        doc.model_space_mut()
            .add_line((0.0, 100.0, 0.0), (200.0, 100.0, 0.0))
            .layer("FROZEN_ONLY");

        let ps_block_handle = doc.paper_space().block_handle();
        let ps_layout = LayoutObject {
            name: "Sheet1".into(),
            tab_order: 1,
            limmin: Point2::ZERO,
            limmax: Point2::new(297.0, 210.0),
            block_record_handle: ps_block_handle,
            plot_settings: PlotSettingsObject {
                paper_size: "A4".into(),
                left_margin: 5.0,
                bottom_margin: 5.0,
                right_margin: 5.0,
                top_margin: 5.0,
                paper_width: 297.0,
                paper_height: 210.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let _ = doc.insert_object(CadObject::new(
            Handle::NULL,
            Handle::NULL,
            CadObjectKind::Layout(ps_layout),
        ));

        {
            let mut ps = doc.paper_space_mut();
            ps.add_entity(Entity {
                common: EntityCommon::default(),
                kind: EntityKind::Viewport(ViewportEntity {
                    center: Point3::new(148.5, 105.0, 0.0),
                    width: 297.0,
                    height: 210.0,
                    id: 1,
                    status: 1,
                    ..Default::default()
                }),
            });

            ps.add_entity(Entity {
                common: EntityCommon::default(),
                kind: EntityKind::Viewport(ViewportEntity {
                    center: Point3::new(150.0, 105.0, 0.0),
                    width: 120.0,
                    height: 80.0,
                    id: 2,
                    status: 1,
                    view_center: Point2::new(50.0, 30.0),
                    view_target: Point3::new(50.0, 30.0, 0.0),
                    view_dir: Vec3::Z_AXIS,
                    view_height: 80.0,
                    frozen_layers: vec![frozen_handle],
                    ..Default::default()
                }),
            });
        }

        let layouts = list_layouts(&doc);
        assert!(layouts.iter().any(|l| l.name == "Sheet1"));

        let pages = build_plot_pages(
            &doc,
            &PlotOptions {
                target: PlotTarget::Layout("Sheet1".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(pages.len(), 1);
        assert!(pages[0]
            .commands
            .iter()
            .any(|c| matches!(c, DrawCommand::PushClip(_))));

        let pdf = render_pdf(&pages).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4"));
    }
}
