//! The `{:spec}` part of Format String, parsed like `fmt`'s
//! `[[fill]align][sign][#][0][width][.precision][type]`.

use crate::volume::DynamicVal;

/// A parsed format spec.
#[derive(Debug, Default, PartialEq)]
struct Spec {
    fill: Option<char>,
    align: Option<char>,
    sign: Option<char>,
    alternate: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
    kind: Option<char>,
}

fn digits(chars: &[char], at: &mut usize) -> Option<usize> {
    let start = *at;
    while chars.get(*at).is_some_and(char::is_ascii_digit) {
        *at += 1;
    }
    chars[start..*at].iter().collect::<String>().parse().ok()
}

fn parse(spec: &str) -> Spec {
    let chars: Vec<char> = spec.chars().collect();
    let is_align = |c: Option<&char>| c.is_some_and(|c| matches!(c, '<' | '>' | '^'));
    let mut parsed = Spec::default();
    let mut at = 0;
    if is_align(chars.get(1)) {
        parsed.fill = chars.first().copied();
        parsed.align = chars.get(1).copied();
        at = 2;
    } else if is_align(chars.first()) {
        parsed.align = chars.first().copied();
        at = 1;
    }
    if let Some(&sign @ ('+' | '-' | ' ')) = chars.get(at) {
        parsed.sign = Some(sign);
        at += 1;
    }
    if chars.get(at) == Some(&'#') {
        parsed.alternate = true;
        at += 1;
    }
    if chars.get(at) == Some(&'0') {
        parsed.zero = true;
        at += 1;
    }
    parsed.width = digits(&chars, &mut at).unwrap_or(0);
    if chars.get(at) == Some(&'.') {
        at += 1;
        parsed.precision = digits(&chars, &mut at);
    }
    parsed.kind = chars.get(at).copied();
    parsed
}

/// The digits of `val` without a sign, and whether it is negative and numeric.
fn body(val: &DynamicVal, spec: &Spec) -> (String, bool, bool) {
    match spec.kind {
        Some(kind @ ('d' | 'b' | 'x' | 'X' | 'o')) => {
            let v = val.as_i32();
            let m = v.unsigned_abs();
            let (prefix, text) = match kind {
                'b' => ("0b", format!("{m:b}")),
                'x' => ("0x", format!("{m:x}")),
                'X' => ("0X", format!("{m:X}")),
                'o' => ("0", format!("{m:o}")),
                _ => ("", m.to_string()),
            };
            let prefix = if spec.alternate { prefix } else { "" };
            (format!("{prefix}{text}"), v < 0, true)
        }
        Some(kind @ ('f' | 'F' | 'e' | 'E' | 'g' | 'G')) => {
            let f = val.as_f32();
            let p = spec.precision.unwrap_or(6);
            let text = match kind {
                'e' => format!("{:.p$e}", f.abs()),
                'E' => format!("{:.p$E}", f.abs()),
                _ => format!("{:.p$}", f.abs()),
            };
            (text, f.is_sign_negative(), true)
        }
        _ => match (val, spec.precision) {
            (DynamicVal::Float(f), Some(p)) => (format!("{:.p$}", f.abs()), *f < 0.0, true),
            (DynamicVal::Float(f), None) => (
                val.as_string().trim_start_matches('-').into(),
                *f < 0.0,
                true,
            ),
            (DynamicVal::Int(i), _) => (i.unsigned_abs().to_string(), *i < 0, true),
            _ => (val.as_string(), false, false),
        },
    }
}

/// Appends `val` formatted with `spec`, as `fmt` does for a Format String item.
pub fn format_with_spec(out: &mut String, val: &DynamicVal, spec: &str) {
    if spec.is_empty() {
        out.push_str(&val.as_string());
        return;
    }
    let spec = parse(spec);
    let (text, negative, numeric) = body(val, &spec);
    let sign = match (negative, spec.sign) {
        (true, _) => "-",
        (false, Some('+')) if numeric => "+",
        (false, Some(' ')) if numeric => " ",
        _ => "",
    };
    let len = sign.chars().count() + text.chars().count();
    let pad = spec.width.saturating_sub(len);
    if spec.zero && spec.align.is_none() && numeric {
        out.push_str(sign);
        out.extend(std::iter::repeat_n('0', pad));
        out.push_str(&text);
        return;
    }
    let align = spec.align.unwrap_or(if numeric { '>' } else { '<' });
    let (before, after) = match align {
        '<' => (0, pad),
        '^' => (pad / 2, pad - pad / 2),
        _ => (pad, 0),
    };
    let fill = spec.fill.unwrap_or(' ');
    out.extend(std::iter::repeat_n(fill, before));
    out.push_str(sign);
    out.push_str(&text);
    out.extend(std::iter::repeat_n(fill, after));
}

#[cfg(test)]
mod tests {
    use super::format_with_spec;
    use crate::volume::DynamicVal;

    fn fmt(val: &DynamicVal, spec: &str) -> String {
        let mut out = String::new();
        format_with_spec(&mut out, val, spec);
        out
    }

    #[test]
    fn fill_align_sign_and_zero_follow_fmt() {
        let one = DynamicVal::Int(1);
        assert_eq!(fmt(&one, "1<5"), "11111");
        assert_eq!(fmt(&DynamicVal::Int(0), "0<4"), "0000");
        assert_eq!(fmt(&DynamicVal::Int(-7), "05"), "-0007");
        assert_eq!(fmt(&DynamicVal::Int(7), "+"), "+7");
        assert_eq!(fmt(&DynamicVal::Int(-5), "b"), "-101");
        assert_eq!(fmt(&DynamicVal::Int(255), "#x"), "0xff");
        assert_eq!(fmt(&one, "*^5"), "**1**");
        assert_eq!(fmt(&one, "4"), "   1");
        assert_eq!(fmt(&DynamicVal::String("ab".into()), "4"), "ab  ");
        assert_eq!(fmt(&DynamicVal::Float(-1.5), "08.2f"), "-0001.50");
    }
}
