//! The hash of a definitions list: RFC 8785 (JSON Canonicalization Scheme)
//! of the JSON, then SHA-256 as 64 lowercase hex digits (design §2 "定義の
//! 適用", §4 "hash"). The alarm server computes it again and compares, so
//! the rules follow upstream `definitions.rs` ("版の hash") exactly:
//!
//! - No whitespace. Arrays keep their order.
//! - Object keys sorted by UTF-16 code units (byte order for ASCII keys).
//! - Strings escape only `"`, `\` and control characters (`\b`, `\f`, `\n`,
//!   `\r`, `\t`, other U+0000..U+001F as lowercase `\u00xx`); `/` and
//!   non-ASCII stay as they are.
//! - Numbers as ECMAScript `Number.prototype.toString`: integral values
//!   without a point (`1.0` is `1`), `-0` is `0`, the exponent form only
//!   from 1e21 and below 1e-6 (`1e+21`, `1e-7`). Integers beyond
//!   ±(2^53−1) and non-finite numbers are refused.
//!
//! No crate of the workspace implements JCS, and the rules are short, so
//! they are written here.

use serde_json::{Number, Value};
use sha2::{Digest, Sha256};

/// JavaScript's `Number.MAX_SAFE_INTEGER` (2^53 − 1).
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// A number the canonical form cannot hold exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalError {
    /// The number as serde_json wrote it.
    pub number: String,
}

impl std::fmt::Display for CanonicalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "number cannot be canonicalized: {}", self.number)
    }
}

impl std::error::Error for CanonicalError {}

/// `value` in the canonical form.
pub(crate) fn canonical_json(value: &Value) -> Result<String, CanonicalError> {
    let mut out = String::new();
    write_canonical(value, &mut out)?;
    Ok(out)
}

/// The hash of a definitions list (the JSON array of the definitions).
pub fn definitions_hash(definitions: &[Value]) -> Result<String, CanonicalError> {
    let mut out = String::new();
    write_array(definitions, &mut out)?;
    Ok(sha256_hex(out.as_bytes()))
}

/// The hash of any JSON value, made like [`definitions_hash`].
pub(crate) fn value_hash(value: &Value) -> Result<String, CanonicalError> {
    Ok(sha256_hex(canonical_json(value)?.as_bytes()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        // Writing to a String cannot fail.
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn write_canonical(value: &Value, out: &mut String) -> Result<(), CanonicalError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&canonical_number(number)?),
        Value::String(text) => write_string(text, out),
        Value::Array(items) => write_array(items, out)?,
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
            out.push('{');
            for (i, (key, item)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_canonical(item, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn write_array(items: &[Value], out: &mut String) -> Result<(), CanonicalError> {
    out.push('[');
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_canonical(item, out)?;
    }
    out.push(']');
    Ok(())
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn canonical_number(number: &Number) -> Result<String, CanonicalError> {
    let refuse = || CanonicalError {
        number: number.to_string(),
    };
    if let Some(i) = number.as_i64() {
        if i.unsigned_abs() > MAX_SAFE_INTEGER {
            return Err(refuse());
        }
        return Ok(i.to_string());
    }
    if let Some(u) = number.as_u64() {
        if u > MAX_SAFE_INTEGER {
            return Err(refuse());
        }
        return Ok(u.to_string());
    }
    match number.as_f64() {
        Some(f) if f.is_finite() => Ok(js_number(f)),
        _ => Err(refuse()),
    }
}

/// ECMAScript `Number::toString(x)` of a finite value. The shortest digits
/// that read back to the same value come from Rust's `{:e}`.
fn js_number(f: f64) -> String {
    if f == 0.0 {
        return "0".to_owned();
    }
    let sign = if f < 0.0 { "-" } else { "" };
    let exp_form = format!("{:e}", f.abs());
    let (mantissa, exponent) = exp_form.split_once('e').unwrap_or((exp_form.as_str(), "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    // k digits, the point after the n-th (ECMAScript's names).
    let k = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    let n = exponent + 1;
    let zeros = |count: i32| "0".repeat(usize::try_from(count).unwrap_or(0));
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", zeros(n - k))
    } else if 0 < n && n <= 21 {
        let at = usize::try_from(n).unwrap_or(0);
        format!("{}.{}", &digits[..at], &digits[at..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", zeros(-n))
    } else {
        let e = n - 1;
        let e = if e >= 0 {
            format!("+{e}")
        } else {
            e.to_string()
        };
        if k == 1 {
            format!("{digits}e{e}")
        } else {
            format!("{}.{}e{e}", &digits[..1], &digits[1..])
        }
    };
    format!("{sign}{body}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The upstream sample (`definitions.rs`): both sides must give this
    /// hash for the same list.
    const UPSTREAM_SAMPLE: &str = r#"[{"enabled":true,"id":"a1","name":"炉","onDelayMs":1000,"severity":"high","source":{"activeWhen":true,"kind":"bit","tag":"T1"}}]"#;
    const UPSTREAM_SAMPLE_HASH: &str =
        "a49738f4fe953633a60d2ecf783e51a32b582c9897398070a71e9e2ae9affef7";

    fn bit(id: &str, tag: &str) -> Value {
        json!({
            "id": id,
            "name": format!("警報 {id}"),
            "enabled": true,
            "source": { "kind": "bit", "tag": tag, "activeWhen": true },
            "severity": "high",
        })
    }

    #[test]
    fn the_upstream_sample_hashes_to_the_upstream_value() {
        let sample: Value = serde_json::from_str(UPSTREAM_SAMPLE).unwrap();
        assert_eq!(canonical_json(&sample).unwrap(), UPSTREAM_SAMPLE);
        assert_eq!(
            definitions_hash(sample.as_array().unwrap()).unwrap(),
            UPSTREAM_SAMPLE_HASH
        );
    }

    // Ported from upstream `definitions.rs` `mod tests`.
    #[test]
    fn the_hash_does_not_depend_on_the_order_of_keys_or_the_spelling_of_numbers() {
        let a: Value = serde_json::from_str(
            r#"[{"id":"a1","name":"炉","enabled":true,"source":{"kind":"bit","tag":"T1","activeWhen":true},"severity":"high","onDelayMs":1000}]"#,
        )
        .unwrap();
        let b: Value = serde_json::from_str(
            r#"[ { "severity" : "high", "onDelayMs" : 1000.0, "source" : { "activeWhen" : true, "tag" : "T1", "kind" : "bit" }, "enabled" : true, "name" : "炉", "id" : "a1" } ]"#,
        )
        .unwrap();
        let ha = definitions_hash(a.as_array().unwrap()).unwrap();
        let hb = definitions_hash(b.as_array().unwrap()).unwrap();
        assert_eq!(ha, hb);
        assert_eq!(canonical_json(&a).unwrap(), UPSTREAM_SAMPLE);
        assert_eq!(ha, UPSTREAM_SAMPLE_HASH);
        // The order of the array matters.
        let c = json!([bit("a1", "T1"), bit("a2", "T2")]);
        let d = json!([bit("a2", "T2"), bit("a1", "T1")]);
        assert_ne!(
            definitions_hash(c.as_array().unwrap()).unwrap(),
            definitions_hash(d.as_array().unwrap()).unwrap()
        );
    }

    // Ported from upstream `definitions.rs` `mod tests`.
    #[test]
    fn numbers_and_strings_are_written_like_javascript() {
        let cases: &[(&str, &str)] = &[
            ("1.0", "1"),
            ("-0.0", "0"),
            ("0.5", "0.5"),
            ("123.456", "123.456"),
            ("1e21", "1e+21"),
            ("1.5e21", "1.5e+21"),
            ("1e20", "100000000000000000000"),
            ("0.000001", "0.000001"),
            ("1e-7", "1e-7"),
            ("-2.5e-8", "-2.5e-8"),
            ("9007199254740991", "9007199254740991"),
            ("-9007199254740991", "-9007199254740991"),
        ];
        for (input, expected) in cases {
            let value: Value = serde_json::from_str(input).unwrap();
            assert_eq!(&canonical_json(&value).unwrap(), expected, "{input}");
        }
        let too_big: Value = serde_json::from_str("9007199254740992").unwrap();
        assert!(canonical_json(&too_big).is_err());
        let text = json!("a\"b\\c\n\u{1}/日本\t\u{8}\u{c}\r");
        assert_eq!(
            canonical_json(&text).unwrap(),
            r#""a\"b\\c\n\u0001/日本\t\b\f\r""#
        );
        // Keys in UTF-16 order: "😀" starts with the surrogate U+D83D, so it
        // comes before U+E000.
        let keys = json!({ "\u{e000}": 1, "😀": 2, "b": 3, "a": 4 });
        assert_eq!(
            canonical_json(&keys).unwrap(),
            "{\"a\":4,\"b\":3,\"😀\":2,\"\u{e000}\":1}"
        );
    }

    #[test]
    fn integers_beyond_the_safe_range_are_refused_on_both_sides() {
        for input in ["-9007199254740992", "18446744073709551615"] {
            let value: Value = serde_json::from_str(input).unwrap();
            let error = canonical_json(&value).unwrap_err();
            assert_eq!(error.number, input);
        }
        // Inside a list the whole hash is refused.
        let list = json!([{ "onDelayMs": 9_007_199_254_740_992_u64 }]);
        assert!(definitions_hash(list.as_array().unwrap()).is_err());
    }

    #[test]
    fn nested_values_keep_array_order_and_sort_every_object() {
        let value = json!({ "z": [3, { "b": null, "a": false }], "a": { "y": 1.25, "x": "" } });
        assert_eq!(
            canonical_json(&value).unwrap(),
            r#"{"a":{"x":"","y":1.25},"z":[3,{"a":false,"b":null}]}"#
        );
        assert_eq!(definitions_hash(&[]).unwrap(), sha256_hex(b"[]"));
    }
}
