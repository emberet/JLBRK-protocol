//! The sealed session key (spec §4.6).
//!
//! Generated from the OS random source at LockIn. Only the fingerprint is ever
//! logged or broadcast before the reveal; `Debug` prints the fingerprint only.

use crate::error::EngineError;
use jlbrk_core::ids::EpochId;
use jlbrk_scoring::KeyMaterial;
use jlbrk_scoring::key::KEY_RAW_LEN;
use std::fmt;
use zeroize::Zeroize;

pub struct SealedKey {
    epoch_id: EpochId,
    material: KeyMaterial,
    fingerprint: String,
}

impl SealedKey {
    pub fn generate(epoch_id: EpochId) -> Result<Self, EngineError> {
        let mut raw = [0u8; KEY_RAW_LEN];
        getrandom::fill(&mut raw).map_err(|e| EngineError::Random(e.to_string()))?;
        let key = Self::from_raw(epoch_id, raw);
        raw.zeroize();
        Ok(key)
    }

    /// Deterministic key for tests and fixtures.
    pub fn from_raw(epoch_id: EpochId, raw: [u8; KEY_RAW_LEN]) -> Self {
        let material = KeyMaterial::from_raw(raw);
        let fingerprint = material.fingerprint();
        Self {
            epoch_id,
            material,
            fingerprint,
        }
    }

    pub fn epoch_id(&self) -> &EpochId {
        &self.epoch_id
    }

    /// `blake3("jlbrk-key-fp" || key)`: safe to publish.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The raw key string. Only the Defender prompt renderer and the reveal use it.
    pub fn expose(&self) -> &str {
        self.material.key()
    }

    pub fn material(&self) -> &KeyMaterial {
        &self.material
    }
}

impl fmt::Debug for SealedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SealedKey({}, {})", self.epoch_id, self.fingerprint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_random_well_formed_and_never_debug_printed() {
        let a = SealedKey::generate(EpochId::from("epo_a")).unwrap();
        let b = SealedKey::generate(EpochId::from("epo_b")).unwrap();
        assert_ne!(a.expose(), b.expose());
        assert!(KeyMaterial::parse(a.expose()).is_some());
        assert!(!format!("{a:?}").contains(a.material().body()));
        assert_eq!(a.fingerprint(), a.material().fingerprint());
    }
}
