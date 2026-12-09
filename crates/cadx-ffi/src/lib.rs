//! Stable C ABI and C++17 wrapper target for `cadx`.
//!
//! All functions validate pointers, catch panics at the FFI boundary, and populate a
//! thread-local error buffer readable via [`cadx_last_error`].

#![allow(clippy::missing_safety_doc)]

use cadx::entities::LwVertex;
use cadx::{
    list_layouts, plot_document, read_bytes, read_file as cadx_read_file, tessellate_document,
    to_geojson as cadx_to_geojson, to_svg as cadx_to_svg, write_bytes, write_file, CadVersion,
    Color, Document, FileFormat, Mat4, PlotOptions, ReadOptions, SvgOptions, TessellationOptions,
};
use serde::Serialize;
use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

fn set_last_error(msg: &str) {
    let clean = msg.replace('\0', " ");
    let cstr = CString::new(clean).unwrap_or_else(|_| CString::new("unknown FFI error").unwrap());
    LAST_ERROR.with(|cell| {
        *cell.borrow_mut() = Some(cstr);
    });
}

fn clear_last_error() {
    LAST_ERROR.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

fn cstr_to_str<'a>(ptr: *const c_char, param: &str) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err(format!("null pointer for {param}"));
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|e| format!("invalid UTF-8 in {param}: {e}"))
}

fn alloc_c_string(s: &str) -> *mut c_char {
    let clean = s.replace('\0', "");
    match CString::new(clean) {
        Ok(c) => c.into_raw(),
        Err(e) => {
            set_last_error(&e.to_string());
            ptr::null_mut()
        }
    }
}

/// Opaque CAD document handle managed by `cadx_doc_new` / `cadx_doc_free`.
pub struct CadxDocument {
    doc: Document,
}

/// Heap-allocated byte buffer returned by serialization APIs; release with [`cadx_bytes_free`].
#[repr(C)]
pub struct CadxBytes {
    pub data: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl CadxBytes {
    fn from_vec(mut v: Vec<u8>) -> Self {
        let out = Self {
            data: v.as_mut_ptr(),
            len: v.len(),
            cap: v.capacity(),
        };
        std::mem::forget(v);
        out
    }

    const fn empty() -> Self {
        Self {
            data: ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }
}

/// Output format selector for C FFI export functions.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CadxFormat {
    Dwg = 0,
    DxfAscii = 1,
    DxfBinary = 2,
}

#[derive(Serialize)]
struct FfiSummary {
    version: String,
    entity_count: usize,
    model_space_count: usize,
    paper_space_count: usize,
    block_count: usize,
    layer_count: usize,
    bounds: Option<[f64; 6]>,
}

/// Returns the thread-local error message from the last failed C API call, or `NULL` if none.
///
/// The returned pointer remains valid until the next `cadx_*` call on the same thread.
#[unsafe(no_mangle)]
pub extern "C" fn cadx_last_error() -> *const c_char {
    LAST_ERROR.with(|cell| match &*cell.borrow() {
        Some(c) => c.as_ptr(),
        None => ptr::null(),
    })
}

/// Frees a NUL-terminated string allocated by `cadx_*` functions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_string_free(s: *mut c_char) {
    if !s.is_null() {
        unsafe {
            let _ = CString::from_raw(s);
        }
    }
}

/// Frees a [`CadxBytes`] buffer returned by serialization functions.
#[unsafe(no_mangle)]
pub extern "C" fn cadx_bytes_free(buf: CadxBytes) {
    if !buf.data.is_null() && buf.cap > 0 {
        unsafe {
            let _ = Vec::from_raw_parts(buf.data, buf.len, buf.cap);
        }
    }
}

/// Detects CAD container format (`"DWG ..."`, `"DXF (ASCII) ..."`, or `"DXF (Binary) ..."`).
/// Caller must free the returned string via [`cadx_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_detect_format(data: *const u8, len: usize) -> *mut c_char {
    clear_last_error();
    match catch_unwind(|| {
        if data.is_null() {
            set_last_error("null input buffer");
            return ptr::null_mut();
        }
        let slice = unsafe { std::slice::from_raw_parts(data, len) };
        match cadx::detect_format(slice) {
            Ok(fmt) => alloc_c_string(&fmt.to_string()),
            Err(e) => {
                set_last_error(&e.to_string());
                ptr::null_mut()
            }
        }
    }) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_detect_format");
            ptr::null_mut()
        }
    }
}

/// Creates a new empty CAD document (`version_code` may be `NULL` for default `"AC1032"` / `R2018`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_new(version_code: *const c_char) -> *mut CadxDocument {
    clear_last_error();
    match catch_unwind(|| {
        let ver = if version_code.is_null() {
            CadVersion::R2018
        } else {
            let s = match cstr_to_str(version_code, "version_code") {
                Ok(v) => v,
                Err(e) => {
                    set_last_error(&e);
                    return ptr::null_mut();
                }
            };
            match CadVersion::from_code(s) {
                Some(v) => v,
                None => {
                    set_last_error(&format!("unsupported CAD version '{s}'"));
                    return ptr::null_mut();
                }
            }
        };
        Box::into_raw(Box::new(CadxDocument {
            doc: Document::new(ver),
        }))
    }) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_doc_new");
            ptr::null_mut()
        }
    }
}

/// Frees a document allocated by `cadx_doc_new`, `cadx_doc_from_bytes`, or `cadx_doc_from_file`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_free(doc: *mut CadxDocument) {
    if !doc.is_null() {
        unsafe {
            let _ = Box::from_raw(doc);
        }
    }
}

/// Parses a DWG or DXF byte buffer into a [`CadxDocument`]. `password` may be `NULL`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_from_bytes(
    data: *const u8,
    len: usize,
    password: *const c_char,
) -> *mut CadxDocument {
    clear_last_error();
    match catch_unwind(|| {
        if data.is_null() {
            set_last_error("null input buffer");
            return ptr::null_mut();
        }
        let slice = unsafe { std::slice::from_raw_parts(data, len) };
        let mut opts = ReadOptions::lenient();
        if !password.is_null() {
            match cstr_to_str(password, "password") {
                Ok(p) => opts.password = Some(p.to_string()),
                Err(e) => {
                    set_last_error(&e);
                    return ptr::null_mut();
                }
            }
        }
        match read_bytes(slice, &opts) {
            Ok(res) => Box::into_raw(Box::new(CadxDocument { doc: res.document })),
            Err(e) => {
                set_last_error(&e.to_string());
                ptr::null_mut()
            }
        }
    }) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_doc_from_bytes");
            ptr::null_mut()
        }
    }
}

/// Reads a DWG or DXF file from disk. `password` may be `NULL`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_from_file(
    path: *const c_char,
    password: *const c_char,
) -> *mut CadxDocument {
    clear_last_error();
    match catch_unwind(|| {
        let p = match cstr_to_str(path, "path") {
            Ok(s) => s,
            Err(e) => {
                set_last_error(&e);
                return ptr::null_mut();
            }
        };
        let mut opts = ReadOptions::lenient();
        if !password.is_null() {
            match cstr_to_str(password, "password") {
                Ok(pw) => opts.password = Some(pw.to_string()),
                Err(e) => {
                    set_last_error(&e);
                    return ptr::null_mut();
                }
            }
        }
        match cadx_read_file(p, &opts) {
            Ok(res) => Box::into_raw(Box::new(CadxDocument { doc: res.document })),
            Err(e) => {
                set_last_error(&e.to_string());
                ptr::null_mut()
            }
        }
    }) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_doc_from_file");
            ptr::null_mut()
        }
    }
}

/// Serializes `doc` to bytes in `format` and `version_code` (`NULL` uses document version).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_to_bytes(
    doc: *const CadxDocument,
    format: CadxFormat,
    version_code: *const c_char,
) -> CadxBytes {
    clear_last_error();
    match catch_unwind(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return CadxBytes::empty();
        }
        let d = unsafe { &(*doc).doc };
        let ver = if version_code.is_null() {
            d.version()
        } else {
            let s = match cstr_to_str(version_code, "version_code") {
                Ok(v) => v,
                Err(e) => {
                    set_last_error(&e);
                    return CadxBytes::empty();
                }
            };
            match CadVersion::from_code(s) {
                Some(v) => v,
                None => {
                    set_last_error(&format!("unsupported CAD version '{s}'"));
                    return CadxBytes::empty();
                }
            }
        };
        let target = match format {
            CadxFormat::Dwg => FileFormat::Dwg(ver),
            CadxFormat::DxfAscii => FileFormat::DxfAscii(ver),
            CadxFormat::DxfBinary => FileFormat::DxfBinary(ver),
        };
        match write_bytes(d, target) {
            Ok(v) => CadxBytes::from_vec(v),
            Err(e) => {
                set_last_error(&e.to_string());
                CadxBytes::empty()
            }
        }
    }) {
        Ok(b) => b,
        Err(_) => {
            set_last_error("panic in cadx_doc_to_bytes");
            CadxBytes::empty()
        }
    }
}

/// Saves `doc` directly to `path`. Returns `0` on success, `-1` on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_save_file(
    doc: *const CadxDocument,
    path: *const c_char,
    format: CadxFormat,
    version_code: *const c_char,
) -> c_int {
    clear_last_error();
    match catch_unwind(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return -1;
        }
        let d = unsafe { &(*doc).doc };
        let p = match cstr_to_str(path, "path") {
            Ok(s) => s,
            Err(e) => {
                set_last_error(&e);
                return -1;
            }
        };
        let ver = if version_code.is_null() {
            d.version()
        } else {
            let s = match cstr_to_str(version_code, "version_code") {
                Ok(v) => v,
                Err(e) => {
                    set_last_error(&e);
                    return -1;
                }
            };
            match CadVersion::from_code(s) {
                Some(v) => v,
                None => {
                    set_last_error(&format!("unsupported CAD version '{s}'"));
                    return -1;
                }
            }
        };
        let target = match format {
            CadxFormat::Dwg => FileFormat::Dwg(ver),
            CadxFormat::DxfAscii => FileFormat::DxfAscii(ver),
            CadxFormat::DxfBinary => FileFormat::DxfBinary(ver),
        };
        match write_file(d, p, target) {
            Ok(()) => 0,
            Err(e) => {
                set_last_error(&e.to_string());
                -1
            }
        }
    }) {
        Ok(r) => r,
        Err(_) => {
            set_last_error("panic in cadx_doc_save_file");
            -1
        }
    }
}

/// Returns active format version code (`"AC1032"`, etc.). Free with [`cadx_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_version_code(doc: *const CadxDocument) -> *mut c_char {
    clear_last_error();
    if doc.is_null() {
        set_last_error("null doc pointer");
        return ptr::null_mut();
    }
    let d = unsafe { &(*doc).doc };
    alloc_c_string(d.version().as_code())
}

/// Returns total entity count across all blocks and spaces.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_entity_count(doc: *const CadxDocument) -> usize {
    if doc.is_null() {
        return 0;
    }
    unsafe { (*doc).doc.entity_count() }
}

/// Returns total layer count in the `LAYER` table.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_layer_count(doc: *const CadxDocument) -> usize {
    if doc.is_null() {
        return 0;
    }
    unsafe { (*doc).doc.layers.len() }
}

/// Ensures a layer exists with AutoCAD Color Index (`1..=255`). Returns `0` on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_add_layer(
    doc: *mut CadxDocument,
    name: *const c_char,
    aci: u8,
) -> c_int {
    clear_last_error();
    match catch_unwind(AssertUnwindSafe(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return -1;
        }
        let lname = match cstr_to_str(name, "name") {
            Ok(s) => s,
            Err(e) => {
                set_last_error(&e);
                return -1;
            }
        };
        unsafe { (*doc).doc.ensure_layer(lname, Color::from_aci(aci)) };
        0
    })) {
        Ok(r) => r,
        Err(_) => {
            set_last_error("panic in cadx_doc_add_layer");
            -1
        }
    }
}

/// Adds a 3D line to `*Model_Space` on `layer` (`NULL` defaults to `"0"`). Returns `0` on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_add_line(
    doc: *mut CadxDocument,
    x1: f64,
    y1: f64,
    z1: f64,
    x2: f64,
    y2: f64,
    z2: f64,
    layer: *const c_char,
) -> c_int {
    clear_last_error();
    match catch_unwind(AssertUnwindSafe(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return -1;
        }
        let d = unsafe { &mut (*doc).doc };
        let mut ms = d.model_space_mut();
        let ent = ms.add_line((x1, y1, z1), (x2, y2, z2));
        if !layer.is_null() {
            match cstr_to_str(layer, "layer") {
                Ok(l) => {
                    let _ = ent.layer(l);
                }
                Err(e) => {
                    set_last_error(&e);
                    return -1;
                }
            }
        }
        0
    })) {
        Ok(r) => r,
        Err(_) => {
            set_last_error("panic in cadx_doc_add_line");
            -1
        }
    }
}

/// Adds a circle to `*Model_Space` on `layer` (`NULL` defaults to `"0"`). Returns `0` on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_add_circle(
    doc: *mut CadxDocument,
    cx: f64,
    cy: f64,
    cz: f64,
    radius: f64,
    layer: *const c_char,
) -> c_int {
    clear_last_error();
    match catch_unwind(AssertUnwindSafe(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return -1;
        }
        let d = unsafe { &mut (*doc).doc };
        let mut ms = d.model_space_mut();
        let ent = ms.add_circle((cx, cy, cz), radius);
        if !layer.is_null() {
            match cstr_to_str(layer, "layer") {
                Ok(l) => {
                    let _ = ent.layer(l);
                }
                Err(e) => {
                    set_last_error(&e);
                    return -1;
                }
            }
        }
        0
    })) {
        Ok(r) => r,
        Err(_) => {
            set_last_error("panic in cadx_doc_add_circle");
            -1
        }
    }
}

/// Adds a `TEXT` entity to `*Model_Space` on `layer` (`NULL` defaults to `"0"`). Returns `0` on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_add_text(
    doc: *mut CadxDocument,
    x: f64,
    y: f64,
    z: f64,
    text: *const c_char,
    height: f64,
    layer: *const c_char,
) -> c_int {
    clear_last_error();
    match catch_unwind(AssertUnwindSafe(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return -1;
        }
        let txt = match cstr_to_str(text, "text") {
            Ok(s) => s,
            Err(e) => {
                set_last_error(&e);
                return -1;
            }
        };
        let d = unsafe { &mut (*doc).doc };
        let mut ms = d.model_space_mut();
        let ent = ms.add_text((x, y, z), txt, height);
        if !layer.is_null() {
            match cstr_to_str(layer, "layer") {
                Ok(l) => {
                    let _ = ent.layer(l);
                }
                Err(e) => {
                    set_last_error(&e);
                    return -1;
                }
            }
        }
        0
    })) {
        Ok(r) => r,
        Err(_) => {
            set_last_error("panic in cadx_doc_add_text");
            -1
        }
    }
}

/// Adds a closed or open `LWPOLYLINE` from flat `[x0, y0, ...]` coordinates (`vertex_count` vertices).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_add_lwpolyline(
    doc: *mut CadxDocument,
    xy_flat: *const f64,
    vertex_count: usize,
    closed: bool,
    layer: *const c_char,
) -> c_int {
    clear_last_error();
    match catch_unwind(AssertUnwindSafe(|| {
        if doc.is_null() || xy_flat.is_null() {
            set_last_error("null pointer argument");
            return -1;
        }
        let slice = unsafe { std::slice::from_raw_parts(xy_flat, vertex_count * 2) };
        let verts: Vec<LwVertex> = slice
            .chunks_exact(2)
            .map(|c| LwVertex::new(c[0], c[1]))
            .collect();
        let d = unsafe { &mut (*doc).doc };
        let mut ms = d.model_space_mut();
        let ent = ms.add_lwpolyline(verts, closed);
        if !layer.is_null() {
            match cstr_to_str(layer, "layer") {
                Ok(l) => {
                    let _ = ent.layer(l);
                }
                Err(e) => {
                    set_last_error(&e);
                    return -1;
                }
            }
        }
        0
    })) {
        Ok(r) => r,
        Err(_) => {
            set_last_error("panic in cadx_doc_add_lwpolyline");
            -1
        }
    }
}

/// Translates all entities in `*Model_Space` by `(dx, dy, dz)`. Returns `0` on success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_translate_all(
    doc: *mut CadxDocument,
    dx: f64,
    dy: f64,
    dz: f64,
) -> c_int {
    if doc.is_null() {
        set_last_error("null doc pointer");
        return -1;
    }
    unsafe {
        (*doc)
            .doc
            .transform_model_space(Mat4::translation(dx, dy, dz));
    }
    0
}

/// Removes unreferenced symbol table entries. Returns total removed entries, or `-1` on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_purge(doc: *mut CadxDocument) -> c_int {
    clear_last_error();
    if doc.is_null() {
        set_last_error("null doc pointer");
        return -1;
    }
    unsafe { (*doc).doc.purge().total_removed() as c_int }
}

/// Audits (and optionally repairs) the database; returns JSON `AuditReport`. Free via [`cadx_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_audit_json(
    doc: *mut CadxDocument,
    repair: bool,
) -> *mut c_char {
    clear_last_error();
    match catch_unwind(AssertUnwindSafe(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return ptr::null_mut();
        }
        let report = unsafe { (*doc).doc.audit(repair) };
        match serde_json::to_string(&report) {
            Ok(json) => alloc_c_string(&json),
            Err(e) => {
                set_last_error(&e.to_string());
                ptr::null_mut()
            }
        }
    })) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_doc_audit_json");
            ptr::null_mut()
        }
    }
}

/// Returns JSON summary (version, counts, bounds). Free via [`cadx_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_summary_json(doc: *const CadxDocument) -> *mut c_char {
    clear_last_error();
    match catch_unwind(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return ptr::null_mut();
        }
        let d = unsafe { &(*doc).doc };
        let s = FfiSummary {
            version: d.version().as_code().to_string(),
            entity_count: d.entity_count(),
            model_space_count: d.model_space().len(),
            paper_space_count: d.paper_space().len(),
            block_count: d.blocks.len(),
            layer_count: d.layers.len(),
            bounds: d
                .bounding_box()
                .map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]),
        };
        match serde_json::to_string(&s) {
            Ok(json) => alloc_c_string(&json),
            Err(e) => {
                set_last_error(&e.to_string());
                ptr::null_mut()
            }
        }
    }) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_doc_summary_json");
            ptr::null_mut()
        }
    }
}

/// Exports the drawing as standalone SVG XML. Free via [`cadx_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_to_svg(
    doc: *const CadxDocument,
    light_bg: bool,
    width: f64,
    height: f64,
) -> *mut c_char {
    clear_last_error();
    match catch_unwind(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return ptr::null_mut();
        }
        let d = unsafe { &(*doc).doc };
        let mut opts = if light_bg {
            SvgOptions::light_background()
        } else {
            SvgOptions::default()
        };
        if width > 0.0 {
            opts.width = width;
        }
        if height > 0.0 {
            opts.height = height;
        }
        alloc_c_string(&cadx_to_svg(d, &opts))
    }) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_doc_to_svg");
            ptr::null_mut()
        }
    }
}

/// Exports the drawing as a GeoJSON FeatureCollection. Free via [`cadx_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_to_geojson(doc: *const CadxDocument) -> *mut c_char {
    clear_last_error();
    match catch_unwind(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return ptr::null_mut();
        }
        let d = unsafe { &(*doc).doc };
        alloc_c_string(&cadx_to_geojson(d, &TessellationOptions::default()))
    }) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_doc_to_geojson");
            ptr::null_mut()
        }
    }
}

/// Tessellates the drawing into paths + meshes (`curve_segments = 0` uses default 64) and returns JSON.
/// Free via [`cadx_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_tessellate_json(
    doc: *const CadxDocument,
    curve_segments: usize,
) -> *mut c_char {
    clear_last_error();
    match catch_unwind(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return ptr::null_mut();
        }
        let d = unsafe { &(*doc).doc };
        let mut opts = TessellationOptions::default();
        if curve_segments > 0 {
            opts.curve_segments = curve_segments.clamp(4, 1024);
        }
        let scene = tessellate_document(d, &opts);
        match serde_json::to_string(&scene) {
            Ok(json) => alloc_c_string(&json),
            Err(e) => {
                set_last_error(&e.to_string());
                ptr::null_mut()
            }
        }
    }) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_doc_tessellate_json");
            ptr::null_mut()
        }
    }
}

/// Lists available Model Space and Paper Space layouts as a JSON array.
/// Free via [`cadx_string_free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_list_layouts_json(
    doc: *const CadxDocument,
) -> *mut c_char {
    clear_last_error();
    match catch_unwind(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return ptr::null_mut();
        }
        let d = unsafe { &(*doc).doc };
        let layouts = list_layouts(d);
        match serde_json::to_string(&layouts) {
            Ok(json) => alloc_c_string(&json),
            Err(e) => {
                set_last_error(&e.to_string());
                ptr::null_mut()
            }
        }
    }) {
        Ok(p) => p,
        Err(_) => {
            set_last_error("panic in cadx_doc_list_layouts_json");
            ptr::null_mut()
        }
    }
}

/// Plots `doc` according to optional JSON options (`NULL` = A4 Model Space PDF)
/// and optional `.ctb`/`.stb` bytes (`ctb_data = NULL` / `ctb_len = 0` to omit).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_plot_with_ctb(
    doc: *const CadxDocument,
    options_json: *const c_char,
    ctb_data: *const u8,
    ctb_len: usize,
) -> CadxBytes {
    clear_last_error();
    match catch_unwind(|| {
        if doc.is_null() {
            set_last_error("null doc pointer");
            return CadxBytes::empty();
        }
        let d = unsafe { &(*doc).doc };
        let opts_str = if options_json.is_null() {
            None
        } else {
            match cstr_to_str(options_json, "options_json") {
                Ok(s) => Some(s),
                Err(e) => {
                    set_last_error(&e);
                    return CadxBytes::empty();
                }
            }
        };
        let ctb_slice = if !ctb_data.is_null() && ctb_len > 0 {
            Some(unsafe { std::slice::from_raw_parts(ctb_data, ctb_len) })
        } else {
            None
        };
        let opts = match PlotOptions::from_json_with_ctb(opts_str, ctb_slice) {
            Ok(o) => o,
            Err(e) => {
                set_last_error(&e.to_string());
                return CadxBytes::empty();
            }
        };
        match plot_document(d, &opts) {
            Ok(bytes) => CadxBytes::from_vec(bytes),
            Err(e) => {
                set_last_error(&e.to_string());
                CadxBytes::empty()
            }
        }
    }) {
        Ok(b) => b,
        Err(_) => {
            set_last_error("panic in cadx_doc_plot_with_ctb");
            CadxBytes::empty()
        }
    }
}

/// Plots `doc` according to optional JSON options (`NULL` = A4 Model Space PDF).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cadx_doc_plot(
    doc: *const CadxDocument,
    options_json: *const c_char,
) -> CadxBytes {
    unsafe { cadx_doc_plot_with_ctb(doc, options_json, ptr::null(), 0) }
}
