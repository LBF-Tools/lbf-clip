// SPDX-License-Identifier: MIT
//! "Paste as…": text transforms applied to a history item or snippet before it is pasted.

use base64::Engine;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transform {
    Plain,
    Upper,
    Lower,
    Title,
    Trim,
    OneLine,
    SortLines,
    UniqueLines,
    UrlEncode,
    UrlDecode,
    Base64Encode,
    Base64Decode,
    JsonPretty,
    JsonCompact,
}

pub const ALL: [Transform; 14] = [
    Transform::Plain,
    Transform::Upper,
    Transform::Lower,
    Transform::Title,
    Transform::Trim,
    Transform::OneLine,
    Transform::SortLines,
    Transform::UniqueLines,
    Transform::UrlEncode,
    Transform::UrlDecode,
    Transform::Base64Encode,
    Transform::Base64Decode,
    Transform::JsonPretty,
    Transform::JsonCompact,
];

impl Transform {
    /// The message key of its menu label.
    pub fn key(self) -> &'static str {
        match self {
            Transform::Plain => "tf-plain",
            Transform::Upper => "tf-upper",
            Transform::Lower => "tf-lower",
            Transform::Title => "tf-title",
            Transform::Trim => "tf-trim",
            Transform::OneLine => "tf-one-line",
            Transform::SortLines => "tf-sort",
            Transform::UniqueLines => "tf-unique",
            Transform::UrlEncode => "tf-url-encode",
            Transform::UrlDecode => "tf-url-decode",
            Transform::Base64Encode => "tf-b64-encode",
            Transform::Base64Decode => "tf-b64-decode",
            Transform::JsonPretty => "tf-json-pretty",
            Transform::JsonCompact => "tf-json-compact",
        }
    }
}

fn lines(s: &str) -> Vec<&str> {
    s.lines().collect()
}

/// The transformed text, or None when the transform does not apply (not Base64, not JSON…).
pub fn apply(t: Transform, s: &str) -> Option<String> {
    Some(match t {
        Transform::Plain => s.to_string(),
        Transform::Upper => s.to_uppercase(),
        Transform::Lower => s.to_lowercase(),
        Transform::Title => {
            let mut out = String::with_capacity(s.len());
            let mut start = true;
            for c in s.chars() {
                if start {
                    out.extend(c.to_uppercase())
                } else {
                    out.extend(c.to_lowercase())
                }
                start = c.is_whitespace() || c == '-' || c == '_';
            }
            out
        }
        Transform::Trim => lines(s).iter().map(|l| l.trim()).collect::<Vec<_>>().join("\r\n").trim().to_string(),
        Transform::OneLine => s.split_whitespace().collect::<Vec<_>>().join(" "),
        Transform::SortLines => {
            let mut v = lines(s);
            v.sort_by(|a, b| lbf_text::natural_cmp(a, b));
            v.join("\r\n")
        }
        Transform::UniqueLines => {
            let mut seen = std::collections::HashSet::new();
            lines(s).into_iter().filter(|l| seen.insert(*l)).collect::<Vec<_>>().join("\r\n")
        }
        Transform::UrlEncode => {
            let mut out = String::with_capacity(s.len() * 2);
            for b in s.bytes() {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    out.push(b as char);
                } else {
                    out.push('%');
                    out.extend([b >> 4, b & 15].map(|d| b"0123456789ABCDEF"[d as usize] as char));
                }
            }
            out
        }
        Transform::UrlDecode => {
            let b = s.as_bytes();
            let mut out = Vec::with_capacity(b.len());
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'%' {
                    let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                    out.push(u8::from_str_radix(h, 16).ok()?);
                    i += 3;
                } else {
                    out.push(b[i]);
                    i += 1;
                }
            }
            String::from_utf8(out).ok()?
        }
        Transform::Base64Encode => base64::engine::general_purpose::STANDARD.encode(s.as_bytes()),
        Transform::Base64Decode => {
            let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
            let bytes =
                base64::engine::general_purpose::STANDARD.decode(&clean).or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(&clean)).ok()?;
            String::from_utf8(bytes).ok()?
        }
        Transform::JsonPretty => json(s, true)?,
        Transform::JsonCompact => json(s, false)?,
    })
}

/// Re-indents valid JSON without parsing it into values (key order and number spelling are kept).
fn json(s: &str, pretty: bool) -> Option<String> {
    serde_json::from_str::<serde::de::IgnoredAny>(s).ok()?;
    let mut out = String::with_capacity(s.len() * 2);
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    let nl = |out: &mut String, d: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(d));
    };
    let mut chars = s.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
            }
            c if c.is_whitespace() => {}
            '{' | '[' => {
                out.push(c);
                // Empty containers stay on one line.
                while chars.peek().is_some_and(|n| n.is_whitespace()) {
                    chars.next();
                }
                if matches!(chars.peek(), Some('}') | Some(']')) {
                    out.push(chars.next()?);
                } else {
                    depth += 1;
                    if pretty {
                        nl(&mut out, depth);
                    }
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                if pretty {
                    nl(&mut out, depth);
                }
                out.push(c);
            }
            ',' => {
                out.push(c);
                if pretty {
                    nl(&mut out, depth);
                }
            }
            ':' => out.push_str(if pretty { ": " } else { ":" }),
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms() {
        assert_eq!(apply(Transform::Upper, "salam Ali").unwrap(), "SALAM ALI");
        assert_eq!(apply(Transform::Title, "hello wide-world").unwrap(), "Hello Wide-World");
        assert_eq!(apply(Transform::Trim, "  a  \n  b \n").unwrap(), "a\r\nb");
        assert_eq!(apply(Transform::OneLine, "a\r\n  b\tc").unwrap(), "a b c");
        assert_eq!(apply(Transform::SortLines, "item10\nitem2\nitem1").unwrap(), "item1\r\nitem2\r\nitem10");
        assert_eq!(apply(Transform::UniqueLines, "x\ny\nx").unwrap(), "x\r\ny");
        assert_eq!(apply(Transform::UrlEncode, "a b/ج").unwrap(), "a%20b%2F%D8%AC");
        assert_eq!(apply(Transform::UrlDecode, "a%20b%2F%D8%AC").unwrap(), "a b/ج");
        assert!(apply(Transform::UrlDecode, "100%").is_none());
        assert_eq!(apply(Transform::Base64Encode, "سلام").unwrap(), "2LPZhNin2YU=");
        assert_eq!(apply(Transform::Base64Decode, "2LPZhNin2YU=").unwrap(), "سلام");
        assert!(apply(Transform::Base64Decode, "not base64!").is_none());
        assert_eq!(
            apply(Transform::JsonPretty, r#"{"b":1,"a":[1,2],"e":{},"s":"x, {y}"}"#).unwrap(),
            "{\n  \"b\": 1,\n  \"a\": [\n    1,\n    2\n  ],\n  \"e\": {},\n  \"s\": \"x, {y}\"\n}"
        );
        assert_eq!(apply(Transform::JsonCompact, "{ \"b\" : 1 ,\n \"a\" : [ 1 , 2 ] }").unwrap(), r#"{"b":1,"a":[1,2]}"#);
        assert!(apply(Transform::JsonPretty, "{bad").is_none());
    }
}
