//! ASCII and Binary DXF reader and writer across AutoCAD `R12` through `R2018+`.

pub mod classes;
pub mod entities;
pub mod header;
pub mod objects;
pub mod tables;
pub mod tokenizer;

use crate::tokenizer::{tokenize_dxf, DxfEmitter, DxfToken};
use crust_core::error::{CadError, Diagnostic, ReadMode, ReadOptions, ReadResult, Result};
use crust_core::version::CadVersion;
use crust_core::Document;

pub use tokenizer::is_binary_dxf;

/// Reads an ASCII or Binary DXF byte slice into a [`Document`] with diagnostics.
pub fn read_dxf(data: &[u8], opts: &ReadOptions) -> Result<ReadResult> {
    let tokens = tokenize_dxf(data, opts)?;
    let mut doc = Document::empty_raw(CadVersion::R2018);
    let mut diagnostics: Vec<Diagnostic> = Vec::new();

    let mut i = 0usize;
    let mut saw_any_section = false;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.code == 0 && tok.value.as_str().is_some_and(|s| s.eq_ignore_ascii_case("SECTION")) {
            i += 1;
            if i >= tokens.len() || tokens[i].code != 2 {
                if opts.mode == ReadMode::Strict {
                    return Err(CadError::InvalidFormat("expected DXF section name".to_string()));
                }
                continue;
            }
            let sec_name = tokens[i]
                .value
                .as_str()
                .unwrap_or("")
                .to_ascii_uppercase();
            i += 1;
            let sec_start = i;
            while i < tokens.len()
                && !(tokens[i].code == 0
                    && tokens[i]
                        .value
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("ENDSEC")))
            {
                i += 1;
            }
            let sec_tokens = &tokens[sec_start..i];
            saw_any_section = true;

            match sec_name.as_str() {
                "HEADER" => header::read_header(sec_tokens, &mut doc, opts.mode, &mut diagnostics)?,
                "CLASSES" => classes::read_classes(sec_tokens, &mut doc)?,
                "TABLES" => tables::read_tables(sec_tokens, &mut doc)?,
                "BLOCKS" => entities::read_blocks(sec_tokens, &mut doc, opts.mode, &mut diagnostics)?,
                "ENTITIES" => entities::read_entities(sec_tokens, &mut doc, opts.mode, &mut diagnostics)?,
                "OBJECTS" => objects::read_objects(sec_tokens, &mut doc, opts.mode, &mut diagnostics)?,
                "THUMBNAILIMAGE" => objects::read_thumbnail_image(sec_tokens, &mut doc),
                "ACDSDATA" => objects::read_acds_data(sec_tokens, &mut doc),
                other => {
                    diagnostics.push(Diagnostic::info(
                        "DXF_UNKNOWN_SECTION",
                        format!("skipped custom DXF section '{other}'"),
                    ));
                }
            }

            if i < tokens.len() {
                i += 1; // skip ENDSEC
            }
        } else {
            i += 1;
        }
    }

    if !saw_any_section {
        return Err(CadError::InvalidFormat(
            "no DXF SECTION markers found".to_string(),
        ));
    }

    // Ensure minimal defaults exist if input DXF omitted sections (e.g., snippet DXFs or R12)
    doc.ensure_layer("0", crust_core::style::Color::WHITE);
    doc.ensure_block("*Model_Space", crust_core::math::Point3::ZERO);
    doc.ensure_block("*Paper_Space", crust_core::math::Point3::ZERO);
    doc.handles.observe(doc.header.handseed);
    doc.sync_handseed();
    link_document_references(&mut doc);

    Ok(ReadResult {
        document: doc,
        diagnostics,
    })
}

/// Convenience wrapper parsing an ASCII DXF string slice.
pub fn read_dxf_str(text: &str, opts: &ReadOptions) -> Result<ReadResult> {
    read_dxf(text.as_bytes(), opts)
}

/// Resolves handle pointers from string names and links entity layer/linetype/block references.
fn link_document_references(doc: &mut Document) {
    if doc.header.clayer_handle.is_null() {
        if let Some(l) = doc.layers.get_by_name(&doc.header.clayer_name) {
            doc.header.clayer_handle = l.handle;
        }
    }
    if doc.header.textstyle_handle.is_null() {
        if let Some(s) = doc.text_styles.get_by_name(&doc.header.textstyle_name) {
            doc.header.textstyle_handle = s.handle;
        }
    }
    if doc.header.dimstyle_handle.is_null() {
        if let Some(d) = doc.dim_styles.get_by_name(&doc.header.dimstyle_name) {
            doc.header.dimstyle_handle = d.handle;
        }
    }

    let handles: Vec<crust_core::Handle> = doc.all_entities().map(|e| e.common.handle).collect();
    for h in handles {
        let (layer_name, lt_name, block_name) = {
            let e = doc.entity(h).unwrap();
            let bname = match &e.kind {
                crust_core::entities::EntityKind::Insert(i) => Some(i.block_name.clone()),
                _ => None,
            };
            (e.common.layer.clone(), e.common.linetype.clone(), bname)
        };
        let layer_h = doc
            .layers
            .get_by_name(&layer_name)
            .map(|l| l.handle)
            .unwrap_or(crust_core::Handle::NULL);
        let lt_h = doc
            .linetypes
            .get_by_name(&lt_name)
            .map(|l| l.handle)
            .unwrap_or(crust_core::Handle::NULL);
        let blk_h = block_name
            .as_deref()
            .and_then(|bn| doc.blocks.get_by_name(bn).map(|b| b.handle));

        if let Some(e) = doc.entity_mut(h) {
            if e.common.layer_handle.is_null() {
                e.common.layer_handle = layer_h;
            }
            if e.common.linetype_handle.is_null() {
                e.common.linetype_handle = lt_h;
            }
            if let (crust_core::entities::EntityKind::Insert(ins), Some(bh)) = (&mut e.kind, blk_h) {
                if ins.block_handle.is_null() {
                    ins.block_handle = bh;
                }
            }
        }
    }
}

fn write_dxf_internal(doc: &Document, binary: bool, version: CadVersion) -> Vec<u8> {
    let mut temp_doc = doc.clone();
    if temp_doc.version() != version {
        temp_doc.set_version(version);
    }
    temp_doc.sync_handseed();

    let mut em = if binary {
        DxfEmitter::binary(version, temp_doc.header.codepage)
    } else {
        DxfEmitter::ascii(version, temp_doc.header.codepage)
    };

    header::write_header(&mut em, &temp_doc);
    classes::write_classes(&mut em, &temp_doc);
    tables::write_tables(&mut em, &temp_doc);
    entities::write_blocks(&mut em, &temp_doc);
    entities::write_entities(&mut em, &temp_doc);
    objects::write_objects(&mut em, &temp_doc);
    objects::write_thumbnail_image(&mut em, &temp_doc);
    objects::write_acds_data(&mut em, &temp_doc);
    em.str(0, "EOF");
    em.into_bytes()
}

/// Writes an ASCII DXF string (using `doc.version()`, or overridden via [`write_dxf_ascii_version`]).
pub fn write_dxf_ascii(doc: &Document) -> String {
    let bytes = write_dxf_ascii_bytes(doc, doc.version());
    if doc.version().uses_utf8_dxf() {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        doc.header.codepage.decode_bytes(&bytes)
    }
}

/// Writes an ASCII DXF file targeting a specific [`CadVersion`].
pub fn write_dxf_ascii_bytes(doc: &Document, version: CadVersion) -> Vec<u8> {
    write_dxf_internal(doc, false, version)
}

/// Writes a Binary DXF file targeting a specific [`CadVersion`].
pub fn write_dxf_binary(doc: &Document, version: CadVersion) -> Vec<u8> {
    write_dxf_internal(doc, true, version)
}

// Re-export DxfToken internally if downstream needs inspection
#[allow(dead_code)]
fn _token_check(_: &DxfToken) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crust_core::entities::*;
    use crust_core::math::{Point2, Point3, Vec3};
    use crust_core::style::{Color, LineWeight};
    use crust_core::tables::Layer;
    use crust_core::xdata::XDataItem;

    fn build_rich_drawing(ver: CadVersion) -> Document {
        let mut doc = Document::new(ver);
        doc.ensure_layer("WALLS", Color::RED);
        doc.add_layer(Layer {
            name: "HIDDEN_NOTES".to_string(),
            color: Color::rgb(12, 180, 99),
            is_on: false,
            lineweight: LineWeight::Millimeters(35),
            ..Default::default()
        });
        doc.ensure_app_id("CRUST_APP");

        doc.create_block("BOLT", Point3::ZERO)
            .add_circle((0.0, 0.0, 0.0), 1.5);

        {
            let mut ms = doc.model_space_mut();
            ms.add_point((1.0, 2.0, 3.0));
            ms.add_line((0.0, 0.0, 0.0), (100.0, 50.0, 0.0))
                .layer("WALLS")
                .color(Color::BLUE);
            ms.add_circle((25.0, 25.0, 0.0), 12.5);
            ms.add_arc((50.0, 10.0, 0.0), 8.0, 0.0, std::f64::consts::FRAC_PI_2);
            ms.add_lwpolyline(
                [
                    LwVertex::with_bulge(0.0, 0.0, 0.5),
                    LwVertex::new(20.0, 0.0),
                    LwVertex::new(20.0, 20.0),
                ],
                true,
            );
            ms.add_text((5.0, 5.0, 0.0), "Plan A - Café", 3.5);
            ms.add_insert("BOLT", (40.0, 40.0, 0.0));
            ms.add_solid([
                Point2::new(0.0, 0.0),
                Point2::new(5.0, 0.0),
                Point2::new(0.0, 5.0),
                Point2::new(5.0, 5.0),
            ]);
            ms.add_face3d([
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 2.0),
                Point3::new(0.0, 1.0, 2.0),
            ]);
        }

        if ver.requires_dxf_r13_structure() {
            let mut ms = doc.model_space_mut();
            ms.add_ellipse(
                (60.0, 60.0, 0.0),
                Vec3::new(10.0, 0.0, 0.0),
                0.5,
                0.0,
                std::f64::consts::PI,
            );
            ms.add_spline(SplineEntity {
                degree: 2,
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                control_points: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(5.0, 10.0, 0.0),
                    Point3::new(10.0, 0.0, 0.0),
                ],
                ..Default::default()
            });
            ms.add_hatch(HatchEntity {
                is_solid: true,
                loops: vec![HatchBoundaryLoop {
                    flags: 3,
                    polyline_closed: true,
                    polyline_vertices: vec![
                        HatchPolyVertex { x: 0.0, y: 0.0, bulge: 0.0 },
                        HatchPolyVertex { x: 10.0, y: 0.0, bulge: 0.0 },
                        HatchPolyVertex { x: 10.0, y: 10.0, bulge: 0.0 },
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            });
            ms.add_dimension(DimensionEntity {
                common: DimensionCommon {
                    definition_point: Point3::new(0.0, 10.0, 0.0),
                    text_midpoint: Point3::new(5.0, 11.0, 0.0),
                    user_text: "<>".to_string(),
                    ..Default::default()
                },
                kind: DimensionKind::Aligned {
                    ext_line1_start: Point3::new(0.0, 0.0, 0.0),
                    ext_line2_start: Point3::new(10.0, 0.0, 0.0),
                    oblique_angle: 0.0,
                },
            });
            let line_h = {
                let mut ms = doc.model_space_mut();
                let mut mtext_e = Entity::new(EntityKind::MText(MTextEntity {
                    value: "Long multiline ".repeat(25),
                    ..Default::default()
                }));
                mtext_e.common.layer = "WALLS".to_string();
                ms.add_entity(mtext_e);
                ms.add_line((1.0, 1.0, 0.0), (2.0, 2.0, 0.0)).handle()
            };
            doc.entity_mut(line_h).unwrap().common.xdata.push(
                "CRUST_APP",
                XDataItem::String("custom-tag".to_string()),
            );
        }

        doc.preview.bmp_data = Some(vec![0x42, 0x4D, 0x01, 0x02, 0x03]);
        doc
    }

    #[test]
    fn roundtrip_all_versions_ascii_and_binary() {
        for &ver in CadVersion::ALL {
            let doc = build_rich_drawing(ver);
            let orig_count = doc.model_space().len();

            // ASCII round-trip
            let ascii_bytes = write_dxf_ascii_bytes(&doc, ver);
            let res_ascii = read_dxf(&ascii_bytes, &ReadOptions::strict())
                .unwrap_or_else(|e| panic!("ASCII read failed for {ver}: {e}"));
            assert_eq!(res_ascii.document.version(), ver);
            assert_eq!(res_ascii.document.model_space().len(), orig_count, "ASCII count mismatch for {ver}");
            assert_eq!(res_ascii.document.preview.bmp_data, doc.preview.bmp_data);

            // Binary round-trip
            let bin_bytes = write_dxf_binary(&doc, ver);
            assert!(is_binary_dxf(&bin_bytes));
            let res_bin = read_dxf(&bin_bytes, &ReadOptions::strict())
                .unwrap_or_else(|e| panic!("Binary read failed for {ver}: {e}"));
            assert_eq!(res_bin.document.version(), ver);
            assert_eq!(res_bin.document.model_space().len(), orig_count, "Binary count mismatch for {ver}");
        }
    }

    #[test]
    fn r12_downconverts_lwpolyline_and_preserves_geometry() {
        let mut doc = Document::new(CadVersion::R2018);
        doc.model_space_mut().add_lwpolyline(
            [
                LwVertex::with_bulge(0.0, 0.0, 1.0),
                LwVertex::new(10.0, 0.0),
            ],
            false,
        );
        let r12_text = String::from_utf8_lossy(&write_dxf_ascii_bytes(&doc, CadVersion::R12)).into_owned();
        assert!(!r12_text.contains("LWPOLYLINE"));
        assert!(r12_text.contains("POLYLINE"));
        assert!(r12_text.contains("VERTEX"));
        assert!(r12_text.contains("SEQEND"));

        let parsed = read_dxf_str(&r12_text, &ReadOptions::strict()).unwrap();
        assert_eq!(parsed.document.version(), CadVersion::R12);
        let ms: Vec<_> = parsed.document.model_space().entities().collect();
        assert_eq!(ms.len(), 1);
        assert!(matches!(ms[0].kind, EntityKind::Polyline2D(_)));
    }

    #[test]
    fn ansi_unicode_escapes_and_xdata_roundtrip() {
        let mut doc = Document::new(CadVersion::R2000);
        doc.ensure_app_id("MYAPP");
        let h = doc
            .model_space_mut()
            .add_text((0.0, 0.0, 0.0), "Café 東京 100%", 2.5)
            .handle();
        doc.entity_mut(h)
            .unwrap()
            .common
            .xdata
            .push("MYAPP", XDataItem::Real(42.5));

        let ascii = write_dxf_ascii_bytes(&doc, CadVersion::R2000);
        let ascii_str = String::from_utf8_lossy(&ascii);
        assert!(ascii_str.contains("\\U+6771"));

        let parsed = read_dxf(&ascii, &ReadOptions::strict()).unwrap();
        let ms: Vec<_> = parsed.document.model_space().entities().collect();
        assert_eq!(ms.len(), 1);
        if let EntityKind::Text(t) = &ms[0].kind {
            assert_eq!(t.value, "Café 東京 100%");
        } else {
            panic!("expected TEXT entity");
        }
        assert!(!ms[0].common.xdata.is_empty());
    }
}
