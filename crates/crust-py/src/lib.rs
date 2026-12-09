//! Python (`PyO3`) bindings for reading, manipulating, auditing, tessellating,
//! and writing DWG and DXF CAD drawings.

use crust::entities::LwVertex;
use crust::{
    detect_format as crust_detect_format, list_layouts, plot_document, read_bytes,
    read_file as crust_read_file, tessellate_document, to_geojson as crust_to_geojson,
    to_svg as crust_to_svg, write_dwg_encrypted, write_dwg_version, write_dxf_ascii_bytes,
    write_dxf_binary, write_file, CadVersion, Color, Document, FileFormat, Handle, Mat4,
    PlotOptions, ReadOptions, SvgOptions, TessellationOptions,
};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use serde::Serialize;

fn py_err(msg: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(msg.to_string())
}

fn parse_ver(version: Option<&str>, fallback: CadVersion) -> PyResult<CadVersion> {
    match version {
        Some(v) if !v.trim().is_empty() => {
            CadVersion::from_code(v).ok_or_else(|| py_err(format!("unsupported CAD version '{v}'")))
        }
        _ => Ok(fallback),
    }
}

#[derive(Serialize)]
struct PySummary {
    version: String,
    entity_count: usize,
    model_space_count: usize,
    paper_space_count: usize,
    block_count: usize,
    layer_count: usize,
    layers: Vec<String>,
    bounds: Option<[f64; 6]>,
}

/// Detects format (`"DWG ..."`, `"DXF (ASCII) ..."`, or `"DXF (Binary) ..."`) from raw bytes.
#[pyfunction]
fn detect_format(data: &[u8]) -> PyResult<String> {
    crust_detect_format(data)
        .map(|f| f.to_string())
        .map_err(py_err)
}

/// CAD drawing database (`AcDbDatabase`) exposed natively to Python.
#[pyclass(name = "CadDocument")]
pub struct PyCadDocument {
    doc: Document,
}

#[pymethods]
impl PyCadDocument {
    #[new]
    #[pyo3(signature = (version = "R2018"))]
    fn new(version: Option<&str>) -> PyResult<Self> {
        let ver = parse_ver(version, CadVersion::R2018)?;
        Ok(Self {
            doc: Document::new(ver),
        })
    }

    #[staticmethod]
    #[pyo3(signature = (data, password = None))]
    fn from_bytes(data: &[u8], password: Option<&str>) -> PyResult<Self> {
        let mut opts = ReadOptions::lenient();
        opts.password = password.map(ToString::to_string);
        let res = read_bytes(data, &opts).map_err(py_err)?;
        Ok(Self { doc: res.document })
    }

    #[staticmethod]
    #[pyo3(signature = (path, password = None))]
    fn from_file(path: &str, password: Option<&str>) -> PyResult<Self> {
        let mut opts = ReadOptions::lenient();
        opts.password = password.map(ToString::to_string);
        let res = crust_read_file(path, &opts).map_err(py_err)?;
        Ok(Self { doc: res.document })
    }

    #[pyo3(signature = (version = None))]
    fn to_dwg<'py>(&self, py: Python<'py>, version: Option<&str>) -> PyResult<Bound<'py, PyBytes>> {
        let ver = parse_ver(version, self.doc.version())?;
        let bytes = write_dwg_version(&self.doc, ver).map_err(py_err)?;
        Ok(PyBytes::new(py, &bytes))
    }

    #[pyo3(signature = (password, version = "R2018"))]
    fn to_dwg_encrypted<'py>(
        &self,
        py: Python<'py>,
        password: &str,
        version: Option<&str>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let ver = parse_ver(version, CadVersion::R2018)?;
        let bytes = write_dwg_encrypted(&self.doc, ver, password).map_err(py_err)?;
        Ok(PyBytes::new(py, &bytes))
    }

    #[pyo3(signature = (version = None))]
    fn to_dxf_ascii(&self, version: Option<&str>) -> PyResult<String> {
        let ver = parse_ver(version, self.doc.version())?;
        let bytes = write_dxf_ascii_bytes(&self.doc, ver);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    #[pyo3(signature = (version = None))]
    fn to_dxf_binary<'py>(
        &self,
        py: Python<'py>,
        version: Option<&str>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let ver = parse_ver(version, self.doc.version())?;
        let bytes = write_dxf_binary(&self.doc, ver);
        Ok(PyBytes::new(py, &bytes))
    }

    #[pyo3(signature = (path, format = None, version = None))]
    fn save_file(
        &self,
        path: &str,
        format: Option<&str>,
        version: Option<&str>,
    ) -> PyResult<()> {
        let ver = parse_ver(version, self.doc.version())?;
        let fmt = format
            .unwrap_or_else(|| {
                if path.to_ascii_lowercase().ends_with(".dwg") {
                    "dwg"
                } else {
                    "dxf"
                }
            })
            .to_ascii_lowercase();
        let target = match fmt.as_str() {
            "dwg" => FileFormat::Dwg(ver),
            "dxf-bin" | "dxf_binary" => FileFormat::DxfBinary(ver),
            _ => FileFormat::DxfAscii(ver),
        };
        write_file(&self.doc, path, target).map_err(py_err)
    }

    #[getter]
    fn version(&self) -> String {
        self.doc.version().as_code().to_string()
    }

    #[getter]
    fn entity_count(&self) -> usize {
        self.doc.entity_count()
    }

    #[getter]
    fn layer_count(&self) -> usize {
        self.doc.layers.len()
    }

    fn layer_names(&self) -> Vec<String> {
        self.doc.layers.iter().map(|l| l.name.clone()).collect()
    }

    #[pyo3(signature = (name, aci = 7))]
    fn add_layer(&mut self, name: &str, aci: u8) -> String {
        self.doc.ensure_layer(name, Color::from_aci(aci)).to_hex()
    }

    #[pyo3(signature = (start, end, layer = None))]
    fn add_line(
        &mut self,
        start: (f64, f64, f64),
        end: (f64, f64, f64),
        layer: Option<&str>,
    ) -> String {
        let mut ms = self.doc.model_space_mut();
        let mut ent = ms.add_line(start, end);
        if let Some(l) = layer {
            ent = ent.layer(l);
        }
        ent.handle().to_hex()
    }

    #[pyo3(signature = (center, radius, layer = None))]
    fn add_circle(
        &mut self,
        center: (f64, f64, f64),
        radius: f64,
        layer: Option<&str>,
    ) -> String {
        let mut ms = self.doc.model_space_mut();
        let mut ent = ms.add_circle(center, radius);
        if let Some(l) = layer {
            ent = ent.layer(l);
        }
        ent.handle().to_hex()
    }

    #[pyo3(signature = (points, closed = true, layer = None))]
    fn add_lwpolyline(
        &mut self,
        points: Vec<(f64, f64)>,
        closed: bool,
        layer: Option<&str>,
    ) -> String {
        let verts: Vec<LwVertex> = points
            .into_iter()
            .map(|(x, y)| LwVertex::new(x, y))
            .collect();
        let mut ms = self.doc.model_space_mut();
        let mut ent = ms.add_lwpolyline(verts, closed);
        if let Some(l) = layer {
            ent = ent.layer(l);
        }
        ent.handle().to_hex()
    }

    #[pyo3(signature = (position, text, height, layer = None))]
    fn add_text(
        &mut self,
        position: (f64, f64, f64),
        text: &str,
        height: f64,
        layer: Option<&str>,
    ) -> String {
        let mut ms = self.doc.model_space_mut();
        let mut ent = ms.add_text(position, text, height);
        if let Some(l) = layer {
            ent = ent.layer(l);
        }
        ent.handle().to_hex()
    }

    #[pyo3(signature = (dx, dy, dz = 0.0))]
    fn translate_all(&mut self, dx: f64, dy: f64, dz: f64) {
        self.doc
            .transform_model_space(Mat4::translation(dx, dy, dz));
    }

    #[pyo3(signature = (sx, sy, sz))]
    fn scale_all(&mut self, sx: f64, sy: f64, sz: f64) {
        self.doc.transform_model_space(Mat4::scale(sx, sy, sz));
    }

    fn rotate_z_all(&mut self, angle_rad: f64) {
        self.doc
            .transform_model_space(Mat4::rotation_z(angle_rad));
    }

    fn explode_entity(&mut self, handle_hex: &str) -> PyResult<Vec<String>> {
        let h = Handle::from_hex(handle_hex).ok_or_else(|| py_err("invalid hex handle"))?;
        let handles = self.doc.explode_entity(h).map_err(py_err)?;
        Ok(handles.into_iter().map(|x| x.to_hex()).collect())
    }

    fn purge_json(&mut self) -> PyResult<String> {
        serde_json::to_string(&self.doc.purge()).map_err(py_err)
    }

    #[pyo3(signature = (repair = false))]
    fn audit_json(&mut self, repair: bool) -> PyResult<String> {
        serde_json::to_string(&self.doc.audit(repair)).map_err(py_err)
    }

    fn summary_json(&self) -> PyResult<String> {
        let summary = PySummary {
            version: self.doc.version().as_code().to_string(),
            entity_count: self.doc.entity_count(),
            model_space_count: self.doc.model_space().len(),
            paper_space_count: self.doc.paper_space().len(),
            block_count: self.doc.blocks.len(),
            layer_count: self.doc.layers.len(),
            layers: self.layer_names(),
            bounds: self
                .doc
                .bounding_box()
                .map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]),
        };
        serde_json::to_string(&summary).map_err(py_err)
    }

    #[pyo3(signature = (curve_segments = None))]
    fn tessellate_json(&self, curve_segments: Option<usize>) -> PyResult<String> {
        let mut opts = TessellationOptions::default();
        if let Some(seg) = curve_segments {
            opts.curve_segments = seg.clamp(4, 1024);
        }
        let scene = tessellate_document(&self.doc, &opts);
        serde_json::to_string(&scene).map_err(py_err)
    }

    #[pyo3(signature = (light_bg = false, width = 1024.0, height = 768.0))]
    fn to_svg(&self, light_bg: bool, width: f64, height: f64) -> String {
        let mut opts = if light_bg {
            SvgOptions::light_background()
        } else {
            SvgOptions::default()
        };
        opts.width = width;
        opts.height = height;
        crust_to_svg(&self.doc, &opts)
    }

    fn to_geojson(&self) -> String {
        crust_to_geojson(&self.doc, &TessellationOptions::default())
    }

    fn list_layouts_json(&self) -> PyResult<String> {
        let layouts = list_layouts(&self.doc);
        serde_json::to_string(&layouts).map_err(py_err)
    }

    #[pyo3(signature = (options_json = None, ctb_bytes = None))]
    fn plot<'py>(
        &self,
        py: Python<'py>,
        options_json: Option<&str>,
        ctb_bytes: Option<&[u8]>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let opts = PlotOptions::from_json_with_ctb(options_json, ctb_bytes).map_err(py_err)?;
        let bytes = plot_document(&self.doc, &opts).map_err(py_err)?;
        Ok(PyBytes::new(py, &bytes))
    }
}

#[pymodule]
fn _crust_py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyCadDocument>()?;
    m.add_function(wrap_pyfunction!(detect_format, m)?)?;
    Ok(())
}
