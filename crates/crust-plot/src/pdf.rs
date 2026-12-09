//! Pure-Rust Vector PDF 1.4 writer with FlateDecode compression and multi-page support.

use crate::ctb::{EndCapStyle, JoinStyle};
use crate::error::{PlotError, PlotResult};
use crate::scene::{ClipRegion, DrawCommand, PlotPage};
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::fmt::Write as FmtWrite;
use std::io::Write;

const MM_TO_PT: f64 = 72.0 / 25.4;

/// Encodes one or more [`PlotPage`] sheets into a valid Vector PDF 1.4 byte buffer.
pub fn render_pdf(pages: &[PlotPage]) -> PlotResult<Vec<u8>> {
    if pages.is_empty() {
        return Err(PlotError::RenderError("no plot pages to render to PDF".to_string()));
    }

    // Object ID layout:
    // 1 = Catalog
    // 2 = Pages tree
    // For page i (0..n):
    //   page_obj_id = 3 + i * 2
    //   content_obj_id = 4 + i * 2
    let n = pages.len();
    let mut objects: Vec<(usize, Vec<u8>)> = Vec::with_capacity(2 + n * 2);

    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i * 2)).collect();
    objects.push((1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()));
    objects.push((
        2,
        format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), n).into_bytes(),
    ));

    for (i, page) in pages.iter().enumerate() {
        let page_id = 3 + i * 2;
        let content_id = page_id + 1;
        let w_pt = page.width_mm * MM_TO_PT;
        let h_pt = page.height_mm * MM_TO_PT;

        let stream_src = build_pdf_content_stream(page);
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(stream_src.as_bytes())
            .map_err(|e| PlotError::RenderError(format!("PDF zlib compression failed: {e}")))?;
        let compressed = enc
            .finish()
            .map_err(|e| PlotError::RenderError(format!("PDF zlib finish failed: {e}")))?;

        let page_dict = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w_pt:.4} {h_pt:.4}] /Resources << /ProcSet [/PDF] >> /Contents {content_id} 0 R >>"
        );
        objects.push((page_id, page_dict.into_bytes()));

        let mut content_obj = format!(
            "<< /Length {} /Filter /FlateDecode >>\nstream\n",
            compressed.len()
        )
        .into_bytes();
        content_obj.extend_from_slice(&compressed);
        content_obj.extend_from_slice(b"\nendstream");
        objects.push((content_id, content_obj));
    }

    let mut out = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets = vec![0usize; objects.len() + 1];

    for (id, body) in &objects {
        offsets[*id] = out.len();
        out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }

    let xref_off = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", offsets.len()).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for &off in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_off}\n%%EOF\n",
            offsets.len()
        )
        .as_bytes(),
    );
    Ok(out)
}

fn build_pdf_content_stream(page: &PlotPage) -> String {
    let mut s = String::with_capacity(4096);
    let bg = page.background;
    if bg[3] > 0 {
        let r = f64::from(bg[0]) / 255.0;
        let g = f64::from(bg[1]) / 255.0;
        let b = f64::from(bg[2]) / 255.0;
        let w = page.width_mm * MM_TO_PT;
        let h = page.height_mm * MM_TO_PT;
        let _ = writeln!(s, "{r:.4} {g:.4} {b:.4} rg 0 0 {w:.4} {h:.4} re f");
    }

    let mut last_lw = -1.0f64;
    let mut last_cap = 255u8;
    let mut last_join = 255u8;

    for cmd in &page.commands {
        match cmd {
            DrawCommand::PushClip(region) => {
                s.push_str("q\n");
                match region {
                    ClipRegion::Rect {
                        min_x_mm,
                        min_y_mm,
                        max_x_mm,
                        max_y_mm,
                    } => {
                        let x = min_x_mm * MM_TO_PT;
                        let y = min_y_mm * MM_TO_PT;
                        let w = (max_x_mm - min_x_mm) * MM_TO_PT;
                        let h = (max_y_mm - min_y_mm) * MM_TO_PT;
                        let _ = writeln!(s, "{x:.4} {y:.4} {w:.4} {h:.4} re W n");
                    }
                    ClipRegion::Polygon { ring_mm } => {
                        if ring_mm.len() >= 3 {
                            write_pdf_ring(&mut s, ring_mm);
                            s.push_str("W n\n");
                        }
                    }
                }
            }
            DrawCommand::PopClip => {
                s.push_str("Q\n");
                last_lw = -1.0;
                last_cap = 255;
                last_join = 255;
            }
            DrawCommand::Polyline {
                points_mm,
                closed,
                stroke,
            } => {
                if points_mm.len() < 2 {
                    continue;
                }
                let lw_pt = (stroke.width_mm * MM_TO_PT).max(0.05);
                if (lw_pt - last_lw).abs() > 1e-4 {
                    let _ = writeln!(s, "{lw_pt:.4} w");
                    last_lw = lw_pt;
                }
                let cap_code = match stroke.end_cap {
                    EndCapStyle::Butt => 0,
                    EndCapStyle::Square => 2,
                    EndCapStyle::Round | EndCapStyle::Diamond | EndCapStyle::UseObject => 1,
                };
                if cap_code != last_cap {
                    let _ = writeln!(s, "{cap_code} J");
                    last_cap = cap_code;
                }
                let join_code = match stroke.join_style {
                    JoinStyle::Miter => 0,
                    JoinStyle::Bevel => 2,
                    JoinStyle::Round | JoinStyle::Diamond | JoinStyle::UseObject => 1,
                };
                if join_code != last_join {
                    let _ = writeln!(s, "{join_code} j");
                    last_join = join_code;
                }
                let r = f64::from(stroke.color[0]) / 255.0;
                let g = f64::from(stroke.color[1]) / 255.0;
                let b = f64::from(stroke.color[2]) / 255.0;
                let _ = writeln!(s, "{r:.4} {g:.4} {b:.4} RG");
                let (x0, y0) = points_mm[0];
                let _ = writeln!(s, "{:.4} {:.4} m", x0 * MM_TO_PT, y0 * MM_TO_PT);
                for &(x, y) in &points_mm[1..] {
                    let _ = writeln!(s, "{:.4} {:.4} l", x * MM_TO_PT, y * MM_TO_PT);
                }
                if *closed {
                    s.push_str("s\n");
                } else {
                    s.push_str("S\n");
                }
            }
            DrawCommand::FillPolygon {
                rings_mm,
                color,
                even_odd,
                ..
            } => {
                let valid = rings_mm.iter().any(|r| r.len() >= 3);
                if !valid {
                    continue;
                }
                let r = f64::from(color[0]) / 255.0;
                let g = f64::from(color[1]) / 255.0;
                let b = f64::from(color[2]) / 255.0;
                let _ = writeln!(s, "{r:.4} {g:.4} {b:.4} rg");
                for ring in rings_mm {
                    if ring.len() >= 3 {
                        write_pdf_ring(&mut s, ring);
                    }
                }
                if *even_odd {
                    s.push_str("f*\n");
                } else {
                    s.push_str("f\n");
                }
            }
        }
    }
    s
}

fn write_pdf_ring(s: &mut String, ring_mm: &[(f64, f64)]) {
    let (x0, y0) = ring_mm[0];
    let _ = writeln!(s, "{:.4} {:.4} m", x0 * MM_TO_PT, y0 * MM_TO_PT);
    for &(x, y) in &ring_mm[1..] {
        let _ = writeln!(s, "{:.4} {:.4} l", x * MM_TO_PT, y * MM_TO_PT);
    }
    s.push_str("h\n");
}
