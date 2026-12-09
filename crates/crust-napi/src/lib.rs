//! Native N-API v3 bindings for Bun and Node.js.

use crust::entities::LwVertex;
use crust::{
    detect_format as crust_detect_format, list_layouts, plot_document, read_bytes,
    read_file as crust_read_file, tessellate_document, to_geojson as crust_to_geojson,
    to_svg as crust_to_svg, write_dwg_encrypted, write_dwg_version, write_dxf_ascii_bytes,
    write_dxf_binary, write_file, CadVersion, Color, Document, FileFormat, Handle, Mat4,
    PlotOptions, ReadOptions, SvgOptions, TessellationOptions,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use serde::Serialize;

fn napi_err(msg: impl std::fmt::Display) -> Error {
    Error::from_reason(msg.to_string())
}

fn parse_ver(version: Option<String>, fallback: CadVersion) -> Result<CadVersion> {
    match version {
        Some(v) if !v.trim().is_empty() => {
            CadVersion::from_code(&v).ok_or_else(|| napi_err(format!("unsupported CAD version '{v}'")))
        }
        _ => Ok(fallback),
    }
}

#[derive(Serialize)]
struct NativeSummary {
    version: String,
    entity_count: usize,
    model_space_count: usize,
    paper_space_count: usize,
    block_count: usize,
    layer_count: usize,
    layers: Vec<String>,
    bounds: Option<[f64; 6]>,
}

/// Returns the crate version of `crust`.
#[napi(js_name = "libraryVersion")]
pub fn library_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Detects the format description of raw CAD bytes (`"DWG ..."`, `"DXF (ASCII) ..."`, or `"DXF (Binary) ..."`).
#[napi(js_name = "detectFormat")]
pub fn detect_format(bytes: Buffer) -> Result<String> {
    crust_detect_format(bytes.as_ref())
        .map(|f| f.to_string())
        .map_err(napi_err)
}

/// High-performance native CAD document handle for Bun and Node.js.
#[napi]
pub struct NativeCadDocument {
    doc: Document,
}

#[napi]
impl NativeCadDocument {
    /// Creates an empty CAD document targeting `version` (defaults to `"R2018"`).
    #[napi(constructor)]
    pub fn new(version: Option<String>) -> Result<Self> {
        let ver = parse_ver(version, CadVersion::R2018)?;
        Ok(Self {
            doc: Document::new(ver),
        })
    }

    /// Reads DWG, ASCII DXF, or Binary DXF from an in-memory Buffer / Uint8Array.
    #[napi(factory, js_name = "fromBytes")]
    pub fn from_bytes(bytes: Buffer, password: Option<String>) -> Result<Self> {
        let mut opts = ReadOptions::lenient();
        opts.password = password;
        let res = read_bytes(bytes.as_ref(), &opts).map_err(napi_err)?;
        Ok(Self { doc: res.document })
    }

    /// Reads a `.dwg` or `.dxf` file directly from disk.
    #[napi(factory, js_name = "fromFile")]
    pub fn from_file(path: String, password: Option<String>) -> Result<Self> {
        let mut opts = ReadOptions::lenient();
        opts.password = password;
        let res = crust_read_file(path, &opts).map_err(napi_err)?;
        Ok(Self { doc: res.document })
    }

    /// Serializes to binary DWG Buffer (`R13`–`R2018`).
    #[napi(js_name = "toDwg")]
    pub fn to_dwg(&self, version: Option<String>) -> Result<Buffer> {
        let ver = parse_ver(version, self.doc.version())?;
        let bytes = write_dwg_version(&self.doc, ver).map_err(napi_err)?;
        Ok(Buffer::from(bytes))
    }

    /// Serializes to password-encrypted DWG Buffer (`R2004+` DWG).
    #[napi(js_name = "toDwgEncrypted")]
    pub fn to_dwg_encrypted(&self, password: String, version: Option<String>) -> Result<Buffer> {
        let ver = parse_ver(version, CadVersion::R2018)?;
        let bytes = write_dwg_encrypted(&self.doc, ver, &password).map_err(napi_err)?;
        Ok(Buffer::from(bytes))
    }

    /// Serializes to ASCII DXF text (`R12`–`R2018`).
    #[napi(js_name = "toDxfAscii")]
    pub fn to_dxf_ascii(&self, version: Option<String>) -> Result<String> {
        let ver = parse_ver(version, self.doc.version())?;
        let bytes = write_dxf_ascii_bytes(&self.doc, ver);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Serializes to Binary DXF Buffer (`R12`–`R2018`).
    #[napi(js_name = "toDxfBinary")]
    pub fn to_dxf_binary(&self, version: Option<String>) -> Result<Buffer> {
        let ver = parse_ver(version, self.doc.version())?;
        Ok(Buffer::from(write_dxf_binary(&self.doc, ver)))
    }

    /// Writes the drawing directly to disk (`format`: `"dwg"`, `"dxf"`, or `"dxf-bin"`).
    #[napi(js_name = "saveFile")]
    pub fn save_file(
        &self,
        path: String,
        format: Option<String>,
        version: Option<String>,
    ) -> Result<()> {
        let ver = parse_ver(version, self.doc.version())?;
        let fmt_kind = format
            .unwrap_or_else(|| {
                if path.to_ascii_lowercase().ends_with(".dwg") {
                    "dwg".to_string()
                } else {
                    "dxf".to_string()
                }
            })
            .to_ascii_lowercase();
        let target = match fmt_kind.as_str() {
            "dwg" => FileFormat::Dwg(ver),
            "dxf-bin" | "dxf_binary" | "binary-dxf" => FileFormat::DxfBinary(ver),
            _ => FileFormat::DxfAscii(ver),
        };
        write_file(&self.doc, path, target).map_err(napi_err)
    }

    #[napi(getter)]
    pub fn version(&self) -> String {
        self.doc.version().as_code().to_string()
    }

    #[napi(getter, js_name = "entityCount")]
    pub fn entity_count(&self) -> u32 {
        self.doc.entity_count() as u32
    }

    #[napi(getter, js_name = "layerCount")]
    pub fn layer_count(&self) -> u32 {
        self.doc.layers.len() as u32
    }

    #[napi(js_name = "layerNames")]
    pub fn layer_names(&self) -> Vec<String> {
        self.doc.layers.iter().map(|l| l.name.clone()).collect()
    }

    #[napi(js_name = "addLayer")]
    pub fn add_layer(&mut self, name: String, aci: u8) -> String {
        self.doc.ensure_layer(&name, Color::from_aci(aci)).to_hex()
    }

    #[allow(clippy::too_many_arguments)]
    #[napi(js_name = "addLine")]
    pub fn add_line(
        &mut self,
        x1: f64,
        y1: f64,
        z1: f64,
        x2: f64,
        y2: f64,
        z2: f64,
        layer: Option<String>,
    ) -> String {
        let mut ms = self.doc.model_space_mut();
        let mut ent = ms.add_line((x1, y1, z1), (x2, y2, z2));
        if let Some(l) = layer {
            ent = ent.layer(l);
        }
        ent.handle().to_hex()
    }

    #[napi(js_name = "addCircle")]
    pub fn add_circle(
        &mut self,
        cx: f64,
        cy: f64,
        cz: f64,
        radius: f64,
        layer: Option<String>,
    ) -> String {
        let mut ms = self.doc.model_space_mut();
        let mut ent = ms.add_circle((cx, cy, cz), radius);
        if let Some(l) = layer {
            ent = ent.layer(l);
        }
        ent.handle().to_hex()
    }

    #[allow(clippy::too_many_arguments)]
    #[napi(js_name = "addArc")]
    pub fn add_arc(
        &mut self,
        cx: f64,
        cy: f64,
        cz: f64,
        radius: f64,
        start_rad: f64,
        end_rad: f64,
        layer: Option<String>,
    ) -> String {
        let mut ms = self.doc.model_space_mut();
        let mut ent = ms.add_arc((cx, cy, cz), radius, start_rad, end_rad);
        if let Some(l) = layer {
            ent = ent.layer(l);
        }
        ent.handle().to_hex()
    }

    #[napi(js_name = "addLwPolyline")]
    pub fn add_lwpolyline(
        &mut self,
        xy_flat: Vec<f64>,
        closed: bool,
        layer: Option<String>,
    ) -> Result<String> {
        if xy_flat.len() % 2 != 0 {
            return Err(napi_err("xy_flat must contain an even number of coordinates"));
        }
        let verts: Vec<LwVertex> = xy_flat
            .chunks_exact(2)
            .map(|c| LwVertex::new(c[0], c[1]))
            .collect();
        let mut ms = self.doc.model_space_mut();
        let mut ent = ms.add_lwpolyline(verts, closed);
        if let Some(l) = layer {
            ent = ent.layer(l);
        }
        Ok(ent.handle().to_hex())
    }

    #[napi(js_name = "addText")]
    pub fn add_text(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        text: String,
        height: f64,
        layer: Option<String>,
    ) -> String {
        let mut ms = self.doc.model_space_mut();
        let mut ent = ms.add_text((x, y, z), text, height);
        if let Some(l) = layer {
            ent = ent.layer(l);
        }
        ent.handle().to_hex()
    }

    #[napi(js_name = "translateAll")]
    pub fn translate_all(&mut self, dx: f64, dy: f64, dz: f64) {
        self.doc
            .transform_model_space(Mat4::translation(dx, dy, dz));
    }

    #[napi(js_name = "scaleAll")]
    pub fn scale_all(&mut self, sx: f64, sy: f64, sz: f64) {
        self.doc.transform_model_space(Mat4::scale(sx, sy, sz));
    }

    #[napi(js_name = "rotateZAll")]
    pub fn rotate_z_all(&mut self, angle_rad: f64) {
        self.doc
            .transform_model_space(Mat4::rotation_z(angle_rad));
    }

    #[napi(js_name = "transformAllMatrix")]
    pub fn transform_all_matrix(&mut self, row_major_16: Vec<f64>) -> Result<()> {
        if row_major_16.len() != 16 {
            return Err(napi_err("expected 16 elements for row-major 4x4 matrix"));
        }
        let arr: [f64; 16] = row_major_16
            .try_into()
            .map_err(|_| napi_err("expected 16 floats"))?;
        self.doc.transform_model_space(Mat4::from_row_major(arr));
        Ok(())
    }

    #[napi(js_name = "explodeEntity")]
    pub fn explode_entity(&mut self, handle_hex: String) -> Result<Vec<String>> {
        let h = Handle::from_hex(&handle_hex).ok_or_else(|| napi_err("invalid hex handle"))?;
        let handles = self.doc.explode_entity(h).map_err(napi_err)?;
        Ok(handles.into_iter().map(|ch| ch.to_hex()).collect())
    }

    #[napi]
    pub fn purge(&mut self) -> Result<String> {
        let report = self.doc.purge();
        serde_json::to_string(&report).map_err(napi_err)
    }

    #[napi(js_name = "auditJson")]
    pub fn audit_json(&mut self, repair: bool) -> Result<String> {
        let report = self.doc.audit(repair);
        serde_json::to_string(&report).map_err(napi_err)
    }

    #[napi(js_name = "summaryJson")]
    pub fn summary_json(&self) -> Result<String> {
        let bounds = self
            .doc
            .bounding_box()
            .map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]);
        let summary = NativeSummary {
            version: self.doc.version().as_code().to_string(),
            entity_count: self.doc.entity_count(),
            model_space_count: self.doc.model_space().len(),
            paper_space_count: self.doc.paper_space().len(),
            block_count: self.doc.blocks.len(),
            layer_count: self.doc.layers.len(),
            layers: self.layer_names(),
            bounds,
        };
        serde_json::to_string(&summary).map_err(napi_err)
    }

    #[napi(js_name = "entitiesJson")]
    pub fn entities_json(&self) -> Result<String> {
        let entities: Vec<_> = self.doc.all_entities().collect();
        serde_json::to_string(&entities).map_err(napi_err)
    }

    #[napi(js_name = "tessellateJson")]
    pub fn tessellate_json(&self, curve_segments: Option<u32>) -> Result<String> {
        let mut opts = TessellationOptions::default();
        if let Some(seg) = curve_segments {
            opts.curve_segments = (seg as usize).clamp(4, 1024);
        }
        let scene = tessellate_document(&self.doc, &opts);
        serde_json::to_string(&scene).map_err(napi_err)
    }

    #[napi(js_name = "toSvg")]
    pub fn to_svg(&self, light_bg: Option<bool>, width: Option<f64>, height: Option<f64>) -> String {
        let mut opts = if light_bg.unwrap_or(false) {
            SvgOptions::light_background()
        } else {
            SvgOptions::default()
        };
        if let Some(w) = width {
            opts.width = w;
        }
        if let Some(h) = height {
            opts.height = h;
        }
        crust_to_svg(&self.doc, &opts)
    }

    #[napi(js_name = "toGeoJson")]
    pub fn to_geojson(&self) -> String {
        crust_to_geojson(&self.doc, &TessellationOptions::default())
    }

    #[napi(js_name = "listLayoutsJson")]
    pub fn list_layouts_json(&self) -> Result<String> {
        let layouts = list_layouts(&self.doc);
        serde_json::to_string(&layouts).map_err(napi_err)
    }

    #[napi(js_name = "plot")]
    pub fn plot(
        &self,
        options_json: Option<String>,
        ctb_bytes: Option<Buffer>,
    ) -> Result<Buffer> {
        let ctb_slice = ctb_bytes.as_ref().map(|b| b.as_ref());
        let opts = PlotOptions::from_json_with_ctb(options_json.as_deref(), ctb_slice)
            .map_err(napi_err)?;
        let bytes = plot_document(&self.doc, &opts).map_err(napi_err)?;
        Ok(Buffer::from(bytes))
    }
}
