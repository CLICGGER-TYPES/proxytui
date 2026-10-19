use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};

/// 宽容的 base64 解码：兼容标准/URL-safe、有无 padding、空白字符。
pub fn b64_decode(input: &str) -> Option<Vec<u8>> {
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() {
        return None;
    }
    for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
        if let Ok(v) = engine.decode(cleaned.as_bytes()) {
            return Some(v);
        }
    }
    // 补齐 padding 再试一次
    let mut padded = cleaned.clone();
    let rem = padded.len() % 4;
    if rem != 0 {
        padded.extend(std::iter::repeat('=').take(4 - rem));
        for engine in [&STANDARD, &URL_SAFE] {
            if let Ok(v) = engine.decode(padded.as_bytes()) {
                return Some(v);
            }
        }
    }
    None
}

pub fn b64_encode(input: &str) -> String {
    STANDARD.encode(input.as_bytes())
}

/// percent-decode，非法序列原样保留。
pub fn pct_decode(input: &str) -> String {
    percent_encoding::percent_decode_str(input)
        .decode_utf8()
        .map(|s| s.to_string())
        .unwrap_or_else(|_| input.to_string())
}

pub fn parse_u16(s: &str, field: &'static str) -> crate::Result<u16> {
    s.trim()
        .parse::<u16>()
        .map_err(|_| crate::Error::InvalidField(format!("{field}={s}")))
}

pub fn truthy(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_variants() {
        assert_eq!(b64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(b64_decode("aGVsbG8").unwrap(), b"hello");
        assert_eq!(b64_decode("aGVsbG8\n").unwrap(), b"hello");
    }

    #[test]
    fn pct() {
        assert_eq!(pct_decode("HK%2001"), "HK 01");
    }
}
