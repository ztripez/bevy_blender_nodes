//! Runtime string nodes: `Split String` and `String to Value`.
//!
//! Parsing follows Blender: floats use `fast_float::from_chars` (general format, no leading `+`
//! or whitespace) and integers use `std::from_chars` with a base. A failed parse, or a value out
//! of range, yields `0` with length `0`. The length counts the characters of the parsed prefix.

use crate::volume::{DynType, DynamicVal, GeoList};
use std::sync::Arc;

/// Blender `FunctionNodeSplitString`: a non-empty separator splits left to right and keeps empty
/// parts; an empty separator yields the whole string as one item.
#[must_use]
pub fn split_string(text: &str, separator: &str) -> DynamicVal {
    let items = if separator.is_empty() {
        vec![DynamicVal::String(text.to_owned())]
    } else {
        text.split(separator)
            .map(|part| DynamicVal::String(part.to_owned()))
            .collect()
    };
    DynamicVal::List(Arc::new(GeoList {
        elem_type: DynType::String,
        items,
    }))
}

fn digits_end(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|b| !b.is_ascii_digit())
        .map_or(bytes.len(), |p| start + p)
}

fn starts_with_ignore_case(bytes: &[u8], word: &str) -> bool {
    bytes.len() >= word.len() && bytes[..word.len()].eq_ignore_ascii_case(word.as_bytes())
}

/// Byte length of `inf`, `infinity` or `nan` (with an optional `(chars)` suffix) at the start.
fn inf_nan_len(bytes: &[u8]) -> Option<usize> {
    if starts_with_ignore_case(bytes, "infinity") {
        return Some(8);
    }
    if starts_with_ignore_case(bytes, "inf") {
        return Some(3);
    }
    if !starts_with_ignore_case(bytes, "nan") {
        return None;
    }
    if bytes.get(3) == Some(&b'(') {
        let rest = &bytes[4..];
        let n = rest
            .iter()
            .position(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
            .unwrap_or(rest.len());
        if rest.get(n) == Some(&b')') {
            return Some(4 + n + 1);
        }
    }
    Some(3)
}

/// Blender `FunctionNodeStringToValue` with `Float` data type: `(value, length)`.
#[must_use]
pub fn string_to_float(text: &str) -> (f32, i32) {
    let bytes = text.as_bytes();
    let sign = usize::from(bytes.first() == Some(&b'-'));
    if let Some(n) = inf_nan_len(&bytes[sign..]) {
        let value = if bytes[sign].eq_ignore_ascii_case(&b'n') {
            f32::NAN
        } else {
            f32::INFINITY
        };
        let end = sign + n;
        return (if sign == 1 { -value } else { value }, char_len(text, end));
    }
    let int_end = digits_end(bytes, sign);
    let mut end = int_end;
    let mut digits = int_end - sign;
    if bytes.get(end) == Some(&b'.') {
        let frac_end = digits_end(bytes, end + 1);
        digits += frac_end - end - 1;
        end = frac_end;
    }
    if digits == 0 {
        return (0.0, 0);
    }
    let mantissa_end = end;
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exp = end + 1;
        if matches!(bytes.get(exp), Some(b'+' | b'-')) {
            exp += 1;
        }
        let exp_end = digits_end(bytes, exp);
        if exp_end > exp {
            end = exp_end;
        }
    }
    let Ok(value) = text[..end].parse::<f32>() else {
        return (0.0, 0);
    };
    let nonzero = bytes[sign..mantissa_end]
        .iter()
        .any(|b| b.is_ascii_digit() && *b != b'0');
    // `fast_float` reports overflow to infinity and underflow to zero as out of range.
    if value.is_infinite() || (value == 0.0 && nonzero) {
        return (0.0, 0);
    }
    (value, char_len(text, end))
}

/// Blender `FunctionNodeStringToValue` with `Integer` data type: `(value, length)`.
#[must_use]
pub fn string_to_int(text: &str, base: i32) -> (i32, i32) {
    let Ok(radix) = u32::try_from(base) else {
        return (0, 0);
    };
    if !(2..=36).contains(&radix) {
        return (0, 0);
    }
    let bytes = text.as_bytes();
    let negative = bytes.first() == Some(&b'-');
    let start = usize::from(negative);
    let mut magnitude: i64 = 0;
    let mut end = start;
    let mut overflow = false;
    while let Some(digit) = bytes.get(end).and_then(|b| char::from(*b).to_digit(radix)) {
        magnitude = magnitude * i64::from(radix) + i64::from(digit);
        if magnitude > i64::from(i32::MAX) + 1 {
            overflow = true;
            magnitude = i64::from(i32::MAX) + 1;
        }
        end += 1;
    }
    if end == start {
        return (0, 0);
    }
    let value = if negative { -magnitude } else { magnitude };
    match i32::try_from(value) {
        Ok(v) if !overflow => (v, char_len(text, end)),
        _ => (0, 0),
    }
}

fn char_len(text: &str, end: usize) -> i32 {
    i32::try_from(text[..end].chars().count()).unwrap_or(i32::MAX)
}

mod case;

pub use case::{char_to_lower, char_to_upper};

/// Blender `FunctionNodeSliceString`: characters `[position, position + length)`, with both
/// bounds clamped to `0..=len`.
#[must_use]
pub fn slice_string(text: &str, position: i32, length: i32) -> String {
    let start = position.max(0) as usize;
    let end = position.saturating_add(length).max(0) as usize;
    text.chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect()
}

/// Blender `FunctionNodeSetStringCase`: maps each code point on its own, like
/// `BLI_str_utf32_char_to_upper` and `BLI_str_utf32_char_to_lower`.
#[must_use]
pub fn set_string_case(text: &str, upper: bool) -> String {
    text.chars()
        .map(|c| {
            let code = u32::from(c);
            let mapped = if upper {
                char_to_upper(code)
            } else {
                char_to_lower(code)
            };
            char::from_u32(mapped).unwrap_or(c)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_clamps_both_bounds() {
        assert_eq!(slice_string("héllo", 1, 3), "éll");
        assert_eq!(slice_string("hello", -2, 4), "he");
        assert_eq!(slice_string("hello", 3, 10), "lo");
        assert_eq!(slice_string("hello", 2, -1), "");
    }

    #[test]
    fn case_maps_one_code_point_at_a_time() {
        assert_eq!(set_string_case("aßÿ é ǆ Ωω ж", true), "AßŸ É Ǆ ΩΩ Ж");
        assert_eq!(set_string_case("ABÀ Ÿ Ǆ ΩΩ Ж", false), "abà ÿ ǆ ωω ж");
        assert_eq!(char_to_upper(0xF7), 0xF7);
    }

    #[test]
    fn split_keeps_empty_parts() {
        let parts: Vec<String> = split_string("a,,b,", ",")
            .as_list()
            .items
            .iter()
            .map(DynamicVal::as_string)
            .collect();
        assert_eq!(parts, ["a", "", "b", ""]);
        assert_eq!(split_string("abc", "").as_list().items.len(), 1);
    }

    #[test]
    fn float_parsing_matches_fast_float() {
        assert_eq!(string_to_float("1.5e2xyz"), (150.0, 5));
        assert_eq!(string_to_float("-.5"), (-0.5, 3));
        assert_eq!(string_to_float("3e"), (3.0, 1));
        assert_eq!(string_to_float("+1"), (0.0, 0));
        assert_eq!(string_to_float(" 1"), (0.0, 0));
        assert_eq!(string_to_float("1e40"), (0.0, 0));
        assert_eq!(string_to_float("0.0"), (0.0, 3));
        assert_eq!(string_to_float("-Infinity!"), (f32::NEG_INFINITY, 9));
        assert!(string_to_float("nan(x1)").0.is_nan());
        assert_eq!(string_to_float("nan(x1)").1, 7);
    }

    #[test]
    fn int_parsing_matches_from_chars() {
        assert_eq!(string_to_int("ff!", 16), (255, 2));
        assert_eq!(string_to_int("-2147483648", 10), (i32::MIN, 11));
        assert_eq!(string_to_int("2147483648", 10), (0, 0));
        assert_eq!(string_to_int("0x10", 16), (0, 1));
        assert_eq!(string_to_int("12", 1), (0, 0));
        assert_eq!(string_to_int("-", 10), (0, 0));
    }
}
