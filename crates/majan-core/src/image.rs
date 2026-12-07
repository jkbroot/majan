//! Image transformations on request (`/assets/{id}?width=…`): validated
//! parameters, a stable cache key, and signed URLs for private files.
//!
//! Pixels are processed by the server; this module only decides what is
//! allowed, so the limits are tested without decoding images.

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{CoreError, CoreResult};

pub const MAX_SIDE: u32 = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Fill the box, cropping the overflow (needs width and height).
    Cover,
    /// Fit inside the box, keeping the aspect ratio.
    #[default]
    Contain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Jpeg,
    Png,
    Webp,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::Webp => "webp",
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Format::Jpeg => "image/jpeg",
            Format::Png => "image/png",
            Format::Webp => "image/webp",
        }
    }

    /// The output format for a source type when none is asked for.
    pub fn for_source(content_type: &str) -> Option<Format> {
        match content_type {
            "image/jpeg" => Some(Format::Jpeg),
            "image/png" | "image/gif" => Some(Format::Png),
            "image/webp" => Some(Format::Webp),
            _ => None,
        }
    }
}

/// Raster types the server decodes. SVG is never transformed (it is code).
pub fn is_transformable(content_type: &str) -> bool {
    Format::for_source(content_type).is_some()
}

/// Query parameters as received.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TransformParams {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fit: Option<Fit>,
    pub format: Option<Format>,
    pub quality: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transform {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fit: Fit,
    pub format: Format,
    pub quality: u8,
    /// The file's focal point for `fit=cover`, taken from the file record
    /// (never from the request).
    pub focal: Option<Focal>,
}

/// A focal point in thousandths of the width and height (0..=1000), so it
/// can be hashed and compared exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Focal {
    pub x: u16,
    pub y: u16,
}

impl Focal {
    /// From fractions of the width and height; `None` outside 0..=1.
    pub fn from_fractions(x: f64, y: f64) -> Option<Focal> {
        let ok = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
        (ok(x) && ok(y)).then(|| Focal {
            x: (x * 1000.0).round() as u16,
            y: (y * 1000.0).round() as u16,
        })
    }
}

/// The part of a `src` image kept by `fit=cover` for an `out` box: the
/// largest rectangle with the box's aspect ratio, centred on the focal point
/// (the image centre without one) and moved back inside the image.
/// Returns `(x, y, width, height)`.
pub fn cover_crop(src: (u32, u32), out: (u32, u32), focal: Option<Focal>) -> (u32, u32, u32, u32) {
    let (sw, sh) = (src.0.max(1) as u64, src.1.max(1) as u64);
    let (ow, oh) = (out.0.max(1) as u64, out.1.max(1) as u64);
    // Widest crop of ratio ow:oh that fits: limited by width or by height.
    let (cw, ch) = if sw * oh <= sh * ow {
        (sw, (sw * oh / ow).max(1))
    } else {
        ((sh * ow / oh).max(1), sh)
    };
    let f = focal.unwrap_or(Focal { x: 500, y: 500 });
    let place = |size: u64, crop: u64, at: u16| -> u64 {
        let centre = size * at as u64 / 1000;
        centre.saturating_sub(crop / 2).min(size - crop)
    };
    (
        place(sw, cw, f.x) as u32,
        place(sh, ch, f.y) as u32,
        cw as u32,
        ch as u32,
    )
}

impl Transform {
    /// Validates parameters against the source type; `None` means "serve the
    /// original" (no parameters given).
    pub fn parse(p: &TransformParams, source_type: &str) -> CoreResult<Option<Transform>> {
        if p.width.is_none() && p.height.is_none() && p.format.is_none() && p.quality.is_none() {
            return Ok(None);
        }
        let source = Format::for_source(source_type).ok_or_else(|| {
            CoreError::InvalidConfig("this file type cannot be transformed".into())
        })?;
        for side in [p.width, p.height].into_iter().flatten() {
            if side == 0 || side > MAX_SIDE {
                return Err(CoreError::InvalidConfig(format!(
                    "width and height must be 1..={MAX_SIDE}"
                )));
            }
        }
        let fit = p.fit.unwrap_or_default();
        if fit == Fit::Cover && (p.width.is_none() || p.height.is_none()) {
            return Err(CoreError::InvalidConfig(
                "fit=cover needs both width and height".into(),
            ));
        }
        let quality = p.quality.unwrap_or(80);
        if !(1..=100).contains(&quality) {
            return Err(CoreError::InvalidConfig("quality must be 1..=100".into()));
        }
        Ok(Some(Transform {
            width: p.width,
            height: p.height,
            fit,
            format: p.format.unwrap_or(source),
            quality,
            focal: None,
        }))
    }

    /// Where the result is cached: one folder per file, a name per variant.
    pub fn cache_key(&self, file_id: i64, file_key: &str) -> String {
        let spec = format!(
            "{file_key}|{:?}|{:?}|{:?}|{:?}|{}{}",
            self.width,
            self.height,
            self.fit,
            self.format,
            self.quality,
            self.focal
                .map(|f| format!("|{}:{}", f.x, f.y))
                .unwrap_or_default()
        );
        let digest = Sha256::digest(spec.as_bytes());
        let hex: String = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
        format!(
            "{}/{hex}.{}",
            variants_dir(file_id),
            self.format.extension()
        )
    }
}

/// Folder holding every cached variant of a file (removed with the file).
pub fn variants_dir(file_id: i64) -> String {
    format!("_majan/variants/{file_id}")
}

type HmacSha256 = Hmac<Sha256>;

fn mac(secret: &[u8], file_id: i64, expires: i64) -> String {
    let mut m = HmacSha256::new_from_slice(secret).expect("HMAC accepts any key length");
    m.update(format!("asset:{file_id}:{expires}").as_bytes());
    m.finalize()
        .into_bytes()
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Signature letting an `<img>` load a private file until `expires` (unix seconds).
pub fn sign(secret: &[u8], file_id: i64, expires: i64) -> String {
    mac(secret, file_id, expires)
}

/// Constant-time check of a signature that has not expired.
pub fn verify(secret: &[u8], file_id: i64, expires: i64, signature: &str, now: i64) -> bool {
    if expires < now || signature.len() != 32 {
        return false;
    }
    let expected = mac(secret, file_id, expires);
    expected
        .bytes()
        .zip(signature.bytes())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(width: Option<u32>, height: Option<u32>, fit: Option<Fit>) -> TransformParams {
        TransformParams {
            width,
            height,
            fit,
            ..Default::default()
        }
    }

    #[test]
    fn focal_points_are_fractions() {
        assert_eq!(
            Focal::from_fractions(0.25, 1.0),
            Some(Focal { x: 250, y: 1000 })
        );
        assert_eq!(Focal::from_fractions(-0.1, 0.5), None);
        assert_eq!(Focal::from_fractions(0.5, 1.01), None);
        assert_eq!(Focal::from_fractions(f64::NAN, 0.5), None);
    }

    #[test]
    fn cover_crop_follows_the_focal_point() {
        // 400x200 into a square: a 200x200 crop.
        assert_eq!(cover_crop((400, 200), (80, 80), None), (100, 0, 200, 200));
        assert_eq!(
            cover_crop((400, 200), (80, 80), Focal::from_fractions(0.0, 0.5)),
            (0, 0, 200, 200)
        );
        assert_eq!(
            cover_crop((400, 200), (80, 80), Focal::from_fractions(1.0, 0.5)),
            (200, 0, 200, 200)
        );
        assert_eq!(
            cover_crop((400, 200), (80, 80), Focal::from_fractions(0.6, 0.5)),
            (140, 0, 200, 200)
        );
        // Tall box from a wide image keeps the full height.
        assert_eq!(
            cover_crop((400, 200), (50, 100), Focal::from_fractions(0.9, 0.1)),
            (300, 0, 100, 200)
        );
        // Wide box from a tall image moves vertically.
        assert_eq!(
            cover_crop((100, 400), (100, 50), Focal::from_fractions(0.5, 0.0)),
            (0, 0, 100, 50)
        );
        assert_eq!(
            cover_crop((100, 400), (100, 50), Focal::from_fractions(0.5, 1.0)),
            (0, 350, 100, 50)
        );
        // Same ratio: the whole image.
        assert_eq!(
            cover_crop((300, 200), (30, 20), Focal::from_fractions(0.0, 0.0)),
            (0, 0, 300, 200)
        );
    }

    #[test]
    fn the_focal_point_changes_the_cache_key() {
        let mut t = Transform::parse(&p(Some(10), Some(10), Some(Fit::Cover)), "image/png")
            .unwrap()
            .unwrap();
        let plain = t.cache_key(1, "a.png");
        t.focal = Focal::from_fractions(0.1, 0.2);
        assert_ne!(plain, t.cache_key(1, "a.png"));
    }

    #[test]
    fn no_parameters_serve_the_original() {
        assert_eq!(
            Transform::parse(&TransformParams::default(), "image/png").unwrap(),
            None
        );
        assert_eq!(
            Transform::parse(&TransformParams::default(), "application/pdf").unwrap(),
            None
        );
    }

    #[test]
    fn limits_and_types_are_enforced() {
        assert!(Transform::parse(&p(Some(0), None, None), "image/png").is_err());
        assert!(Transform::parse(&p(Some(MAX_SIDE + 1), None, None), "image/png").is_err());
        assert!(Transform::parse(&p(Some(200), None, Some(Fit::Cover)), "image/png").is_err());
        assert!(Transform::parse(&p(Some(200), None, None), "image/svg+xml").is_err());
        assert!(Transform::parse(&p(Some(200), None, None), "application/pdf").is_err());
        let q = TransformParams {
            width: Some(10),
            quality: Some(0),
            ..Default::default()
        };
        assert!(Transform::parse(&q, "image/jpeg").is_err());
        let t = Transform::parse(&p(Some(200), Some(100), Some(Fit::Cover)), "image/gif")
            .unwrap()
            .unwrap();
        assert_eq!((t.format, t.quality), (Format::Png, 80));
    }

    #[test]
    fn cache_keys_differ_per_variant_and_file() {
        let a = Transform::parse(&p(Some(200), None, None), "image/jpeg")
            .unwrap()
            .unwrap();
        let b = Transform::parse(&p(Some(201), None, None), "image/jpeg")
            .unwrap()
            .unwrap();
        assert_ne!(a.cache_key(1, "x.jpg"), b.cache_key(1, "x.jpg"));
        assert_ne!(a.cache_key(1, "x.jpg"), a.cache_key(2, "y.jpg"));
        assert!(
            a.cache_key(1, "x.jpg").starts_with("_majan/variants/1/")
                && a.cache_key(1, "x.jpg").ends_with(".jpg")
        );
    }

    #[test]
    fn signatures_expire_and_bind_the_file() {
        let s = sign(b"secret", 7, 1_000);
        assert!(verify(b"secret", 7, 1_000, &s, 999));
        assert!(!verify(b"secret", 7, 1_000, &s, 1_001), "expired");
        assert!(!verify(b"secret", 8, 1_000, &s, 999), "other file");
        assert!(!verify(b"other", 7, 1_000, &s, 999), "other key");
        assert!(!verify(b"secret", 7, 2_000, &s, 999), "other expiry");
        assert!(!verify(b"secret", 7, 1_000, "short", 999));
    }
}
