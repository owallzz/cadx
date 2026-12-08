//! Object handles, typed handle references, and handle allocation.

use serde::{Deserialize, Serialize};
use std::fmt;

/// A persistent 64-bit AutoCAD object handle (`AcDbHandle`).
///
/// Handle `0` (`Handle::NULL`) represents a null/unset reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub struct Handle(pub u64);

impl Handle {
    /// The null handle (`0`).
    pub const NULL: Self = Self(0);

    /// Returns `true` if this handle is zero.
    pub const fn is_null(self) -> bool {
        self.0 == 0
    }

    /// Formats as uppercase hexadecimal string without `0x` prefix (standard DXF format).
    pub fn to_hex(self) -> String {
        format!("{:X}", self.0)
    }

    /// Parses a hexadecimal handle string (with or without leading whitespace / `0x`).
    pub fn from_hex(s: &str) -> Option<Self> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        let hex = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
            .unwrap_or(trimmed);
        u64::from_str_radix(hex, 16).ok().map(Self)
    }

    /// Encodes the handle into minimal big-endian bytes (0 bytes for `Handle::NULL`).
    pub fn to_be_bytes_trimmed(self) -> Vec<u8> {
        if self.0 == 0 {
            return Vec::new();
        }
        let bytes = self.0.to_be_bytes();
        let first_nz = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
        bytes[first_nz..].to_vec()
    }

    /// Decodes a handle from up to 8 big-endian bytes.
    pub fn from_be_bytes_trimmed(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > 8 {
            return None;
        }
        let mut val = 0u64;
        for &b in bytes {
            val = (val << 8) | u64::from(b);
        }
        Some(Self(val))
    }
}

impl fmt::Display for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:X}", self.0)
    }
}

impl From<u64> for Handle {
    fn from(value: u64) -> Self {
        Self(value)
    }
}

impl From<Handle> for u64 {
    fn from(handle: Handle) -> Self {
        handle.0
    }
}

/// DWG typed object handle reference semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum HandleRefKind {
    /// Soft ownership reference (code 2).
    SoftOwner = 2,
    /// Hard ownership reference (code 3).
    HardOwner = 3,
    /// Soft pointer reference (code 4).
    SoftPointer = 4,
    /// Hard pointer reference (code 5).
    HardPointer = 5,
}

impl HandleRefKind {
    /// Converts a raw 4-bit DWG reference code (`2..=5`) to [`HandleRefKind`].
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            2 => Some(Self::SoftOwner),
            3 => Some(Self::HardOwner),
            4 => Some(Self::SoftPointer),
            5 => Some(Self::HardPointer),
            _ => None,
        }
    }
}

/// A typed reference to another handle in the database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HandleRef {
    pub kind: HandleRefKind,
    pub handle: Handle,
}

impl HandleRef {
    pub const fn new(kind: HandleRefKind, handle: Handle) -> Self {
        Self { kind, handle }
    }

    pub const fn soft_owner(handle: Handle) -> Self {
        Self::new(HandleRefKind::SoftOwner, handle)
    }

    pub const fn hard_owner(handle: Handle) -> Self {
        Self::new(HandleRefKind::HardOwner, handle)
    }

    pub const fn soft_pointer(handle: Handle) -> Self {
        Self::new(HandleRefKind::SoftPointer, handle)
    }

    pub const fn hard_pointer(handle: Handle) -> Self {
        Self::new(HandleRefKind::HardPointer, handle)
    }
}

/// Allocates monotonically increasing unique handles matching `$HANDSEED`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandleAllocator {
    next: u64,
}

impl Default for HandleAllocator {
    fn default() -> Self {
        Self::new(1)
    }
}

impl HandleAllocator {
    /// Creates an allocator starting at `initial_seed` (clamped to `>= 1`).
    pub fn new(initial_seed: u64) -> Self {
        Self {
            next: initial_seed.max(1),
        }
    }

    /// Allocates the next handle and increments `$HANDSEED`.
    pub fn alloc(&mut self) -> Handle {
        let h = Handle(self.next);
        self.next = self.next.saturating_add(1);
        h
    }

    /// Ensures the next handle to be allocated is strictly greater than `used`.
    pub fn observe(&mut self, used: Handle) {
        if used.0 >= self.next {
            self.next = used.0.saturating_add(1);
        }
    }

    /// Returns the current `$HANDSEED` value (the next unallocated handle).
    pub fn seed(&self) -> Handle {
        Handle(self.next)
    }

    /// Sets `$HANDSEED` directly if larger than the current seed.
    pub fn set_seed(&mut self, seed: Handle) {
        if seed.0 > self.next {
            self.next = seed.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_hex_and_bytes_roundtrip() {
        let h = Handle(0x1F4A);
        assert_eq!(h.to_hex(), "1F4A");
        assert_eq!(Handle::from_hex("0x1f4a"), Some(h));
        assert_eq!(Handle::from_hex("1F4A"), Some(h));
        let bytes = h.to_be_bytes_trimmed();
        assert_eq!(bytes, vec![0x1F, 0x4A]);
        assert_eq!(Handle::from_be_bytes_trimmed(&bytes), Some(h));
        assert!(Handle::NULL.to_be_bytes_trimmed().is_empty());
    }
}
