//! Branding for each tenant: a display name, a primary colour and a logo.
//!
//! The logo is a small raster image recognised by its bytes. SVG is refused:
//! it can carry scripts, and the logo is served from the panel's origin.

/// The largest logo accepted, in bytes.
pub const MAX_LOGO_BYTES: usize = 256 * 1024;
/// The longest display name, in characters.
pub const MAX_NAME_CHARS: usize = 80;

/// A colour written `#rrggbb`.
pub fn valid_color(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// A display name: trimmed, 1 to [`MAX_NAME_CHARS`] characters, no control
/// characters.
pub fn valid_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && n.chars().count() <= MAX_NAME_CHARS && !n.chars().any(char::is_control)
}

/// The content type of a logo, from its first bytes: PNG, JPEG or WebP.
pub fn logo_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() > MAX_LOGO_BYTES {
        return None;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert!(valid_color("#0f766e"));
        assert!(valid_color("#ABCDEF"));
        for bad in [
            "0f766e",
            "#0f766",
            "#0f766e0",
            "#0g766e",
            "red",
            "#fff",
            "",
            "#0f766e;x",
        ] {
            assert!(!valid_color(bad), "{bad}");
        }
    }

    #[test]
    fn names() {
        assert!(valid_name("  شركة النور  "));
        assert!(!valid_name("   "));
        assert!(!valid_name("a\u{0}b"));
        assert!(!valid_name(&"x".repeat(81)));
        assert!(valid_name(&"ب".repeat(80)));
    }

    #[test]
    fn logos_by_their_bytes() {
        assert_eq!(logo_type(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(
            logo_type(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]),
            Some("image/jpeg")
        );
        assert_eq!(logo_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(
            logo_type(b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
            None
        );
        assert_eq!(logo_type(b"<html><script>alert(1)</script>"), None);
        assert_eq!(logo_type(b"GIF89a"), None);
        let mut big = b"\x89PNG\r\n\x1a\n".to_vec();
        big.resize(MAX_LOGO_BYTES + 1, 0);
        assert_eq!(logo_type(&big), None);
    }
}
