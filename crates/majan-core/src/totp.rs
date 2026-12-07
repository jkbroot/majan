//! Time-based one-time passwords (RFC 6238, HMAC-SHA1, 6 digits, 30 s steps),
//! compatible with Google Authenticator, 1Password, Authy, Microsoft Authenticator.
//!
//! Replay protection: `verify` returns the matched time step, and the caller
//! stores it and rejects any step that is not strictly greater.

use hmac::{Hmac, Mac};
use sha1::Sha1;

use crate::auth::constant_time_eq;

pub const STEP_SECONDS: i64 = 30;
pub const DIGITS: u32 = 6;
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// RFC 4648 base32 without padding (the format authenticator apps expect).
pub fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &b in bytes {
        buffer = (buffer << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            out.push(ALPHABET[((buffer >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in s.chars().filter(|c| !c.is_whitespace() && *c != '=') {
        let v = ALPHABET
            .iter()
            .position(|&a| a as char == c.to_ascii_uppercase())? as u32;
        buffer = (buffer << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push((buffer >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

/// The code for one time step (RFC 4226 dynamic truncation).
pub fn code_at(secret: &[u8], step: i64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(&(step as u64).to_be_bytes());
    let h = mac.finalize().into_bytes();
    let offset = (h[19] & 0x0f) as usize;
    let bin = ((h[offset] as u32 & 0x7f) << 24)
        | ((h[offset + 1] as u32) << 16)
        | ((h[offset + 2] as u32) << 8)
        | h[offset + 3] as u32;
    format!(
        "{:0width$}",
        bin % 10u32.pow(DIGITS),
        width = DIGITS as usize
    )
}

/// Checks `code` at `now` allowing one step of clock drift either way.
/// Returns the matched step, which must be greater than `last_used_step`.
pub fn verify(secret: &[u8], code: &str, now: i64, last_used_step: Option<i64>) -> Option<i64> {
    let code: String = code.chars().filter(char::is_ascii_digit).collect();
    if code.len() != DIGITS as usize {
        return None;
    }
    let current = now.div_euclid(STEP_SECONDS);
    (current - 1..=current + 1)
        .filter(|s| last_used_step.is_none_or(|last| *s > last))
        .find(|s| constant_time_eq(code_at(secret, *s).as_bytes(), code.as_bytes()))
}

/// `otpauth://` URI for QR codes. Issuer and account are percent-encoded.
pub fn provisioning_uri(secret_b32: &str, issuer: &str, account: &str) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    format!(
        "otpauth://totp/{}:{}?secret={secret_b32}&issuer={}&algorithm=SHA1&digits={DIGITS}&period={STEP_SECONDS}",
        enc(issuer),
        enc(account),
        enc(issuer)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const RFC_SECRET: &[u8] = b"12345678901234567890";

    #[test]
    fn rfc6238_vectors() {
        // RFC 6238 Appendix B (SHA1), last 6 of the 8-digit values.
        for (t, expected) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
        ] {
            assert_eq!(code_at(RFC_SECRET, t / STEP_SECONDS), expected, "T={t}");
        }
    }

    #[test]
    fn base32_round_trip() {
        assert_eq!(
            base32_encode(b"12345678901234567890"),
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        );
        assert_eq!(
            base32_decode("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap(),
            b"12345678901234567890"
        );
        assert!(base32_decode("not base32!").is_none());
    }

    #[test]
    fn verifies_with_drift_and_blocks_replay() {
        let now = 1_234_567_890;
        let code = code_at(RFC_SECRET, now / STEP_SECONDS);
        let step =
            verify(RFC_SECRET, &code, now + 25, None).expect("one step of drift is accepted");
        assert_eq!(
            verify(RFC_SECRET, &code, now, Some(step)),
            None,
            "a used step cannot be replayed"
        );
        assert_eq!(verify(RFC_SECRET, &code, now + 120, None), None, "too old");
        assert_eq!(verify(RFC_SECRET, "12345", now, None), None);
        assert!(
            verify(
                RFC_SECRET,
                &format!("{} {}", &code[..3], &code[3..]),
                now,
                None
            )
            .is_some(),
            "spaces are ignored"
        );
    }

    #[test]
    fn provisioning_uri_is_encoded() {
        let uri = provisioning_uri("ABC", "مَجان", "a@b.c");
        assert!(uri.starts_with("otpauth://totp/%D9%85"));
        assert!(uri.contains("secret=ABC&issuer=%D9%85"));
        assert!(uri.contains(":a%40b.c?"));
    }
}
