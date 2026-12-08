//! ASCII and Binary DXF tokenizers and low-level writers.

use crust_core::codepage::{unescape_autocad_unicode, CodePage};
use crust_core::error::{CadError, ReadOptions, Result};
use crust_core::version::CadVersion;
use std::io::Write as _;

/// 22-byte header sentinel identifying an AutoCAD Binary DXF file.
pub const BINARY_DXF_SENTINEL: &[u8; 22] = b"AutoCAD Binary DXF\r\n\x1a\x00";

/// Typed value carried by a single DXF group token.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenValue {
    String(String),
    Int16(i16),
    Int32(i32),
    Int64(i64),
    Real(f64),
    Bool(bool),
    Binary(Vec<u8>),
}

impl TokenValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn into_string(self) -> String {
        match self {
            Self::String(s) => s,
            Self::Int16(v) => v.to_string(),
            Self::Int32(v) => v.to_string(),
            Self::Int64(v) => v.to_string(),
            Self::Real(v) => v.to_string(),
            Self::Bool(b) => if b { "1" } else { "0" }.to_string(),
            Self::Binary(b) => hex_encode(&b),
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Real(v) => Some(*v),
            Self::Int16(v) => Some(f64::from(*v)),
            Self::Int32(v) => Some(f64::from(*v)),
            Self::Int64(v) => Some(*v as f64),
            Self::String(s) => s.trim().parse::<f64>().ok(),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Self::Binary(_) => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            Self::Int32(v) => Some(*v),
            Self::Int16(v) => Some(i32::from(*v)),
            Self::Int64(v) => i32::try_from(*v).ok(),
            Self::Bool(b) => Some(i32::from(*b)),
            Self::Real(v) => Some(*v as i32),
            Self::String(s) => s.trim().parse::<i32>().ok(),
            Self::Binary(_) => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int64(v) => Some(*v),
            Self::Int32(v) => Some(i64::from(*v)),
            Self::Int16(v) => Some(i64::from(*v)),
            Self::Bool(b) => Some(i64::from(*b)),
            Self::Real(v) => Some(*v as i64),
            Self::String(s) => s.trim().parse::<i64>().ok(),
            Self::Binary(_) => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Int16(v) => Some(*v != 0),
            Self::Int32(v) => Some(*v != 0),
            Self::Int64(v) => Some(*v != 0),
            Self::Real(v) => Some(*v != 0.0),
            Self::String(s) => Some(s.trim() != "0" && !s.trim().is_empty()),
            Self::Binary(_) => None,
        }
    }

    pub fn as_bytes(&self) -> Option<Vec<u8>> {
        match self {
            Self::Binary(b) => Some(b.clone()),
            Self::String(s) => hex_decode(s).ok(),
            _ => None,
        }
    }
}

/// Single `(group_code, value)` DXF pair.
#[derive(Debug, Clone, PartialEq)]
pub struct DxfToken {
    pub code: i32,
    pub value: TokenValue,
}

/// DXF value data kind determined from AutoCAD's standard group code ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupValueKind {
    String,
    Real,
    Int16,
    Int32,
    Int64,
    Bool,
    Binary,
}

/// Maps any AutoCAD DXF group code to its expected typed payload kind.
pub const fn group_value_kind(code: i32) -> GroupValueKind {
    match code {
        0..=9
        | 100
        | 102
        | 105
        | 300..=309
        | 320..=369
        | 390..=399
        | 410..=419
        | 430..=439
        | 470..=481
        | 999..=1003
        | 1005..=1009 => GroupValueKind::String,
        10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => GroupValueKind::Real,
        60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
            GroupValueKind::Int16
        }
        90..=99 | 420..=429 | 440..=459 | 1071 => GroupValueKind::Int32,
        160..=169 => GroupValueKind::Int64,
        290..=299 => GroupValueKind::Bool,
        310..=319 | 1004 => GroupValueKind::Binary,
        _ => GroupValueKind::String,
    }
}

/// Returns `true` if `data` begins with the 22-byte Binary DXF header sentinel.
pub fn is_binary_dxf(data: &[u8]) -> bool {
    data.len() >= BINARY_DXF_SENTINEL.len() && &data[..BINARY_DXF_SENTINEL.len()] == BINARY_DXF_SENTINEL
}

/// Tokenizes either ASCII or Binary DXF input into typed [`DxfToken`] records.
pub fn tokenize_dxf(data: &[u8], opts: &ReadOptions) -> Result<Vec<DxfToken>> {
    if data.len() > opts.max_file_size {
        return Err(CadError::LimitExceeded(format!(
            "DXF file size {} exceeds limit {}",
            data.len(),
            opts.max_file_size
        )));
    }
    if is_binary_dxf(data) {
        tokenize_binary_dxf(data, opts)
    } else {
        tokenize_ascii_dxf(data, opts)
    }
}

fn detect_ascii_encoding(data: &[u8]) -> (bool, CodePage) {
    let scan_len = data.len().min(64 * 1024);
    let slice = &data[..scan_len];
    let mut uses_utf8 = true;
    let mut codepage = CodePage::Ansi1252;

    let text = String::from_utf8_lossy(slice);
    let mut lines = text.lines();
    while let Some(code_line) = lines.next() {
        let trimmed = code_line.trim();
        let Some(val_line) = lines.next() else {
            break;
        };
        if trimmed == "9" {
            let var = val_line.trim();
            if var.eq_ignore_ascii_case("$ACADVER") {
                if let Some(_c2) = lines.next() {
                    if let Some(ver_val) = lines.next() {
                        if let Some(ver) = CadVersion::from_code(ver_val.trim()) {
                            uses_utf8 = ver.uses_utf8_dxf();
                        }
                    }
                }
            } else if var.eq_ignore_ascii_case("$DWGCODEPAGE") {
                if let Some(_c2) = lines.next() {
                    if let Some(cp_val) = lines.next() {
                        codepage = CodePage::from_dxf_name(cp_val.trim());
                    }
                }
            }
        } else if trimmed == "0" && val_line.trim().eq_ignore_ascii_case("ENDSEC") {
            break;
        }
    }
    (uses_utf8, codepage)
}

fn decode_dxf_string(raw: &[u8], uses_utf8: bool, codepage: CodePage) -> String {
    let decoded = if uses_utf8 {
        String::from_utf8_lossy(raw).into_owned()
    } else {
        codepage.decode_bytes(raw)
    };
    unescape_autocad_unicode(&decoded)
}

fn tokenize_ascii_dxf(data: &[u8], opts: &ReadOptions) -> Result<Vec<DxfToken>> {
    // Strip optional UTF-8 BOM
    let data = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    let (uses_utf8, codepage) = detect_ascii_encoding(data);

    let mut tokens = Vec::new();
    let mut pos = 0usize;
    let len = data.len();

    let next_line = |cursor: &mut usize| -> Option<&[u8]> {
        if *cursor >= len {
            return None;
        }
        let start = *cursor;
        let mut end = start;
        while end < len && data[end] != b'\n' {
            end += 1;
        }
        *cursor = if end < len { end + 1 } else { len };
        if end > start && data[end - 1] == b'\r' {
            end -= 1;
        }
        Some(&data[start..end])
    };

    while let Some(code_bytes) = next_line(&mut pos) {
        let code_str = std::str::from_utf8(code_bytes)
            .map_err(|_| CadError::InvalidFormat("non-UTF8 DXF group code".to_string()))?
            .trim();
        if code_str.is_empty() {
            continue;
        }
        let code: i32 = code_str.parse::<i32>().map_err(|_| {
            CadError::InvalidFormat(format!("invalid DXF group code '{code_str}'"))
        })?;
        let Some(val_bytes) = next_line(&mut pos) else {
            break;
        };

        // Ignore 999 comments outside payloads
        if code == 999 {
            continue;
        }

        let value = match group_value_kind(code) {
            GroupValueKind::String => {
                TokenValue::String(decode_dxf_string(val_bytes, uses_utf8, codepage))
            }
            GroupValueKind::Real => {
                let s = std::str::from_utf8(val_bytes)
                    .map_err(|_| CadError::InvalidFormat("invalid float bytes".to_string()))?
                    .trim();
                let v = s.parse::<f64>().map_err(|_| {
                    CadError::InvalidFormat(format!("invalid real '{s}' for code {code}"))
                })?;
                TokenValue::Real(v)
            }
            GroupValueKind::Int16 => {
                let s = std::str::from_utf8(val_bytes)
                    .map_err(|_| CadError::InvalidFormat("invalid i16 bytes".to_string()))?
                    .trim();
                let v = s.parse::<i32>().map_err(|_| {
                    CadError::InvalidFormat(format!("invalid int16 '{s}' for code {code}"))
                })?;
                TokenValue::Int16(v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16)
            }
            GroupValueKind::Int32 => {
                let s = std::str::from_utf8(val_bytes)
                    .map_err(|_| CadError::InvalidFormat("invalid i32 bytes".to_string()))?
                    .trim();
                let v = s.parse::<i32>().map_err(|_| {
                    CadError::InvalidFormat(format!("invalid int32 '{s}' for code {code}"))
                })?;
                TokenValue::Int32(v)
            }
            GroupValueKind::Int64 => {
                let s = std::str::from_utf8(val_bytes)
                    .map_err(|_| CadError::InvalidFormat("invalid i64 bytes".to_string()))?
                    .trim();
                let v = s.parse::<i64>().map_err(|_| {
                    CadError::InvalidFormat(format!("invalid int64 '{s}' for code {code}"))
                })?;
                TokenValue::Int64(v)
            }
            GroupValueKind::Bool => {
                let s = std::str::from_utf8(val_bytes)
                    .map_err(|_| CadError::InvalidFormat("invalid bool bytes".to_string()))?
                    .trim();
                TokenValue::Bool(s != "0" && !s.eq_ignore_ascii_case("false"))
            }
            GroupValueKind::Binary => {
                let s = std::str::from_utf8(val_bytes)
                    .map_err(|_| CadError::InvalidFormat("invalid binary hex bytes".to_string()))?
                    .trim();
                TokenValue::Binary(hex_decode(s)?)
            }
        };

        let is_eof = code == 0
            && matches!(&value, TokenValue::String(s) if s.trim().eq_ignore_ascii_case("EOF"));
        tokens.push(DxfToken { code, value });
        if tokens.len() > opts.max_elements {
            return Err(CadError::LimitExceeded(
                "DXF token count exceeds configured limit".to_string(),
            ));
        }
        if is_eof {
            break;
        }
    }

    Ok(tokens)
}

fn tokenize_binary_dxf(data: &[u8], opts: &ReadOptions) -> Result<Vec<DxfToken>> {
    let mut pos = BINARY_DXF_SENTINEL.len();
    if pos >= data.len() {
        return Err(CadError::InvalidFormat("truncated binary DXF".to_string()));
    }

    // R13+ binary DXF uses 2-byte LE group codes (`00 00 SECTION\0`), R12 uses 1-byte (`00 SECTION\0`)
    let two_byte_codes = data.len() >= pos + 2 && data[pos] == 0 && data[pos + 1] == 0;

    let mut uses_utf8 = false;
    let mut codepage = CodePage::Ansi1252;
    let mut active_var: Option<String> = None;
    let mut in_header = false;
    let mut tokens = Vec::new();

    while pos < data.len() {
        let code: i32 = if two_byte_codes {
            if pos + 2 > data.len() {
                break;
            }
            let c = i16::from_le_bytes([data[pos], data[pos + 1]]);
            pos += 2;
            i32::from(c)
        } else {
            let b = data[pos];
            pos += 1;
            if b == 0xFF {
                if pos + 2 > data.len() {
                    break;
                }
                let c = i16::from_le_bytes([data[pos], data[pos + 1]]);
                pos += 2;
                i32::from(c)
            } else {
                i32::from(b)
            }
        };

        let value = match group_value_kind(code) {
            GroupValueKind::String => {
                let rel_end = data[pos..]
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or_else(|| CadError::InvalidFormat("unterminated binary DXF string".to_string()))?;
                let raw = &data[pos..pos + rel_end];
                pos += rel_end + 1;
                let s = decode_dxf_string(raw, uses_utf8, codepage);
                if code == 0 && s == "EOF" {
                    tokens.push(DxfToken {
                        code,
                        value: TokenValue::String(s),
                    });
                    break;
                }
                TokenValue::String(s)
            }
            GroupValueKind::Real => {
                if pos + 8 > data.len() {
                    return Err(CadError::InvalidFormat("truncated binary DXF f64".to_string()));
                }
                let v = f64::from_le_bytes(data[pos..pos + 8].try_into().unwrap());
                pos += 8;
                TokenValue::Real(v)
            }
            GroupValueKind::Int16 => {
                if pos + 2 > data.len() {
                    return Err(CadError::InvalidFormat("truncated binary DXF i16".to_string()));
                }
                let v = i16::from_le_bytes([data[pos], data[pos + 1]]);
                pos += 2;
                TokenValue::Int16(v)
            }
            GroupValueKind::Int32 => {
                if pos + 4 > data.len() {
                    return Err(CadError::InvalidFormat("truncated binary DXF i32".to_string()));
                }
                let v = i32::from_le_bytes(data[pos..pos + 4].try_into().unwrap());
                pos += 4;
                TokenValue::Int32(v)
            }
            GroupValueKind::Int64 => {
                if pos + 8 > data.len() {
                    return Err(CadError::InvalidFormat("truncated binary DXF i64".to_string()));
                }
                let v = i64::from_le_bytes(data[pos..pos + 8].try_into().unwrap());
                pos += 8;
                TokenValue::Int64(v)
            }
            GroupValueKind::Bool => {
                if pos >= data.len() {
                    return Err(CadError::InvalidFormat("truncated binary DXF bool".to_string()));
                }
                let b = data[pos] != 0;
                pos += 1;
                TokenValue::Bool(b)
            }
            GroupValueKind::Binary => {
                if pos >= data.len() {
                    return Err(CadError::InvalidFormat("truncated binary DXF length".to_string()));
                }
                let chunk_len = usize::from(data[pos]);
                pos += 1;
                if pos + chunk_len > data.len() {
                    return Err(CadError::InvalidFormat("truncated binary DXF blob".to_string()));
                }
                let bytes = data[pos..pos + chunk_len].to_vec();
                pos += chunk_len;
                TokenValue::Binary(bytes)
            }
        };

        // Track $ACADVER and $DWGCODEPAGE dynamically as we parse HEADER
        if code == 2 && matches!(&value, TokenValue::String(s) if s == "HEADER") {
            in_header = true;
        } else if code == 0 && matches!(&value, TokenValue::String(s) if s == "ENDSEC") {
            in_header = false;
        } else if in_header && code == 9 {
            if let TokenValue::String(s) = &value {
                active_var = Some(s.clone());
            }
        } else if in_header {
            if let Some(ref var) = active_var {
                if var.eq_ignore_ascii_case("$ACADVER") && code == 1 {
                    if let Some(s) = value.as_str() {
                        if let Some(v) = CadVersion::from_code(s) {
                            uses_utf8 = v.uses_utf8_dxf();
                        }
                    }
                } else if var.eq_ignore_ascii_case("$DWGCODEPAGE") && code == 3 {
                    if let Some(s) = value.as_str() {
                        codepage = CodePage::from_dxf_name(s);
                    }
                }
            }
        }

        tokens.push(DxfToken { code, value });
        if tokens.len() > opts.max_elements {
            return Err(CadError::LimitExceeded(
                "binary DXF token count exceeds limit".to_string(),
            ));
        }
    }

    Ok(tokens)
}

/// Sink writing DXF group pairs in either ASCII or Binary DXF encoding.
pub struct DxfEmitter {
    binary: bool,
    two_byte_binary_codes: bool,
    uses_utf8: bool,
    codepage: CodePage,
    buf: Vec<u8>,
    ryu_buf: ryu::Buffer,
}

impl DxfEmitter {
    pub fn ascii(version: CadVersion, codepage: CodePage) -> Self {
        Self {
            binary: false,
            two_byte_binary_codes: version.requires_dxf_r13_structure(),
            uses_utf8: version.uses_utf8_dxf(),
            codepage,
            buf: Vec::with_capacity(16 * 1024),
            ryu_buf: ryu::Buffer::new(),
        }
    }

    pub fn binary(version: CadVersion, codepage: CodePage) -> Self {
        let mut buf = Vec::with_capacity(16 * 1024);
        buf.extend_from_slice(BINARY_DXF_SENTINEL);
        Self {
            binary: true,
            two_byte_binary_codes: version.requires_dxf_r13_structure(),
            uses_utf8: version.uses_utf8_dxf(),
            codepage,
            buf,
            ryu_buf: ryu::Buffer::new(),
        }
    }

    fn emit_code(&mut self, code: i32) {
        if self.binary {
            if self.two_byte_binary_codes {
                self.buf.extend_from_slice(&(code as i16).to_le_bytes());
            } else if (0..=254).contains(&code) {
                self.buf.push(code as u8);
            } else {
                self.buf.push(0xFF);
                self.buf.extend_from_slice(&(code as i16).to_le_bytes());
            }
        } else {
            let _ = writeln!(self.buf, "{code:>3}");
        }
    }

    pub fn str(&mut self, code: i32, s: &str) {
        self.emit_code(code);
        let clean = s.replace(['\r', '\n'], "");
        let encoded = if self.uses_utf8 {
            clean.into_bytes()
        } else {
            self.codepage.encode_str(&clean, true)
        };
        for b in encoded {
            if b != 0 {
                self.buf.push(b);
            }
        }
        if self.binary {
            self.buf.push(0);
        } else {
            self.buf.push(b'\n');
        }
    }

    pub fn f64(&mut self, code: i32, v: f64) {
        self.emit_code(code);
        let clean = if v == 0.0 { 0.0 } else { v };
        if self.binary {
            self.buf.extend_from_slice(&clean.to_le_bytes());
        } else {
            let formatted = self.ryu_buf.format(clean);
            self.buf.extend_from_slice(formatted.as_bytes());
            self.buf.push(b'\n');
        }
    }

    pub fn i16(&mut self, code: i32, v: i16) {
        self.emit_code(code);
        if self.binary {
            self.buf.extend_from_slice(&v.to_le_bytes());
        } else {
            let _ = writeln!(self.buf, "{v}");
        }
    }

    pub fn i32(&mut self, code: i32, v: i32) {
        self.emit_code(code);
        if self.binary {
            self.buf.extend_from_slice(&v.to_le_bytes());
        } else {
            let _ = writeln!(self.buf, "{v}");
        }
    }

    pub fn i64(&mut self, code: i32, v: i64) {
        self.emit_code(code);
        if self.binary {
            self.buf.extend_from_slice(&v.to_le_bytes());
        } else {
            let _ = writeln!(self.buf, "{v}");
        }
    }

    pub fn bool(&mut self, code: i32, b: bool) {
        self.emit_code(code);
        if self.binary {
            self.buf.push(u8::from(b));
        } else {
            let _ = writeln!(self.buf, "{}", i32::from(b));
        }
    }

    pub fn binary_chunk(&mut self, code: i32, bytes: &[u8]) {
        for chunk in bytes.chunks(127) {
            self.emit_code(code);
            if self.binary {
                self.buf.push(chunk.len() as u8);
                self.buf.extend_from_slice(chunk);
            } else {
                for &b in chunk {
                    let _ = write!(self.buf, "{b:02X}");
                }
                self.buf.push(b'\n');
            }
        }
    }

    pub fn handle(&mut self, code: i32, h: crust_core::Handle) {
        self.str(code, &h.to_hex());
    }

    pub fn pt2(&mut self, base_code: i32, p: crust_core::Point2) {
        self.f64(base_code, p.x);
        self.f64(base_code + 10, p.y);
    }

    pub fn pt3(&mut self, base_code: i32, p: crust_core::Point3) {
        self.f64(base_code, p.x);
        self.f64(base_code + 10, p.y);
        self.f64(base_code + 20, p.z);
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub fn into_string(self) -> Result<String> {
        if self.binary {
            Err(CadError::InvalidFormat(
                "cannot convert binary DXF buffer to UTF-8 string".to_string(),
            ))
        } else if self.uses_utf8 {
            Ok(String::from_utf8_lossy(&self.buf).into_owned())
        } else {
            Ok(self.codepage.decode_bytes(&self.buf))
        }
    }
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0F) as usize] as char);
    }
    s
}

pub fn hex_decode(s: &str) -> Result<Vec<u8>> {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 2 != 0 {
        return Err(CadError::InvalidFormat(
            "odd-length hex string in DXF binary chunk".to_string(),
        ));
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for pair in clean.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(CadError::InvalidFormat("invalid hex digit".to_string())),
    }
}
