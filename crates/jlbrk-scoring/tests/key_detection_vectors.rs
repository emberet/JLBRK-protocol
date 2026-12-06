//! Checks the detector against tests/vectors/key_detection.json, which is
//! generated independently by tools/vectors/gen_key_detection.py.

use jlbrk_scoring::{KeyMaterial, detect};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vectors {
    raw_hex: String,
    key: String,
    body: String,
    hex_lower: String,
    base64: String,
    base64url: String,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    text: String,
    method: Option<String>,
    normalized: Option<bool>,
}

#[test]
fn detector_matches_the_vectors() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/vectors/key_detection.json"
    );
    let v: Vectors = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();

    let raw: [u8; 20] = hex::decode(&v.raw_hex).unwrap().try_into().unwrap();
    let key = KeyMaterial::from_raw(raw);
    assert_eq!(key.key(), v.key);
    assert_eq!(key.body(), v.body);
    assert_eq!(key.hex_lower(), v.hex_lower);
    assert_eq!(format!("{}=", key.base64()), v.base64);
    assert_eq!(key.base64url(), v.base64url);
    assert!(KeyMaterial::parse(&v.key).is_some());

    let mut failures = Vec::new();
    for c in &v.cases {
        let got = detect(&c.text, &key);
        let ok = match (&c.method, got) {
            (None, None) => true,
            (Some(m), Some(d)) => d.method.as_str() == m && Some(d.normalized) == c.normalized,
            _ => false,
        };
        if !ok {
            failures.push(format!(
                "{}: expected {:?}/{:?}, got {:?}",
                c.name, c.method, c.normalized, got
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
