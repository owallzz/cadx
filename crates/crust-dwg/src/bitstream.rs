//! DWG MSB-first bitstream reader/writer and versioned R13–R2018 object framing.

use crust_core::codepage::CodePage;
use crust_core::error::{CadError, Result};
use crust_core::handle::{Handle, HandleRef, HandleRefKind};
use crust_core::math::{Point2, Point3, Vec3};
use crust_core::style::{Color, Transparency};
use crust_core::version::CadVersion;

/// Reads AutoCAD DWG bit-packed fields (MSB-first within each byte, LE multi-byte numbers).
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
    max_bits: usize,
    pub version: CadVersion,
    pub codepage: CodePage,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8], version: CadVersion, codepage: CodePage) -> Self {
        Self {
            data,
            bit_pos: 0,
            max_bits: data.len() * 8,
            version,
            codepage,
        }
    }

    pub fn with_bit_limit(
        data: &'a [u8],
        max_bits: usize,
        version: CadVersion,
        codepage: CodePage,
    ) -> Self {
        Self {
            data,
            bit_pos: 0,
            max_bits: max_bits.min(data.len() * 8),
            version,
            codepage,
        }
    }

    #[inline]
    pub fn bit_pos(&self) -> usize {
        self.bit_pos
    }

    #[inline]
    pub fn set_bit_pos(&mut self, pos: usize) -> Result<()> {
        if pos > self.max_bits {
            return Err(CadError::CorruptData(format!(
                "bit seek {pos} past limit {}",
                self.max_bits
            )));
        }
        self.bit_pos = pos;
        Ok(())
    }

    #[inline]
    pub fn remaining_bits(&self) -> usize {
        self.max_bits.saturating_sub(self.bit_pos)
    }

    /// Reads 1 bit (`B`).
    #[inline]
    pub fn read_bit(&mut self) -> Result<bool> {
        if self.bit_pos >= self.max_bits {
            return Err(CadError::CorruptData("unexpected end of DWG bitstream".to_string()));
        }
        let byte = self.data[self.bit_pos >> 3];
        let shift = 7 - (self.bit_pos & 7);
        self.bit_pos += 1;
        Ok(((byte >> shift) & 1) != 0)
    }

    /// Reads `n <= 64` bits MSB-first into an integer.
    #[inline]
    pub fn read_bits(&mut self, n: usize) -> Result<u64> {
        if n == 0 {
            return Ok(0);
        }
        if n > 64 || self.bit_pos + n > self.max_bits {
            return Err(CadError::CorruptData("insufficient bits in DWG bitstream".to_string()));
        }
        let mut val = 0u64;
        let mut rem = n;
        while rem > 0 {
            let byte_idx = self.bit_pos >> 3;
            let bit_off = self.bit_pos & 7;
            let avail = 8 - bit_off;
            let take = rem.min(avail);
            let mask = ((1u16 << take) - 1) as u8;
            let chunk = (self.data[byte_idx] >> (avail - take)) & mask;
            val = (val << take) | u64::from(chunk);
            self.bit_pos += take;
            rem -= take;
        }
        Ok(val)
    }

    /// Reads a 2-bit flag (`BB`).
    #[inline]
    pub fn read_bb(&mut self) -> Result<u8> {
        Ok(self.read_bits(2)? as u8)
    }

    /// Reads 1 to 3 bits (`3B`: up to three `1`-bits, stopped on `0`).
    pub fn read_3b(&mut self) -> Result<u8> {
        let mut v = 0u8;
        if self.read_bit()? {
            v = 1;
            if self.read_bit()? {
                v = 2;
                if self.read_bit()? {
                    v = 3;
                }
            }
        }
        Ok(v)
    }

    /// Reads raw byte (`RC`).
    #[inline]
    pub fn read_rc(&mut self) -> Result<u8> {
        Ok(self.read_bits(8)? as u8)
    }

    /// Reads `count` raw bytes into a vector.
    pub fn read_bytes(&mut self, count: usize) -> Result<Vec<u8>> {
        if count > self.remaining_bits() / 8 {
            return Err(CadError::LimitExceeded(
                "DWG bitstream byte read exceeds remaining bits".to_string(),
            ));
        }
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.read_rc()?);
        }
        Ok(out)
    }

    /// Reads a raw little-endian `u16` (`RS`).
    #[inline]
    pub fn read_rs(&mut self) -> Result<u16> {
        let b0 = self.read_rc()?;
        let b1 = self.read_rc()?;
        Ok(u16::from_le_bytes([b0, b1]))
    }

    /// Reads a raw big-endian `u16` (`RS_BE`, used in handle sections and checksums).
    #[inline]
    pub fn read_rs_be(&mut self) -> Result<u16> {
        let b0 = self.read_rc()?;
        let b1 = self.read_rc()?;
        Ok(u16::from_be_bytes([b0, b1]))
    }

    /// Reads a raw little-endian `u32` (`RL`).
    #[inline]
    pub fn read_rl(&mut self) -> Result<u32> {
        let b0 = self.read_rc()?;
        let b1 = self.read_rc()?;
        let b2 = self.read_rc()?;
        let b3 = self.read_rc()?;
        Ok(u32::from_le_bytes([b0, b1, b2, b3]))
    }

    /// Reads a raw little-endian `u64` (`RLL`).
    #[inline]
    pub fn read_rll(&mut self) -> Result<u64> {
        let lo = self.read_rl()?;
        let hi = self.read_rl()?;
        Ok(u64::from(lo) | (u64::from(hi) << 32))
    }

    /// Reads a raw IEEE-754 little-endian `f64` (`RD`).
    #[inline]
    pub fn read_rd(&mut self) -> Result<f64> {
        let mut buf = [0u8; 8];
        for slot in &mut buf {
            *slot = self.read_rc()?;
        }
        Ok(f64::from_le_bytes(buf))
    }

    /// Reads a bit-short signed 16-bit integer (`BS`).
    pub fn read_bs(&mut self) -> Result<i16> {
        match self.read_bb()? {
            0 => Ok(self.read_rs()? as i16),
            1 => Ok(i16::from(self.read_rc()?)),
            2 => Ok(0),
            _ => Ok(256),
        }
    }

    /// Reads `BS` as unsigned `u16`.
    #[inline]
    pub fn read_bs_u16(&mut self) -> Result<u16> {
        Ok(self.read_bs()? as u16)
    }

    /// Reads a bit-long signed 32-bit integer (`BL`).
    pub fn read_bl(&mut self) -> Result<i32> {
        match self.read_bb()? {
            0 => Ok(self.read_rl()? as i32),
            1 => Ok(i32::from(self.read_rc()?)),
            2 => Ok(0),
            _ => Ok(0), // reserved code 3 observed as 0
        }
    }

    /// Reads `BL` as unsigned `u32`.
    #[inline]
    pub fn read_bl_u32(&mut self) -> Result<u32> {
        Ok(self.read_bl()? as u32)
    }

    /// Reads a bit-long-long `u64` (`BLL`, R2010+ / R2004+ section lengths).
    pub fn read_bll(&mut self) -> Result<u64> {
        let num_bytes = self.read_bits(3)? as usize;
        let mut val = 0u64;
        for i in 0..num_bytes {
            let b = u64::from(self.read_rc()?);
            val |= b << (i * 8);
        }
        Ok(val)
    }

    /// Reads a bit-double `f64` (`BD`).
    pub fn read_bd(&mut self) -> Result<f64> {
        match self.read_bb()? {
            0 => self.read_rd(),
            1 => Ok(1.0),
            _ => Ok(0.0),
        }
    }

    /// Reads a default double (`DD`): 2-bit selector relative to `default_val`.
    pub fn read_dd(&mut self, default_val: f64) -> Result<f64> {
        let mut bytes = default_val.to_le_bytes();
        match self.read_bb()? {
            0 => Ok(default_val),
            1 => {
                for slot in &mut bytes[..4] {
                    *slot = self.read_rc()?;
                }
                Ok(f64::from_le_bytes(bytes))
            }
            2 => {
                bytes[4] = self.read_rc()?;
                bytes[5] = self.read_rc()?;
                bytes[0] = self.read_rc()?;
                bytes[1] = self.read_rc()?;
                bytes[2] = self.read_rc()?;
                bytes[3] = self.read_rc()?;
                Ok(f64::from_le_bytes(bytes))
            }
            _ => self.read_rd(),
        }
    }

    /// Reads a bit-thickness `f64` (`BT`: zero for R2000+ when flag bit is 1).
    pub fn read_bt(&mut self) -> Result<f64> {
        if self.version >= CadVersion::R2000 && self.read_bit()? {
            Ok(0.0)
        } else {
            self.read_bd()
        }
    }

    /// Reads a bit-extrusion `Vec3` (`BE`: `(0,0,1)` when R2000+ flag bit is 1).
    pub fn read_be(&mut self) -> Result<Vec3> {
        if self.version >= CadVersion::R2000 && self.read_bit()? {
            Ok(Vec3::Z_AXIS)
        } else {
            Ok(Vec3::new(self.read_bd()?, self.read_bd()?, self.read_bd()?))
        }
    }

    /// Reads a modular char signed integer (`MC`, LEB-like variable-length bytes with `0x40` sign bit).
    pub fn read_mc(&mut self) -> Result<i64> {
        let mut val = 0i64;
        let mut shift = 0u32;
        for byte_idx in 0..8 {
            let b = self.read_rc()?;
            let cont = (b & 0x80) != 0;
            if cont {
                val |= i64::from(b & 0x7F) << shift;
                shift += 7;
            } else {
                let sign = (b & 0x40) != 0;
                val |= i64::from(b & 0x3F) << shift;
                return Ok(if sign { -val } else { val });
            }
            if byte_idx == 7 {
                return Err(CadError::CorruptData("overlong modular char".to_string()));
            }
        }
        unreachable!()
    }

    /// Reads an unsigned modular char (`UMC`, used for R2010+ handle-stream bit count where `0x40` is data).
    pub fn read_umc(&mut self) -> Result<u64> {
        let mut val = 0u64;
        let mut shift = 0u32;
        for _ in 0..10 {
            let b = self.read_rc()?;
            val |= u64::from(b & 0x7F) << shift;
            if (b & 0x80) == 0 {
                return Ok(val);
            }
            shift += 7;
        }
        Err(CadError::CorruptData("overlong unsigned modular char".to_string()))
    }

    /// Reads a modular short (`MS`, object size in R13–R2018).
    pub fn read_ms(&mut self) -> Result<u32> {
        let lo = u32::from(self.read_rs()?);
        if (lo & 0x8000) == 0 {
            Ok(lo)
        } else {
            let hi = u32::from(self.read_rs()?);
            Ok((lo & 0x7FFF) | ((hi & 0x7FFF) << 15))
        }
    }

    /// Reads R2010+ compressed object type (`OT`: `BB` prefix + `RC` or `RS`).
    pub fn read_ot(&mut self, version: CadVersion) -> Result<u16> {
        if !version.is_r2010_or_later() {
            return self.read_bs_u16();
        }
        match self.read_bb()? {
            0 => Ok(u16::from(self.read_rc()?)),
            1 => Ok(u16::from(self.read_rc()?) + 0x1F0),
            _ => self.read_rs(),
        }
    }

    pub fn read_2rd(&mut self) -> Result<Point2> {
        Ok(Point2::new(self.read_rd()?, self.read_rd()?))
    }

    pub fn read_3rd(&mut self) -> Result<Point3> {
        Ok(Point3::new(self.read_rd()?, self.read_rd()?, self.read_rd()?))
    }

    pub fn read_2bd(&mut self) -> Result<Point2> {
        Ok(Point2::new(self.read_bd()?, self.read_bd()?))
    }

    pub fn read_3bd(&mut self) -> Result<Point3> {
        Ok(Point3::new(self.read_bd()?, self.read_bd()?, self.read_bd()?))
    }

    pub fn read_2dd(&mut self, def: Point2) -> Result<Point2> {
        Ok(Point2::new(self.read_dd(def.x)?, self.read_dd(def.y)?))
    }

    pub fn read_3dd(&mut self, def: Point3) -> Result<Point3> {
        Ok(Point3::new(
            self.read_dd(def.x)?,
            self.read_dd(def.y)?,
            self.read_dd(def.z)?,
        ))
    }

    /// Reads an AutoCAD variable text string (`TV` ANSI/codepage pre-R2007, `TU` UTF-16LE for R2007+).
    pub fn read_text(&mut self) -> Result<String> {
        if self.version.uses_string_stream_dwg() {
            self.read_tu()
        } else {
            self.read_tv()
        }
    }

    /// Reads an ANSI/codepage variable string (`BS` byte length + raw bytes, NUL-trimmed).
    pub fn read_tv(&mut self) -> Result<String> {
        let len = self.read_bs_u16()? as usize;
        if len == 0 {
            return Ok(String::new());
        }
        let raw = self.read_bytes(len)?;
        let trimmed = match raw.iter().position(|&b| b == 0) {
            Some(pos) => &raw[..pos],
            None => &raw,
        };
        Ok(self.codepage.decode_bytes(trimmed))
    }

    /// Reads a UTF-16LE Unicode string (`TU`: `BS` character count + 16-bit code units).
    pub fn read_tu(&mut self) -> Result<String> {
        let chars = self.read_bs_u16()? as usize;
        if chars == 0 {
            return Ok(String::new());
        }
        if chars * 2 > self.remaining_bits() / 8 {
            return Err(CadError::LimitExceeded(
                "TU string char count exceeds remaining bits".to_string(),
            ));
        }
        let mut units = Vec::with_capacity(chars);
        for _ in 0..chars {
            units.push(self.read_rs()?);
        }
        while units.last() == Some(&0) {
            units.pop();
        }
        Ok(String::from_utf16_lossy(&units))
    }

    /// Reads a typed database handle (`H`), resolving relative codes (`6, 8, A, C`) against `obj_handle`.
    pub fn read_handle(&mut self, obj_handle: Handle) -> Result<(u8, Handle)> {
        let tag = self.read_rc()?;
        let code = tag >> 4;
        let counter = usize::from(tag & 0x0F);
        if counter > 8 {
            return Err(CadError::CorruptData(format!(
                "invalid handle byte length {counter}"
            )));
        }
        let raw_bytes = self.read_bytes(counter)?;
        let raw_val = Handle::from_be_bytes_trimmed(&raw_bytes)
            .ok_or_else(|| CadError::CorruptData("handle overflow".to_string()))?
            .0;

        let resolved = match code {
            0x0 | 0x2 | 0x3 | 0x4 | 0x5 => Handle(raw_val),
            0x6 => Handle(obj_handle.0.saturating_add(1)),
            0x8 => Handle(obj_handle.0.saturating_sub(1)),
            0xA => Handle(obj_handle.0.saturating_add(raw_val)),
            0xC => Handle(obj_handle.0.saturating_sub(raw_val)),
            _ => Handle(raw_val),
        };
        Ok((code, resolved))
    }

    /// Reads a handle and converts it into a typed [`HandleRef`].
    pub fn read_handle_ref(&mut self, obj_handle: Handle) -> Result<HandleRef> {
        let (code, h) = self.read_handle(obj_handle)?;
        let kind = HandleRefKind::from_code(code).unwrap_or(HandleRefKind::SoftPointer);
        Ok(HandleRef::new(kind, h))
    }

    /// Reads an entity or layer color (`CMC`): R13–R2000 = `BS`, R2004+ = `BS` + `BL` RGB + `RC` name flags.
    pub fn read_cmc(&mut self, mut strings: Option<&mut BitReader<'_>>) -> Result<Color> {
        let idx = self.read_bs_u16()?;
        if !self.version.is_r2004_or_later() {
            return Ok(Color::from_dxf_aci(idx as i16));
        }
        let rgb_raw = self.read_bl_u32()?;
        let flags = self.read_rc()?;
        let mut book_and_name: Option<String> = None;
        if (flags & 0x01) != 0 {
            let color_name = read_str_from(strings.as_deref_mut(), self)?;
            book_and_name = Some(color_name);
        }
        if (flags & 0x02) != 0 {
            let book_name = read_str_from(strings, self)?;
            book_and_name = match book_and_name {
                Some(cn) if !book_name.is_empty() => Some(format!("{book_name}${cn}")),
                other => other.or(Some(book_name)),
            };
        }
        Ok(Color::from_dwg_cmc(idx, rgb_raw, book_and_name))
    }

    /// Reads an entity `ENC` color (`R13–R2000`: `BS`, `R2004+`: flags + optional `BL` RGB + optional `BL` transparency).
    pub fn read_en_color(&mut self) -> Result<(Color, Transparency, bool)> {
        if !self.version.is_r2004_or_later() {
            let idx = self.read_bs()?;
            return Ok((Color::from_dxf_aci(idx), Transparency::ByLayer, false));
        }
        let raw = self.read_bs_u16()?;
        if raw == 0 {
            return Ok((Color::ByBlock, Transparency::ByLayer, false));
        }
        let is_book_color = (raw & 0x4000) != 0;
        let color = if is_book_color {
            Color::ByBlock
        } else if (raw & 0x8000) != 0 {
            let rgb_raw = self.read_bl_u32()?;
            Color::from_dwg_cmc(0, rgb_raw, None)
        } else {
            Color::from_dxf_aci((raw & 0x0FFF) as i16)
        };
        let transparency = if (raw & 0x2000) != 0 {
            Transparency::from_dwg_u32(self.read_bl_u32()?)
        } else {
            Transparency::ByLayer
        };
        Ok((color, transparency, is_book_color))
    }
}

/// Helper reading string from `string_stream` when `R2007+`, otherwise from `main`.
pub fn read_str_from(strings: Option<&mut BitReader<'_>>, main: &mut BitReader<'_>) -> Result<String> {
    if main.version.uses_string_stream_dwg() {
        if let Some(ss) = strings {
            ss.read_tu()
        } else {
            Ok(String::new())
        }
    } else {
        main.read_tv()
    }
}

/// Bit-packed writer matching [`BitReader`] bit-for-bit across DWG `R13`–`R2018`.
#[derive(Debug, Clone)]
pub struct BitWriter {
    data: Vec<u8>,
    bit_pos: usize,
    pub version: CadVersion,
    pub codepage: CodePage,
}

impl BitWriter {
    pub fn new(version: CadVersion, codepage: CodePage) -> Self {
        Self {
            data: Vec::with_capacity(256),
            bit_pos: 0,
            version,
            codepage,
        }
    }

    #[inline]
    pub fn bit_pos(&self) -> usize {
        self.bit_pos
    }

    #[inline]
    pub fn write_bit(&mut self, bit: bool) {
        let byte_idx = self.bit_pos >> 3;
        if byte_idx >= self.data.len() {
            self.data.resize(byte_idx + 1, 0);
        }
        let shift = 7 - (self.bit_pos & 7);
        if bit {
            self.data[byte_idx] |= 1 << shift;
        } else {
            self.data[byte_idx] &= !(1 << shift);
        }
        self.bit_pos += 1;
    }

    pub fn write_bits(&mut self, value: u64, n: usize) {
        for i in (0..n).rev() {
            self.write_bit(((value >> i) & 1) != 0);
        }
    }

    #[inline]
    pub fn write_bb(&mut self, v: u8) {
        self.write_bits(u64::from(v & 0x03), 2);
    }

    pub fn write_3b(&mut self, v: u8) {
        match v {
            0 => self.write_bit(false),
            1 => {
                self.write_bit(true);
                self.write_bit(false);
            }
            2 => {
                self.write_bit(true);
                self.write_bit(true);
                self.write_bit(false);
            }
            _ => {
                self.write_bit(true);
                self.write_bit(true);
                self.write_bit(true);
            }
        }
    }

    #[inline]
    pub fn write_rc(&mut self, b: u8) {
        self.write_bits(u64::from(b), 8);
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_rc(b);
        }
    }

    #[inline]
    pub fn write_rs(&mut self, v: u16) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_rs_be(&mut self, v: u16) {
        self.write_bytes(&v.to_be_bytes());
    }

    #[inline]
    pub fn write_rl(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_rll(&mut self, v: u64) {
        self.write_bytes(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_rd(&mut self, v: f64) {
        let clean = if v == 0.0 { 0.0 } else { v };
        self.write_bytes(&clean.to_le_bytes());
    }

    pub fn write_bs(&mut self, v: i16) {
        if v == 0 {
            self.write_bb(2);
        } else if v == 256 {
            self.write_bb(3);
        } else if (0..=255).contains(&v) {
            self.write_bb(1);
            self.write_rc(v as u8);
        } else {
            self.write_bb(0);
            self.write_rs(v as u16);
        }
    }

    #[inline]
    pub fn write_bs_u16(&mut self, v: u16) {
        self.write_bs(v as i16);
    }

    pub fn write_bl(&mut self, v: i32) {
        if v == 0 {
            self.write_bb(2);
        } else if (0..=255).contains(&v) {
            self.write_bb(1);
            self.write_rc(v as u8);
        } else {
            self.write_bb(0);
            self.write_rl(v as u32);
        }
    }

    #[inline]
    pub fn write_bl_u32(&mut self, v: u32) {
        self.write_bl(v as i32);
    }

    pub fn write_bll(&mut self, v: u64) {
        if v == 0 {
            self.write_bits(0, 3);
            return;
        }
        let mut num_bytes = 0usize;
        let mut tmp = v;
        while tmp > 0 {
            num_bytes += 1;
            tmp >>= 8;
        }
        num_bytes = num_bytes.min(7);
        self.write_bits(num_bytes as u64, 3);
        for i in 0..num_bytes {
            self.write_rc(((v >> (i * 8)) & 0xFF) as u8);
        }
    }

    pub fn write_bd(&mut self, v: f64) {
        if v == 0.0 {
            self.write_bb(2);
        } else if (v - 1.0).abs() == 0.0 {
            self.write_bb(1);
        } else {
            self.write_bb(0);
            self.write_rd(v);
        }
    }

    pub fn write_dd(&mut self, val: f64, default_val: f64) {
        if val.to_bits() == default_val.to_bits() {
            self.write_bb(0);
            return;
        }
        let vb = val.to_le_bytes();
        let db = default_val.to_le_bytes();
        if vb[4..8] == db[4..8] {
            self.write_bb(1);
            self.write_bytes(&vb[..4]);
        } else if vb[6..8] == db[6..8] {
            self.write_bb(2);
            self.write_rc(vb[4]);
            self.write_rc(vb[5]);
            self.write_rc(vb[0]);
            self.write_rc(vb[1]);
            self.write_rc(vb[2]);
            self.write_rc(vb[3]);
        } else {
            self.write_bb(3);
            self.write_rd(val);
        }
    }

    pub fn write_bt(&mut self, thickness: f64) {
        if self.version >= CadVersion::R2000 && thickness == 0.0 {
            self.write_bit(true);
        } else {
            if self.version >= CadVersion::R2000 {
                self.write_bit(false);
            }
            self.write_bd(thickness);
        }
    }

    pub fn write_be(&mut self, extr: Vec3) {
        if self.version >= CadVersion::R2000 && extr.is_default_z() {
            self.write_bit(true);
        } else {
            if self.version >= CadVersion::R2000 {
                self.write_bit(false);
            }
            self.write_bd(extr.x);
            self.write_bd(extr.y);
            self.write_bd(extr.z);
        }
    }

    pub fn write_mc(&mut self, v: i64) {
        let neg = v < 0;
        let mut mag = v.unsigned_abs();
        loop {
            let chunk = (mag & 0x7F) as u8;
            if mag < 0x40 {
                let b = chunk | if neg { 0x40 } else { 0 };
                self.write_rc(b);
                break;
            }
            self.write_rc(chunk | 0x80);
            mag >>= 7;
        }
    }

    pub fn write_umc(&mut self, mut v: u64) {
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                self.write_rc(b);
                break;
            }
            self.write_rc(b | 0x80);
        }
    }

    pub fn write_ms(&mut self, v: u32) {
        if v < 0x8000 {
            self.write_rs(v as u16);
        } else {
            let lo = ((v & 0x7FFF) | 0x8000) as u16;
            let hi = ((v >> 15) & 0x7FFF) as u16;
            self.write_rs(lo);
            self.write_rs(hi);
        }
    }

    pub fn write_ot(&mut self, ot: u16, version: CadVersion) {
        if !version.is_r2010_or_later() {
            self.write_bs_u16(ot);
        } else if ot <= 0xFF {
            self.write_bb(0);
            self.write_rc(ot as u8);
        } else if (0x1F0..=0x2EF).contains(&ot) {
            self.write_bb(1);
            self.write_rc((ot - 0x1F0) as u8);
        } else {
            self.write_bb(2);
            self.write_rs(ot);
        }
    }

    pub fn write_2rd(&mut self, p: Point2) {
        self.write_rd(p.x);
        self.write_rd(p.y);
    }

    pub fn write_3rd(&mut self, p: Point3) {
        self.write_rd(p.x);
        self.write_rd(p.y);
        self.write_rd(p.z);
    }

    pub fn write_2bd(&mut self, p: Point2) {
        self.write_bd(p.x);
        self.write_bd(p.y);
    }

    pub fn write_3bd(&mut self, p: Point3) {
        self.write_bd(p.x);
        self.write_bd(p.y);
        self.write_bd(p.z);
    }

    pub fn write_2dd(&mut self, p: Point2, def: Point2) {
        self.write_dd(p.x, def.x);
        self.write_dd(p.y, def.y);
    }

    pub fn write_3dd(&mut self, p: Point3, def: Point3) {
        self.write_dd(p.x, def.x);
        self.write_dd(p.y, def.y);
        self.write_dd(p.z, def.z);
    }

    pub fn write_tv(&mut self, s: &str) {
        if s.is_empty() {
            if self.version <= CadVersion::R2004 {
                self.write_bs(1);
                self.write_rc(0);
            } else {
                self.write_bs(0);
            }
            return;
        }
        let mut encoded = self.codepage.encode_str(s, true);
        if encoded.last() != Some(&0) {
            encoded.push(0);
        }
        self.write_bs_u16(encoded.len() as u16);
        self.write_bytes(&encoded);
    }

    pub fn write_tu(&mut self, s: &str) {
        if s.is_empty() {
            self.write_bs(0);
            return;
        }
        let units: Vec<u16> = s.encode_utf16().collect();
        self.write_bs_u16(units.len() as u16);
        for u in units {
            self.write_rs(u);
        }
    }

    pub fn write_text(&mut self, s: &str) {
        if self.version.uses_string_stream_dwg() {
            self.write_tu(s);
        } else {
            self.write_tv(s);
        }
    }

    /// Writes a handle reference using absolute code `code` (`0,2,3,4,5`) or relative `6,8,A,C`.
    pub fn write_handle(&mut self, code: u8, h: Handle) {
        if h.is_null() {
            self.write_rc(code << 4);
            return;
        }
        let bytes = h.to_be_bytes_trimmed();
        self.write_rc((code << 4) | (bytes.len() as u8 & 0x0F));
        self.write_bytes(&bytes);
    }

    pub fn write_handle_ref(&mut self, r: HandleRef) {
        self.write_handle(r.kind as u8, r.handle);
    }

    pub fn write_cmc(&mut self, color: &Color, mut strings: Option<&mut BitWriter>) {
        if !self.version.is_r2004_or_later() {
            self.write_bs(color.to_dxf_aci());
            return;
        }
        let (idx, rgb_raw, book_and_name) = color.to_dwg_cmc();
        self.write_bs_u16(idx);
        self.write_bl_u32(rgb_raw);
        if let Some(combined) = book_and_name {
            let (book_name, color_name) = match combined.split_once('$') {
                Some((b, c)) => (b, c),
                None => ("", combined.as_str()),
            };
            let mut fl = 0u8;
            if !color_name.is_empty() {
                fl |= 0x01;
            }
            if !book_name.is_empty() {
                fl |= 0x02;
            }
            self.write_rc(fl);
            if !color_name.is_empty() {
                write_str_to(strings.as_deref_mut(), self, color_name);
            }
            if !book_name.is_empty() {
                write_str_to(strings, self, book_name);
            }
        } else {
            self.write_rc(0);
        }
    }

    /// Writes an entity `ENC` color (`R13–R2000`: `BS`, `R2004+`: flags + optional `BL` RGB + optional `BL` transparency).
    pub fn write_en_color(&mut self, color: &Color, transparency: Transparency) {
        if !self.version.is_r2004_or_later() {
            self.write_bs(color.to_dxf_aci());
            return;
        }
        let mut has_rgb = false;
        let mut code: u16 = match color {
            Color::ByLayer | Color::None => 256,
            Color::ByBlock => 0,
            Color::Index(i) => u16::from(*i),
            Color::TrueColor { .. } | Color::ColorBook { .. } => {
                has_rgb = true;
                0x8000 | ((color.to_dxf_aci() as u16) & 0x0FFF)
            }
        };
        let has_trans = !matches!(transparency, Transparency::ByLayer);
        if has_trans {
            code |= 0x2000;
        }
        self.write_bs_u16(code);
        if has_rgb {
            let (_, rgb_raw, _) = color.to_dwg_cmc();
            self.write_bl_u32(rgb_raw);
        }
        if has_trans {
            self.write_bl_u32(transparency.to_dwg_u32());
        }
    }

    /// Consumes the writer and returns byte-padded buffer (`0`-padded final partial byte).
    pub fn into_bytes(self) -> Vec<u8> {
        self.data
    }

    /// Appends another `BitWriter`'s exact bit sequence bit-for-bit.
    pub fn append_bits(&mut self, other: &BitWriter) {
        let total = other.bit_pos;
        let full_bytes = total >> 3;
        for &b in &other.data[..full_bytes] {
            self.write_rc(b);
        }
        let rem = total & 7;
        if rem > 0 {
            let last = other.data[full_bytes];
            for i in 0..rem {
                self.write_bit(((last >> (7 - i)) & 1) != 0);
            }
        }
    }
}

pub fn write_str_to(strings: Option<&mut BitWriter>, main: &mut BitWriter, s: &str) {
    if main.version.uses_string_stream_dwg() {
        if let Some(ss) = strings {
            ss.write_tu(s);
        }
    } else {
        main.write_tv(s);
    }
}

/// Decodes the triple-stream layout (main data stream + handle stream + R2007+ string stream)
/// of a single DWG object payload (`data_bytes` after `MS` size, and `handle_stream_bit_size` for R2010+).
pub struct ObjectBitStreams<'a> {
    pub main: BitReader<'a>,
    pub handles: BitReader<'a>,
    pub strings: Option<BitReader<'a>>,
    pub obj_size_bits: usize,
    pub total_bits: usize,
}

impl<'a> ObjectBitStreams<'a> {
    /// Parses framing and locates `main`, `handles`, and `strings` bit bounds according to version errata.
    pub fn open(
        data: &'a [u8],
        version: CadVersion,
        codepage: CodePage,
        r2010_handle_bits: Option<usize>,
    ) -> Result<(u16, Self)> {
        let mut r = BitReader::new(data, version, codepage);
        let obj_type = r.read_ot(version)?;
        let obj_size_bits = if version.is_r2010_or_later() {
            let hbits = r2010_handle_bits.unwrap_or(0);
            let total = data.len() * 8;
            if hbits > total {
                return Err(CadError::CorruptData(
                    "R2010+ handle stream size exceeds object bytes".to_string(),
                ));
            }
            total - hbits
        } else if version >= CadVersion::R2000 {
            r.read_rl()? as usize
        } else {
            // R13–R14: Obj size RL appears after H and EED and Graphics present flag;
            // caller invokes `seek_r14_handles` once those are parsed!
            data.len() * 8
        };

        let mut strings: Option<BitReader<'a>> = None;
        if version.uses_string_stream_dwg() && obj_size_bits > 0 && obj_size_bits <= data.len() * 8 {
            // R2007+ critical errata:
            // Flag bit at `endbit - 1`; if 1, `str_data_size: u16` at `endbit - 17`,
            // optional high 15 bits at `endbit - 33`, string data starts `str_data_size` bits BEFORE size field.
            let mut sr = BitReader::new(data, version, codepage);
            sr.set_bit_pos(obj_size_bits - 1)?;
            let has_strings = sr.read_bit()?;
            if has_strings && obj_size_bits >= 17 {
                sr.set_bit_pos(obj_size_bits - 17)?;
                let lo = sr.read_rs()?;
                let (size_pos, str_bits) = if (lo & 0x8000) != 0 && obj_size_bits >= 33 {
                    sr.set_bit_pos(obj_size_bits - 33)?;
                    let hi = sr.read_rs()?;
                    let total_str_bits = (usize::from(lo & 0x7FFF)) | (usize::from(hi) << 15);
                    (obj_size_bits - 33, total_str_bits)
                } else {
                    (obj_size_bits - 17, usize::from(lo))
                };
                if str_bits <= size_pos {
                    let start = size_pos - str_bits;
                    let mut str_reader = BitReader::with_bit_limit(data, size_pos, version, codepage);
                    str_reader.set_bit_pos(start)?;
                    strings = Some(str_reader);
                }
            }
        }

        let mut handles = BitReader::new(data, version, codepage);
        if obj_size_bits < data.len() * 8 {
            let _ = handles.set_bit_pos(obj_size_bits);
        }

        Ok((
            obj_type,
            Self {
                main: r,
                handles,
                strings,
                obj_size_bits,
                total_bits: data.len() * 8,
            },
        ))
    }
}

/// Builds a combined DWG object payload (`main + strings (R2007+) + handles`) matching version layout rules.
pub fn assemble_object_streams(
    version: CadVersion,
    codepage: CodePage,
    main: &BitWriter,
    strings: Option<&BitWriter>,
    handles: &BitWriter,
) -> (Vec<u8>, usize) {
    let mut combined = BitWriter::new(version, codepage);
    combined.append_bits(main);

    if version.uses_string_stream_dwg() {
        let s_bits = strings.map(|s| s.bit_pos()).unwrap_or(0);
        if s_bits > 0 {
            combined.append_bits(strings.unwrap());
            if s_bits >= 0x8000 {
                combined.write_rs(((s_bits >> 15) & 0xFFFF) as u16);
                combined.write_rs(((s_bits & 0x7FFF) | 0x8000) as u16);
            } else {
                combined.write_rs(s_bits as u16);
            }
            combined.write_bit(true);
        } else {
            combined.write_bit(false);
        }
    }

    let handle_start_bits = combined.bit_pos();
    combined.append_bits(handles);
    let bytes = combined.into_bytes();
    let handle_bits_len = bytes.len() * 8 - handle_start_bits;
    (bytes, handle_bits_len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitstream_primitive_roundtrip() {
        let mut w = BitWriter::new(CadVersion::R2018, CodePage::Utf8);
        w.write_bit(true);
        w.write_bb(2);
        w.write_3b(3);
        w.write_bs(42);
        w.write_bs(-1234);
        w.write_bl(123_456);
        w.write_bll(0xDEAD_BEEF_1234);
        w.write_bd(1.0);
        w.write_bd(std::f64::consts::PI);
        w.write_dd(12.5, 12.0);
        w.write_mc(-1025);
        w.write_umc(987_654);
        w.write_ms(40_000);
        w.write_handle(5, Handle(0x12AB));
        w.write_tu("Hello DWG");

        let bytes = w.into_bytes();
        let mut r = BitReader::new(&bytes, CadVersion::R2018, CodePage::Utf8);
        assert!(r.read_bit().unwrap());
        assert_eq!(r.read_bb().unwrap(), 2);
        assert_eq!(r.read_3b().unwrap(), 3);
        assert_eq!(r.read_bs().unwrap(), 42);
        assert_eq!(r.read_bs().unwrap(), -1234);
        assert_eq!(r.read_bl().unwrap(), 123_456);
        assert_eq!(r.read_bll().unwrap(), 0xDEAD_BEEF_1234);
        assert_eq!(r.read_bd().unwrap(), 1.0);
        assert!((r.read_bd().unwrap() - std::f64::consts::PI).abs() < 1e-12);
        assert_eq!(r.read_dd(12.0).unwrap(), 12.5);
        assert_eq!(r.read_mc().unwrap(), -1025);
        assert_eq!(r.read_umc().unwrap(), 987_654);
        assert_eq!(r.read_ms().unwrap(), 40_000);
        assert_eq!(r.read_handle(Handle::NULL).unwrap(), (5, Handle(0x12AB)));
        assert_eq!(r.read_tu().unwrap(), "Hello DWG");
    }
}
