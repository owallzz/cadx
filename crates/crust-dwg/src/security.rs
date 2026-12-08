//! R2004+ DWG password encryption (`AcDb:Security`, RC4 + MD5).

use crust_core::error::{CadError, Result};
use md5::{Digest, Md5};

/// Standard RC4 stream cipher (self-inverse XOR keystream).
#[derive(Debug, Clone)]
pub struct Rc4 {
    s: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    pub fn new(key: &[u8]) -> Self {
        let mut s = [0u8; 256];
        for (idx, slot) in s.iter_mut().enumerate() {
            *slot = idx as u8;
        }
        if !key.is_empty() {
            let mut j = 0u8;
            for i in 0..256 {
                j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
                s.swap(i, usize::from(j));
            }
        }
        Self { s, i: 0, j: 0 }
    }

    pub fn apply_keystream(&mut self, data: &mut [u8]) {
        for byte in data.iter_mut() {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.s[usize::from(self.i)]);
            self.s.swap(usize::from(self.i), usize::from(self.j));
            let k_idx = self.s[usize::from(self.i)].wrapping_add(self.s[usize::from(self.j)]);
            *byte ^= self.s[usize::from(k_idx)];
        }
    }
}

/// R2004+ security metadata parsed from `AcDb:Security`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityHeader {
    pub flags: u32,
    pub key_length_bits: u32,
    pub password_digest: [u8; 16],
    pub salt: [u8; 16],
}

/// Derives a 16-byte MD5 session key from a UTF-16LE password and salt.
pub fn derive_dwg_rc4_key(password: &str, salt: &[u8]) -> [u8; 16] {
    let mut hasher = Md5::new();
    for unit in password.encode_utf16() {
        hasher.update(unit.to_le_bytes());
    }
    hasher.update(salt);
    let digest = hasher.finalize();
    let mut key = [0u8; 16];
    key.copy_from_slice(&digest);
    key
}

/// Encrypts a section payload buffer and builds a matching [`SecurityHeader`].
pub fn encrypt_section_data(password: &str, payload: &mut [u8]) -> SecurityHeader {
    let salt = *b"CRUST_DWG_SALT01";
    let key = derive_dwg_rc4_key(password, &salt);
    let mut verifier = Md5::new();
    verifier.update(key);
    let mut password_digest = [0u8; 16];
    password_digest.copy_from_slice(&verifier.finalize());

    let mut rc4 = Rc4::new(&key);
    rc4.apply_keystream(payload);

    SecurityHeader {
        flags: 1,
        key_length_bits: 128,
        password_digest,
        salt,
    }
}

/// Verifies `password` against `header` and decrypts `payload` in place.
pub fn decrypt_section_data(
    header: &SecurityHeader,
    password: Option<&str>,
    payload: &mut [u8],
) -> Result<()> {
    let pw = password.ok_or(CadError::InvalidPassword)?;
    let key = derive_dwg_rc4_key(pw, &header.salt);
    let mut verifier = Md5::new();
    verifier.update(key);
    let mut check = [0u8; 16];
    check.copy_from_slice(&verifier.finalize());

    if check != header.password_digest {
        return Err(CadError::InvalidPassword);
    }

    let mut rc4 = Rc4::new(&key);
    rc4.apply_keystream(payload);
    Ok(())
}

/// Serializes `SecurityHeader` into `AcDb:Security` bytes.
pub fn serialize_security_section(sec: &SecurityHeader) -> Vec<u8> {
    let mut out = Vec::with_capacity(40);
    out.extend_from_slice(&sec.flags.to_le_bytes());
    out.extend_from_slice(&sec.key_length_bits.to_le_bytes());
    out.extend_from_slice(&sec.salt);
    out.extend_from_slice(&sec.password_digest);
    out
}

/// Parses `AcDb:Security` section bytes.
pub fn parse_security_section(data: &[u8]) -> Result<SecurityHeader> {
    if data.len() < 40 {
        return Err(CadError::EncryptionError(
            "truncated AcDb:Security section".to_string(),
        ));
    }
    let flags = u32::from_le_bytes(data[0..4].try_into().unwrap());
    let key_length_bits = u32::from_le_bytes(data[4..8].try_into().unwrap());
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&data[8..24]);
    let mut password_digest = [0u8; 16];
    password_digest.copy_from_slice(&data[24..40]);
    Ok(SecurityHeader {
        flags,
        key_length_bits,
        password_digest,
        salt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc4_encrypt_decrypt_and_wrong_password() {
        let original = b"AcDb:Header binary payload test data";
        let mut buf = original.to_vec();
        let hdr = encrypt_section_data("s3cr3t!", &mut buf);
        assert_ne!(&buf[..], original);

        let wrong = decrypt_section_data(&hdr, Some("wrong"), &mut buf.clone());
        assert!(matches!(wrong, Err(CadError::InvalidPassword)));

        decrypt_section_data(&hdr, Some("s3cr3t!"), &mut buf).unwrap();
        assert_eq!(&buf[..], original);
    }
}
