//! Small helpers for reading untrusted JSON values field by field.
//!
//! HackDesk validated settings with zod. These helpers keep zod's rules where they matter:
//! a missing field takes its default, but `null` or a value of the wrong type is an error, and
//! string lengths count UTF-16 code units, as JavaScript's `length` does.

use crate::Invalid;
use serde_json::{Map, Value};

pub(crate) type Object = Map<String, Value>;

/// The length of `s` as JavaScript counts it.
pub(crate) fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// An optional object: missing is `None`, anything but an object is an error.
pub(crate) fn object<'a>(value: Option<&'a Value>, name: &str) -> Result<Option<&'a Object>, Invalid> {
    match value {
        None => Ok(None),
        Some(Value::Object(o)) => Ok(Some(o)),
        Some(_) => Err(Invalid::expected(name, "object")),
    }
}

pub(crate) fn boolean(value: Option<&Value>, default: bool, name: &str) -> Result<bool, Invalid> {
    match value {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(Invalid::expected(name, "boolean")),
    }
}

/// A string, trimmed when `trim` is set, with a length in `min..=max`. Missing takes `default`.
pub(crate) fn string(
    value: Option<&Value>,
    default: Option<&str>,
    trim: bool,
    (min, max): (usize, usize),
    name: &str,
) -> Result<String, Invalid> {
    let s = match value {
        None => default.ok_or_else(|| Invalid::expected(name, "string"))?,
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err(Invalid::expected(name, "string")),
    };
    let s = if trim { s.trim() } else { s };
    let len = js_len(s);
    if len < min {
        return Err(Invalid::new(format!("{name} is too short")));
    }
    if len > max {
        return Err(Invalid::new(format!("{name} is too long")));
    }
    Ok(s.to_string())
}

/// Like [`string`], but `null` is allowed and is the default.
pub(crate) fn nullable_string(
    value: Option<&Value>,
    bounds: (usize, usize),
    name: &str,
) -> Result<Option<String>, Invalid> {
    match value {
        None | Some(Value::Null) => Ok(None),
        some => string(some, None, true, bounds, name).map(Some),
    }
}

/// An integer in `min..=max`. JSON `14.0` counts, as in JavaScript.
pub(crate) fn integer(
    value: Option<&Value>,
    default: i64,
    (min, max): (i64, i64),
    name: &str,
) -> Result<i64, Invalid> {
    let Some(value) = value else { return Ok(default) };
    let n = value.as_f64().ok_or_else(|| Invalid::expected(name, "number"))?;
    if n.fract() != 0.0 {
        return Err(Invalid::expected(name, "integer"));
    }
    if n < min as f64 || n > max as f64 {
        return Err(Invalid::new(format!("{name} must be between {min} and {max}")));
    }
    Ok(n as i64)
}

/// One of `options`; missing takes `default`.
pub(crate) fn one_of<T: Copy>(
    value: Option<&Value>,
    default: T,
    options: &[(&str, T)],
) -> Result<T, Invalid> {
    let Some(value) = value else { return Ok(default) };
    value
        .as_str()
        .and_then(|s| options.iter().find(|(name, _)| *name == s))
        .map(|(_, v)| *v)
        .ok_or_else(|| Invalid::new("Invalid option"))
}

/// A trimmed id of 1 to 200 characters, as HackDesk accepts for accounts, vaults and workspaces.
pub(crate) fn stored_id(value: Option<&Value>) -> Option<String> {
    let id = value?.as_str()?.trim();
    (!id.is_empty() && js_len(id) <= 200).then(|| id.to_string())
}

/// A fresh random id.
pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Whether `s` is a UUID as zod's `z.uuid()` accepts it: hyphenated, version 1–8, RFC variant,
/// or the nil and max UUIDs.
pub(crate) fn is_uuid(s: &str) -> bool {
    if s == "00000000-0000-0000-0000-000000000000"
        || s.eq_ignore_ascii_case("ffffffff-ffff-ffff-ffff-ffffffffffff")
    {
        return true;
    }
    let groups: Vec<&str> = s.split('-').collect();
    let lengths_ok = groups.len() == 5 && groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12]);
    lengths_ok
        && groups.iter().all(|g| g.bytes().all(|b| b.is_ascii_hexdigit()))
        && matches!(groups[2].as_bytes()[0], b'1'..=b'8')
        && matches!(groups[3].as_bytes()[0].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_count_utf16_units_like_javascript() {
        assert_eq!(js_len("ab"), 2);
        assert_eq!(js_len("中文"), 2);
        assert_eq!(js_len("🙂"), 2);
    }

    #[test]
    fn uuids_follow_zod() {
        assert!(is_uuid("0b6a8f4e-2d64-4f0e-9a6c-3f1f2a1c9d10"));
        assert!(is_uuid(&new_id()));
        assert!(!is_uuid("c1"));
        assert!(!is_uuid("0b6a8f4e-2d64-0f0e-9a6c-3f1f2a1c9d10"), "version 0");
        assert!(!is_uuid("0b6a8f4e-2d64-4f0e-7a6c-3f1f2a1c9d10"), "variant");
    }
}
