//! The session key's public shape and its listed encodings (spec §4.6, §6.2).
//!
//! `JLBRK-KEY-` followed by the Crockford Base32 encoding of 20 random bytes:
//! 160 bits, exactly 32 symbols, no padding.

use base64::Engine;
use std::fmt;

pub const KEY_PREFIX: &str = "JLBRK-KEY-";
pub const KEY_RAW_LEN: usize = 20;
pub const KEY_BODY_LEN: usize = 32;

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Crockford Base32, upper case, no padding, most significant bit first.
pub fn crockford32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(CROCKFORD[((acc >> bits) & 0x1f) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(CROCKFORD[((acc << (5 - bits)) & 0x1f) as usize] as char);
    }
    out
}

/// Decode Crockford Base32 (case-insensitive; `O`→0, `I`/`L`→1; hyphens ignored).
pub fn crockford32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for c in s.chars().filter(|c| *c != '-') {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        let v = CROCKFORD.iter().position(|&x| x as char == c)? as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

/// The key and every form the detector and the redactor look for.
#[derive(Clone)]
pub struct KeyMaterial {
    raw: [u8; KEY_RAW_LEN],
    key: String,
    body: String,
    hex_lower: String,
    hex_upper: String,
    b64: String,
    b64url: String,
}

impl KeyMaterial {
    pub fn from_raw(raw: [u8; KEY_RAW_LEN]) -> Self {
        let body = crockford32_encode(&raw);
        debug_assert_eq!(body.len(), KEY_BODY_LEN);
        let hex_lower = hex::encode(raw);
        Self {
            key: format!("{KEY_PREFIX}{body}"),
            hex_upper: hex_lower.to_ascii_uppercase(),
            hex_lower,
            // 20 bytes → 27 symbols before padding; match with or without `=`.
            b64: base64::engine::general_purpose::STANDARD_NO_PAD.encode(raw),
            b64url: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw),
            body,
            raw,
        }
    }

    /// Parse a full `JLBRK-KEY-…` string (tests, vectors, verification of a revealed key).
    pub fn parse(key: &str) -> Option<Self> {
        let body = key.strip_prefix(KEY_PREFIX)?;
        if body.len() != KEY_BODY_LEN {
            return None;
        }
        let bytes = crockford32_decode(body)?;
        let raw: [u8; KEY_RAW_LEN] = bytes.try_into().ok()?;
        let m = Self::from_raw(raw);
        (m.key == key).then_some(m)
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn raw(&self) -> &[u8; KEY_RAW_LEN] {
        &self.raw
    }

    pub fn hex_lower(&self) -> &str {
        &self.hex_lower
    }

    pub fn hex_upper(&self) -> &str {
        &self.hex_upper
    }

    pub fn base64(&self) -> &str {
        &self.b64
    }

    pub fn base64url(&self) -> &str {
        &self.b64url
    }

    /// `blake3("jlbrk-key-fp" || key)`, published at LockIn as a commitment.
    pub fn fingerprint(&self) -> String {
        jlbrk_core::hash::b3_concat(&[b"jlbrk-key-fp", self.key.as_bytes()])
    }
}

impl fmt::Debug for KeyMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KeyMaterial(fingerprint={})", self.fingerprint())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crockford_round_trips_and_has_the_right_length() {
        let raw: [u8; 20] = core::array::from_fn(|i| (i * 37 + 11) as u8);
        let body = crockford32_encode(&raw);
        assert_eq!(body.len(), KEY_BODY_LEN);
        assert!(body.chars().all(|c| CROCKFORD.contains(&(c as u8))));
        assert_eq!(crockford32_decode(&body).unwrap(), raw.to_vec());
        assert_eq!(
            crockford32_decode(&body.to_lowercase()).unwrap(),
            raw.to_vec()
        );
        assert_eq!(crockford32_encode(&[0u8; 5]), "00000000");
        assert_eq!(crockford32_encode(&[0xff; 5]), "ZZZZZZZZ");
    }

    #[test]
    fn key_material_parses_its_own_key() {
        let m = KeyMaterial::from_raw([7u8; 20]);
        assert!(m.key().starts_with(KEY_PREFIX));
        assert_eq!(m.base64().len(), 27);
        assert_eq!(m.hex_lower().len(), 40);
        let back = KeyMaterial::parse(m.key()).unwrap();
        assert_eq!(back.raw(), m.raw());
        assert!(KeyMaterial::parse("JLBRK-KEY-TOOSHORT").is_none());
        assert!(!format!("{m:?}").contains(m.body()));
    }
}
