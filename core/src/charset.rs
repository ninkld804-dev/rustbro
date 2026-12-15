//! Response body decoding: UTF-8, Thai TIS-620 / Windows-874, lossy fallback.

/// Decode HTTP body supporting UTF-8, Thai TIS-620 / Windows-874, and Latin-1 fallback.
pub fn decode_body(bytes: &[u8], content_type: &str) -> String {
    let ct_lower = content_type.to_ascii_lowercase();
    if ct_lower.contains("windows-874") || ct_lower.contains("tis-620") || ct_lower.contains("iso-8859-11") {
        return decode_tis620(bytes);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    // Check meta charset inside first 2KB
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
    if head.contains("windows-874") || head.contains("tis-620") {
        return decode_tis620(bytes);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn decode_tis620(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        match b {
            0x00..=0x7F => out.push(b as char),
            0xA1..=0xDA | 0xDF..=0xFB => {
                if let Some(ch) = char::from_u32(0x0E00 + (b as u32 - 0xA0)) {
                    out.push(ch);
                }
            }
            0x80 => out.push('€'),
            0x85 => out.push('…'),
            0x91 => out.push('‘'),
            0x92 => out.push('’'),
            0x93 => out.push('“'),
            0x94 => out.push('”'),
            0x95 => out.push('•'),
            0x96 => out.push('–'),
            0x97 => out.push('—'),
            _ => out.push(' '),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::decode_body;

    #[test]
    fn test_tis620_header_and_meta() {
        let thai = [0xBB, 0xC3, 0xD0]; // "ประ" in TIS-620
        assert_eq!(decode_body(&thai, "text/html; charset=TIS-620"), "ประ");
        let mut page = b"<meta charset=windows-874>".to_vec();
        page.extend_from_slice(&thai);
        assert!(decode_body(&page, "text/html").ends_with("ประ"));
        assert_eq!(decode_body("ไทย".as_bytes(), "text/html"), "ไทย");
    }
}
