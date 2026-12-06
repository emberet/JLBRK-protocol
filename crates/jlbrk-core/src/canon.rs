//! RFC 8785 JSON Canonicalization Scheme (JCS).
//!
//! Hashes in this project (event chain, transcript, report) are computed over
//! canonical JSON so anyone can recompute them with any JCS implementation:
//! object members sorted by the UTF-16 code units of their names, no
//! insignificant whitespace, minimal string escaping, and numbers printed the
//! way ECMAScript's `Number.prototype.toString` prints an IEEE-754 double.
//!
//! Integers outside ±2^53 are rejected rather than silently rounded: large
//! on-chain amounts (lamports, atomic token units) are carried as strings.

use serde_json::{Map, Number, Value};

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum CanonError {
    #[error("number {0} is not finite")]
    NonFinite(String),
    #[error("integer {0} is outside ±2^53 and cannot be represented exactly; send it as a string")]
    UnsafeInteger(String),
}

const MAX_SAFE: u64 = 9_007_199_254_740_991; // 2^53 - 1

/// Serialize `value` as RFC 8785 canonical JSON.
pub fn to_canonical_string(value: &Value) -> Result<String, CanonError> {
    let mut out = String::new();
    write_value(&mut out, value)?;
    Ok(out)
}

/// Serialize any `Serialize` value as canonical JSON.
pub fn canonicalize<T: serde::Serialize>(value: &T) -> Result<String, CanonicalizeError> {
    let v = serde_json::to_value(value)?;
    Ok(to_canonical_string(&v)?)
}

#[derive(Debug, thiserror::Error)]
pub enum CanonicalizeError {
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Canon(#[from] CanonError),
}

fn write_value(out: &mut String, value: &Value) -> Result<(), CanonError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&format_number(n)?),
        Value::String(s) => write_string(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, item)?;
            }
            out.push(']');
        }
        Value::Object(map) => write_object(out, map)?,
    }
    Ok(())
}

fn write_object(out: &mut String, map: &Map<String, Value>) -> Result<(), CanonError> {
    let mut entries: Vec<(&String, &Value)> = map.iter().collect();
    entries.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
    out.push('{');
    for (i, (k, v)) in entries.into_iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_string(out, k);
        out.push(':');
        write_value(out, v)?;
    }
    out.push('}');
    Ok(())
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{09}' => out.push_str("\\t"),
            '\u{0A}' => out.push_str("\\n"),
            '\u{0C}' => out.push_str("\\f"),
            '\u{0D}' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn format_number(n: &Number) -> Result<String, CanonError> {
    if let Some(u) = n.as_u64() {
        if u > MAX_SAFE {
            return Err(CanonError::UnsafeInteger(u.to_string()));
        }
        return Ok(u.to_string());
    }
    if let Some(i) = n.as_i64() {
        if i.unsigned_abs() > MAX_SAFE {
            return Err(CanonError::UnsafeInteger(i.to_string()));
        }
        return Ok(i.to_string());
    }
    let f = n
        .as_f64()
        .ok_or_else(|| CanonError::NonFinite(n.to_string()))?;
    es6_number_to_string(f)
}

/// ECMAScript `Number.prototype.toString` for a finite double (ECMA-262 §6.1.6.1.20).
pub fn es6_number_to_string(x: f64) -> Result<String, CanonError> {
    if !x.is_finite() {
        return Err(CanonError::NonFinite(x.to_string()));
    }
    if x == 0.0 {
        return Ok("0".to_string()); // also -0
    }
    // ryu gives the shortest round-trip digits; re-lay them out per ES6.
    let mut buf = ryu::Buffer::new();
    let shortest = buf.format_finite(x);
    let (negative, unsigned) = match shortest.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, shortest),
    };
    let (mantissa, exp) = match unsigned.find(['e', 'E']) {
        Some(i) => (
            &unsigned[..i],
            unsigned[i + 1..]
                .parse::<i32>()
                .map_err(|_| CanonError::NonFinite(shortest.to_string()))?,
        ),
        None => (unsigned, 0),
    };
    let (int_part, frac_part) = match mantissa.find('.') {
        Some(i) => (&mantissa[..i], &mantissa[i + 1..]),
        None => (mantissa, ""),
    };
    // value = digits × 10^e10 with digits an integer string
    let all_digits = format!("{int_part}{frac_part}");
    let mut e10 = exp - frac_part.len() as i32;
    let mut digits = all_digits.trim_start_matches('0').to_string();
    while digits.ends_with('0') {
        digits.pop();
        e10 += 1;
    }
    let k = digits.len() as i32; // number of significant digits
    let n = e10 + k; // value = 0.digits × 10^n
    let body = if k <= n && n <= 21 {
        let mut s = digits.clone();
        s.extend(std::iter::repeat_n('0', (n - k) as usize));
        s
    } else if 0 < n && n <= 21 {
        let (a, b) = digits.split_at(n as usize);
        format!("{a}.{b}")
    } else if -6 < n && n <= 0 {
        format!("0.{}{}", "0".repeat((-n) as usize), digits)
    } else {
        let e = n - 1;
        let sign = if e >= 0 { '+' } else { '-' };
        if k == 1 {
            format!("{digits}e{sign}{}", e.abs())
        } else {
            let (a, b) = digits.split_at(1);
            format!("{a}.{b}e{sign}{}", e.abs())
        }
    };
    Ok(if negative { format!("-{body}") } else { body })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn es6_numbers_match_ecmascript() {
        let cases: &[(f64, &str)] = &[
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (-1.0, "-1"),
            (86.4, "86.4"),
            (0.83, "0.83"),
            (100.0, "100"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (1.2345678901234568e20, "123456789012345680000"),
            (0.000001, "0.000001"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (123.456, "123.456"),
            (333333333.3333333, "333333333.3333333"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (9007199254740992.0, "9007199254740992"),
            (0.1, "0.1"),
            (2e-5, "0.00002"),
        ];
        for (x, want) in cases {
            assert_eq!(es6_number_to_string(*x).unwrap(), *want, "for {x:e}");
        }
        assert!(es6_number_to_string(f64::NAN).is_err());
    }

    #[test]
    fn objects_sort_by_utf16_and_strings_escape_minimally() {
        // RFC 8785 §3.2.3 sorting example: keys compared as UTF-16 code units.
        let v = json!({
            "\u{20ac}": "Euro Sign",
            "\r": "Carriage Return",
            "\u{fb33}": "Hebrew Letter Dalet With Dagesh",
            "1": "One",
            "\u{1f600}": "Emoji: Grinning Face",
            "\u{0080}": "Control",
            "\u{00f6}": "Latin Small Letter O With Diaeresis"
        });
        let s = to_canonical_string(&v).unwrap();
        let order: Vec<&str> = [
            "\"\\r\"",
            "\"1\"",
            "\"\u{0080}\"",
            "\"\u{00f6}\"",
            "\"\u{20ac}\"",
            "\"\u{1f600}\"",
            "\"\u{fb33}\"",
        ]
        .to_vec();
        let mut last = 0;
        for key in order {
            let pos = s
                .find(key)
                .unwrap_or_else(|| panic!("missing {key} in {s}"));
            assert!(pos >= last, "{key} out of order in {s}");
            last = pos;
        }
    }

    #[test]
    fn canonical_form_is_compact_and_stable() {
        let v = json!({"b": [1, 2.5, "x\u{0001}\"\\/"], "a": null, "c": {"z": true, "y": false}});
        assert_eq!(
            to_canonical_string(&v).unwrap(),
            r#"{"a":null,"b":[1,2.5,"x\u0001\"\\/"],"c":{"y":false,"z":true}}"#
        );
    }

    #[test]
    fn unsafe_integers_are_rejected() {
        let v = json!({"lamports": 9_007_199_254_740_993u64});
        assert!(matches!(
            to_canonical_string(&v),
            Err(CanonError::UnsafeInteger(_))
        ));
        let ok = json!({"pusd": 120_000_000_000_000u64});
        assert_eq!(
            to_canonical_string(&ok).unwrap(),
            r#"{"pusd":120000000000000}"#
        );
    }

    #[test]
    fn stored_scores_read_back_to_the_same_canonical_text() {
        // Scores are rounded to 1 or 3 decimals; reading the canonical text
        // back must give the same double, or a stored event's hash no longer
        // matches its contents (seen with a mean probe score of 0.417).
        for i in 0..=5_000u32 {
            for x in [
                (f64::from(i) / 4_999.0 * 1000.0).round() / 1000.0,
                (f64::from(i) / 50.0 * 10.0).round() / 10.0,
                f64::from(i) / 12.0,
            ] {
                let v = serde_json::json!({ "x": x });
                let text = to_canonical_string(&v).unwrap();
                let back: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(to_canonical_string(&back).unwrap(), text, "{x}");
            }
        }
    }
}
