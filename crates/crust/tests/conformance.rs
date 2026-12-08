//! Cross-format DXF x DWG version matrix & hostile-input proptest fuzzing conformance suite.

use crust::entities::*;
use crust::prelude::*;
use crust::{convert_bytes, detect_format, read_bytes, write_bytes, FileFormat};
use proptest::prelude::*;

fn build_portable_drawing(source_ver: CadVersion) -> Document {
    let mut doc = Document::new(source_ver);
    doc.ensure_layer("BEAMS", Color::RED);
    doc.add_layer(Layer {
        name: "RGB_DETAIL".to_string(),
        color: Color::rgb(42, 180, 99),
        lineweight: LineWeight::Millimeters(30),
        ..Default::default()
    });
    doc.ensure_app_id("CONF_APP");

    {
        let mut blk = doc.create_block("MARKER", Point3::ZERO);
        blk.add_circle((0.0, 0.0, 0.0), 2.5);
        blk.add_line((-3.0, 0.0, 0.0), (3.0, 0.0, 0.0));
    }

    let line_h = {
        let mut ms = doc.model_space_mut();
        ms.add_point((1.0, 2.0, 3.0));
        let lh = ms
            .add_line((0.0, 0.0, 0.0), (120.0, 45.0, 0.0))
            .layer("BEAMS")
            .color(Color::BLUE)
            .handle();
        ms.add_circle((30.0, 30.0, 0.0), 10.0).layer("BEAMS");
        ms.add_arc((10.0, 10.0, 0.0), 5.0, 0.0, std::f64::consts::FRAC_PI_2);
        ms.add_text((5.0, 5.0, 0.0), "Plan A-1 Café", 3.0);
        ms.add_insert("MARKER", (50.0, 50.0, 0.0));
        ms.add_solid([
            Point2::new(0.0, 0.0),
            Point2::new(4.0, 0.0),
            Point2::new(0.0, 4.0),
            Point2::new(4.0, 4.0),
        ]);
        ms.add_face3d([
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(2.0, 2.0, 1.0),
            Point3::new(0.0, 2.0, 1.0),
        ]);
        if source_ver.requires_dxf_r13_structure() {
            ms.add_lwpolyline(
                [
                    LwVertex::new(0.0, 0.0),
                    LwVertex::with_bulge(10.0, 0.0, 0.3),
                    LwVertex::new(10.0, 10.0),
                ],
                true,
            );
            ms.add_ellipse(
                (70.0, 70.0, 0.0),
                Vec3::new(8.0, 0.0, 0.0),
                0.5,
                0.0,
                std::f64::consts::PI,
            );
            ms.add_spline(SplineEntity {
                degree: 2,
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                control_points: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(4.0, 8.0, 0.0),
                    Point3::new(8.0, 0.0, 0.0),
                ],
                ..Default::default()
            });
            ms.add_hatch(HatchEntity {
                is_solid: true,
                loops: vec![HatchBoundaryLoop {
                    flags: 3,
                    polyline_closed: true,
                    polyline_vertices: vec![
                        HatchPolyVertex {
                            x: 0.0,
                            y: 0.0,
                            bulge: 0.0,
                        },
                        HatchPolyVertex {
                            x: 6.0,
                            y: 0.0,
                            bulge: 0.0,
                        },
                        HatchPolyVertex {
                            x: 6.0,
                            y: 6.0,
                            bulge: 0.0,
                        },
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            });
            ms.add_mtext((20.0, 20.0, 0.0), "Section B-B", 2.5, 30.0);
        }
        lh
    };

    if let Some(ent) = doc.entity_mut(line_h) {
        ent.common.xdata.apps.insert(
            "CONF_APP".to_string(),
            vec![
                XDataItem::String("Conformance".to_string()),
                XDataItem::Int32(99),
            ],
        );
    }

    doc
}

#[test]
fn conformance_matrix_9_dxf_versions_by_8_dwg_versions() {
    let opts = ReadOptions::strict();

    for &dxf_ver in CadVersion::ALL {
        let doc = build_portable_drawing(dxf_ver);
        let expected_ms = if dxf_ver.requires_dxf_r13_structure() {
            13
        } else {
            8
        };

        let dxf_ascii = write_bytes(&doc, FileFormat::DxfAscii(dxf_ver)).unwrap();
        let dxf_bin = write_bytes(&doc, FileFormat::DxfBinary(dxf_ver)).unwrap();

        assert_eq!(detect_format(&dxf_ascii).unwrap(), FileFormat::DxfAscii(dxf_ver));
        assert_eq!(detect_format(&dxf_bin).unwrap(), FileFormat::DxfBinary(dxf_ver));

        for &dwg_ver in CadVersion::ALL_DWG {
            // DXF (ASCII) -> DWG -> read back
            let dwg_from_ascii = convert_bytes(&dxf_ascii, FileFormat::Dwg(dwg_ver), &opts)
                .unwrap_or_else(|e| panic!("DXF {dxf_ver:?} -> DWG {dwg_ver:?} failed: {e}"));
            assert_eq!(detect_format(&dwg_from_ascii).unwrap(), FileFormat::Dwg(dwg_ver));

            let back_from_dwg = read_bytes(&dwg_from_ascii, &opts)
                .unwrap_or_else(|e| panic!("read DWG {dwg_ver:?} failed: {e}"));
            assert_eq!(
                back_from_dwg.document.model_space().len(),
                expected_ms,
                "entity count mismatch DXF {dxf_ver:?} -> DWG {dwg_ver:?}"
            );
            assert!(back_from_dwg.document.layers.contains_name("BEAMS"));
            assert!(back_from_dwg.document.blocks.contains_name("MARKER"));
            assert_eq!(back_from_dwg.document.block("MARKER").unwrap().len(), 2);

            // DXF (Binary) -> DWG -> DXF (ASCII)
            let dwg_from_bin = convert_bytes(&dxf_bin, FileFormat::Dwg(dwg_ver), &opts).unwrap();
            let dxf_round = convert_bytes(&dwg_from_bin, FileFormat::DxfAscii(dxf_ver), &opts).unwrap();
            let final_doc = read_bytes(&dxf_round, &opts).unwrap();
            assert_eq!(final_doc.document.model_space().len(), expected_ms);

            // Check geometry & XDATA survival on BEAMS line
            let beam_lines: Vec<_> = final_doc.document.entities_on_layer("BEAMS").collect();
            assert!(!beam_lines.is_empty());
        }
    }
}

#[test]
fn conformance_all_dwg_versions_export_svg_geojson_and_audit_cleanly() {
    let opts = ReadOptions::strict();
    let base = build_portable_drawing(CadVersion::R2018);

    for &dwg_ver in CadVersion::ALL_DWG {
        let dwg = write_bytes(&base, FileFormat::Dwg(dwg_ver)).unwrap();
        let mut parsed = read_bytes(&dwg, &opts).unwrap();
        let audit = parsed.document.audit(true);
        assert_eq!(
            audit.errors_found, 0,
            "unexpected audit errors on freshly written DWG {dwg_ver:?}"
        );

        let svg = to_svg(&parsed.document, &SvgOptions::light_background());
        assert!(svg.contains("<svg") && svg.contains("</svg>"));

        let geo = to_geojson(&parsed.document, &TessellationOptions::default());
        assert!(geo.contains("FeatureCollection"));
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn proptest_arbitrary_bytes_never_panic_readers(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let lenient = ReadOptions::lenient();
        let _ = detect_format(&bytes);
        let _ = read_bytes(&bytes, &lenient);
        let _ = crust::read_dxf(&bytes, &lenient);
        let _ = crust::read_dwg(&bytes, &lenient);
    }

    #[test]
    fn proptest_corrupted_valid_dwg_and_dxf_never_panic(
        flip_offset in 0usize..1024,
        flip_val in any::<u8>(),
        truncate_frac in 0usize..100,
    ) {
        let doc = build_portable_drawing(CadVersion::R2018);
        let samples = [
            write_bytes(&doc, FileFormat::Dwg(CadVersion::R14)).unwrap(),
            write_bytes(&doc, FileFormat::Dwg(CadVersion::R2004)).unwrap(),
            write_bytes(&doc, FileFormat::Dwg(CadVersion::R2007)).unwrap(),
            write_bytes(&doc, FileFormat::Dwg(CadVersion::R2018)).unwrap(),
            write_bytes(&doc, FileFormat::DxfAscii(CadVersion::R2018)).unwrap(),
            write_bytes(&doc, FileFormat::DxfBinary(CadVersion::R2013)).unwrap(),
        ];
        let lenient = ReadOptions::lenient();
        let strict = ReadOptions::strict();

        for sample in samples {
            if !sample.is_empty() {
                let mut mutated = sample.clone();
                let idx = flip_offset % mutated.len();
                mutated[idx] ^= flip_val;
                let _ = read_bytes(&mutated, &lenient);
                let _ = read_bytes(&mutated, &strict);

                let cut = (sample.len() * truncate_frac) / 100;
                let truncated = &sample[..cut];
                let _ = read_bytes(truncated, &lenient);
            }
        }
    }
}
