//! blake3 hashes, written as `b3_<64 hex chars>`.

pub const HASH_PREFIX: &str = "b3_";

/// The `prev_hash` of the first event in a chain.
pub const ZERO_HASH: &str = "b3_0000000000000000000000000000000000000000000000000000000000000000";

pub fn b3(data: &[u8]) -> String {
    format!("{HASH_PREFIX}{}", blake3::hash(data).to_hex())
}

/// blake3 over the concatenation of `parts`.
pub fn b3_concat(parts: &[&[u8]]) -> String {
    let mut h = blake3::Hasher::new();
    for p in parts {
        h.update(p);
    }
    format!("{HASH_PREFIX}{}", h.finalize().to_hex())
}

/// Event chain link (spec §4.7): `hash = blake3(prev_hash || canonical_json(event without hash))`,
/// where `prev_hash` is the prefixed hex string.
pub fn chain_hash(prev_hash: &str, canonical_event_without_hash: &str) -> String {
    b3_concat(&[
        prev_hash.as_bytes(),
        canonical_event_without_hash.as_bytes(),
    ])
}

pub fn is_well_formed(h: &str) -> bool {
    h.strip_prefix(HASH_PREFIX)
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_are_prefixed_hex() {
        let h = b3(b"jlbrk");
        assert!(is_well_formed(&h));
        assert!(is_well_formed(ZERO_HASH));
        assert!(!is_well_formed("b3_xyz"));
        assert_eq!(b3_concat(&[b"jl", b"brk"]), h);
    }
}
