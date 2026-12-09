//! WebAssembly bindings (`wasm-bindgen`) for reading, manipulating, auditing,
//! tessellating, and writing DWG and DXF files in browsers, Bun, and Node.js.

use crust::entities::LwVertex;
use crust::{
    detect_format as crust_detect_format, list_layouts, plot_document, read_bytes,
    tessellate_document, to_geojson as crust_to_geojson, to_svg as crust_to_svg,
    write_dwg_encrypted, write_dwg_version, write_dxf_ascii_bytes, write_dxf_binary, CadVersion,
    Color, Document, Handle, Mat4, PlotOptions, ReadOptions, SvgOptions, TessellationOptions,
};
use serde::Serialize;
use wasm_bindgen::prelude::*;

fn js_err(msg: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&msg.to_string())
}

fn parse_ver(version: Option<String>, fallback: CadVersion) -> Result<CadVersion, JsValue> {
    match version {
        Some(v) if !v.trim().is_empty() => {
            CadVersion::from_code(&v).ok_or_else(|| js_err(format!("unsupported CAD version '{v}'")))
        }
        _ => Ok(fallback),
    }
}

#[derive(Serialize)]
struct WasmSummary {
    version: String,
    entity_count: usize,
    model_space_count: usize,
    paper_space_count: usize,
    block_count: usize,
    layer_count: usize,
    layers: Vec<String>,
    bounds: Option<[f64; 6]>,
}

/// Detects the format description (`"DWG ..."`, `"DXF (ASCII) ..."`, or `"DXF (Binary) ..."`).
#[wasm_bindgen(js_name = detectFormat)]
pub fn detect_format(bytes: &[u8]) -> Result<String, JsValue> {
    crust_detect_format(bytes)
        .map(|f| f.to_string())
        .map_err(js_err)
}

/// In-memory CAD drawing database exposed to JavaScript and TypeScript over WebAssembly.
#[wasm_bindgen]
pub struct WasmCadDocument {
    doc: Document,
}

#[wasm_bindgen]
impl WasmCadDocument {
    /// Creates a blank drawing targeting `version` (defaults to `"R2018"`).
    #[wasm_bindgen(constructor)]
    pub fn new(version: Option<String>) -> Result<WasmCadDocument, JsValue> {
        let ver = parse_ver(version, CadVersion::R2018)?;
        Ok(Self {
            doc: Document::new(ver),
        })
    }

    /// Auto-detects DWG, ASCII DXF, or Binary DXF from raw bytes and parses into a document.
    #[wasm_bindgen(js_name = fromBytes)]
    pub fn from_bytes(bytes: &[u8], password: Option<String>) -> Result<WasmCadDocument, JsValue> {
        let mut opts = ReadOptions::lenient();
        opts.password = password;
        let res = read_bytes(bytes, &opts).map_err(js_err)?;
        Ok(Self { doc: res.document })
    }

    /// Serializes the drawing to binary DWG bytes (`R13`–`R2018`).
    #[wasm_bindgen(js_name = toDwg)]
    pub fn to_dwg(&self, version: Option<String>) -> Result<Vec<u8>, JsValue> {
        let ver = parse_ver(version, self.doc.version())?;
        write_dwg_version(&self.doc, ver).map_err(js_err)
    }

    /// Serializes the drawing to password-encrypted DWG bytes (`R2004+` DWG).
    #[wasm_bindgen(js_name = toDwgEncrypted)]
    pub fn to_dwg_encrypted(
        &self,
        password: &str,
        version: Option<String>,
    ) -> Result<Vec<u8>, JsValue> {
        let ver = parse_ver(version, CadVersion::R2018)?;
        write_dwg_encrypted(&self.doc, ver, password).map_err(js_err)
    }

    /// Serializes the drawing to ASCII DXF text (`R12`–`R2018`).
    #[wasm_bindgen(js_name = toDxfAscii)]
    pub fn to_dxf_ascii(&self, version: Option<String>) -> Result<String, JsValue> {
        let ver = parse_ver(version, self.doc.version())?;
        let bytes = write_dxf_ascii_bytes(&self.doc, ver);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Serializes the drawing to Binary DXF bytes (`R12`–`R2018`).
    #[wasm_bindgen(js_name = toDxfBinary)]
    pub fn to_dxf_binary(&self, version: Option<String>) -> Result<Vec<u8>, JsValue> {
        let ver = parse_ver(version, self.doc.version())?;
        Ok(write_dxf_binary(&self.doc, ver))
    }

    /// Active version code (e.g. `"AC1032"`).
    #[wasm_bindgen(getter)]
    pub fn version(&self) -> String {
        self.doc.version().as_code().to_string()
    }

    /// Total entities across all blocks and spaces.
    #[wasm_bindgen(getter, js_name = entityCount)]
    pub fn entity_count(&self) -> usize {
        self.doc.entity_count()
    }

    /// Total layers in the `LAYER` symbol table.
    #[wasm_bindgen(getter, js_name = layerCount)]
    pub fn layer_count(&self) -> usize {
        self.doc.layers.len()
    }

    /// Returns all layer names in insertion order.
    #[wasm_bindgen(js_name = layerNames)]
    pub fn layer_names(&self) -> Vec<String> {
        self.doc.layers.iter().map(|l| l.name.clone()).collect()
    }

    /// Ensures a layer exists with AutoCAD Color Index (`1..=255`).
    #[wasm_bindgen(js_name = addLayer)]
    pub fn add_layer(&mut self, name: &str, aci: u8) -> String {
        let h = self.doc.ensure_layer(name, Color::from_aci(aci));
        h.to_hex()
    }

    /// Adds a 3D line to `*Model_Space` and returns its hex handle.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = addLine)]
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

    /// Adds a circle to `*Model_Space` and returns its hex handle.
    #[wasm_bindgen(js_name = addCircle)]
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

    /// Adds a circular arc (angles in radians) to `*Model_Space` and returns its hex handle.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = addArc)]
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

    /// Adds a 2D `LWPOLYLINE` from flat `[x0, y0, x1, y1, ...]` coordinates.
    #[wasm_bindgen(js_name = addLwPolyline)]
    pub fn add_lwpolyline(
        &mut self,
        xy_flat: &[f64],
        closed: bool,
        layer: Option<String>,
    ) -> Result<String, JsValue> {
        if xy_flat.len() % 2 != 0 {
            return Err(js_err("xy_flat must contain an even number of coordinates"));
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

    /// Adds a single-line `TEXT` entity to `*Model_Space`.
    #[wasm_bindgen(js_name = addText)]
    pub fn add_text(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        text: &str,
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

    /// Translates all entities in `*Model_Space`.
    #[wasm_bindgen(js_name = translateAll)]
    pub fn translate_all(&mut self, dx: f64, dy: f64, dz: f64) {
        self.doc
            .transform_model_space(Mat4::translation(dx, dy, dz));
    }

    /// Scales all entities in `*Model_Space`.
    #[wasm_bindgen(js_name = scaleAll)]
    pub fn scale_all(&mut self, sx: f64, sy: f64, sz: f64) {
        self.doc.transform_model_space(Mat4::scale(sx, sy, sz));
    }

    /// Rotates all entities in `*Model_Space` around the Z axis (radians).
    #[wasm_bindgen(js_name = rotateZAll)]
    pub fn rotate_z_all(&mut self, angle_rad: f64) {
        self.doc
            .transform_model_space(Mat4::rotation_z(angle_rad));
    }

    /// Applies a row-major 4x4 transformation matrix (16 numbers) to `*Model_Space`.
    #[wasm_bindgen(js_name = transformAllMatrix)]
    pub fn transform_all_matrix(&mut self, row_major_16: &[f64]) -> Result<(), JsValue> {
        if row_major_16.len() != 16 {
            return Err(js_err("expected 16 elements for row-major 4x4 matrix"));
        }
        let arr: [f64; 16] = row_major_16.try_into().map_err(js_err)?;
        self.doc.transform_model_space(Mat4::from_row_major(arr));
        Ok(())
    }

    /// Explodes an `INSERT` or `LWPOLYLINE` by hex handle into constituent entities.
    #[wasm_bindgen(js_name = explodeEntity)]
    pub fn explode_entity(&mut self, handle_hex: &str) -> Result<Vec<String>, JsValue> {
        let h = Handle::from_hex(handle_hex).ok_or_else(|| js_err("invalid hex handle"))?;
        let handles = self.doc.explode_entity(h).map_err(js_err)?;
        Ok(handles.into_iter().map(|ch| ch.to_hex()).collect())
    }

    /// Removes unreferenced layers, blocks, linetypes, text styles, and dim styles; returns JSON report.
    pub fn purge(&mut self) -> Result<String, JsValue> {
        let report = self.doc.purge();
        serde_json::to_string(&report).map_err(js_err)
    }

    /// Validates (and optionally repairs) the database; returns JSON `AuditReport`.
    #[wasm_bindgen(js_name = auditJson)]
    pub fn audit_json(&mut self, repair: bool) -> Result<String, JsValue> {
        let report = self.doc.audit(repair);
        serde_json::to_string(&report).map_err(js_err)
    }

    /// Returns document metadata & bounds as JSON.
    #[wasm_bindgen(js_name = summaryJson)]
    pub fn summary_json(&self) -> Result<String, JsValue> {
        let bounds = self
            .doc
            .bounding_box()
            .map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]);
        let summary = WasmSummary {
            version: self.doc.version().as_code().to_string(),
            entity_count: self.doc.entity_count(),
            model_space_count: self.doc.model_space().len(),
            paper_space_count: self.doc.paper_space().len(),
            block_count: self.doc.blocks.len(),
            layer_count: self.doc.layers.len(),
            layers: self.layer_names(),
            bounds,
        };
        serde_json::to_string(&summary).map_err(js_err)
    }

    /// Serializes all entities in the document to JSON.
    #[wasm_bindgen(js_name = entitiesJson)]
    pub fn entities_json(&self) -> Result<String, JsValue> {
        let entities: Vec<_> = self.doc.all_entities().collect();
        serde_json::to_string(&entities).map_err(js_err)
    }

    /// Tessellates the document into paths + meshes and returns JSON.
    #[wasm_bindgen(js_name = tessellateJson)]
    pub fn tessellate_json(&self, curve_segments: Option<usize>) -> Result<String, JsValue> {
        let mut opts = TessellationOptions::default();
        if let Some(seg) = curve_segments {
            opts.curve_segments = seg.clamp(4, 1024);
        }
        let scene = tessellate_document(&self.doc, &opts);
        serde_json::to_string(&scene).map_err(js_err)
    }

    /// Renders the drawing to a standalone SVG string.
    #[wasm_bindgen(js_name = toSvg)]
    pub fn to_svg(
        &self,
        light_bg: Option<bool>,
        width: Option<f64>,
        height: Option<f64>,
    ) -> String {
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

    /// Renders model space geometry as a GeoJSON FeatureCollection string.
    #[wasm_bindgen(js_name = toGeoJson)]
    pub fn to_geojson(&self) -> String {
        crust_to_geojson(&self.doc, &TessellationOptions::default())
    }

    /// Lists Model Space and Paper Space layouts as a JSON array.
    #[wasm_bindgen(js_name = listLayoutsJson)]
    pub fn list_layouts_json(&self) -> Result<String, JsValue> {
        let layouts = list_layouts(&self.doc);
        serde_json::to_string(&layouts).map_err(js_err)
    }

    /// Plots the drawing to PDF, PNG, SVG, or HP-GL/2 bytes according to `options_json`
    /// and optional binary/text `.ctb`/`.stb` plot style bytes.
    #[wasm_bindgen(js_name = plot)]
    pub fn plot(
        &self,
        options_json: Option<String>,
        ctb_bytes: Option<Vec<u8>>,
    ) -> Result<Vec<u8>, JsValue> {
        let opts =
            PlotOptions::from_json_with_ctb(options_json.as_deref(), ctb_bytes.as_deref())
                .map_err(js_err)?;
        plot_document(&self.doc, &opts).map_err(js_err)
    }
}
