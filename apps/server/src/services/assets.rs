//! Image variants (`/assets/{id}?width=…`): decoded with limits, resized,
//! encoded, and cached next to the original on the same disk.

use std::io::Cursor;
use std::time::{SystemTime, UNIX_EPOCH};

use majan_core::image::{Fit, Format, Transform};
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use laravel::storage;
use sha2::{Digest, Sha256};

use super::files::FileRow;

/// Originals bigger than this are not transformed.
const MAX_SOURCE_BYTES: u64 = 30 * 1024 * 1024;
/// Decoding limits against decompression bombs.
const MAX_SOURCE_SIDE: u32 = 12_000;
const MAX_DECODE_BYTES: u64 = 512 * 1024 * 1024;

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Key for signing asset URLs, separate from other uses of APP_KEY.
fn signing_key() -> laravel::Result<Vec<u8>> {
    let app_key = std::env::var("APP_KEY").unwrap_or_default();
    if app_key.len() < 16 {
        return Err(laravel::Error::msg("APP_KEY is not set"));
    }
    Ok(Sha256::digest(format!("majan-asset-url:{app_key}").as_bytes()).to_vec())
}

/// Path clients use for a file's image variants (append `width=` etc.).
/// Private files get a signature that lets `<img>` tags load them for a while;
/// the expiry is rounded up to the hour so browsers can cache the URL.
/// Shared-database installs sign public files too: an `<img>` cannot send the
/// `X-Tenant` header, and the signature already proves who may see the file.
pub fn asset_path(file: &FileRow, ttl_seconds: i64) -> laravel::Result<Option<String>> {
    if !majan_core::image::is_transformable(&file.content_type) {
        return Ok(None);
    }
    // Variants of public files are cached for a year: the URL changes with
    // the stored object and the focal point, so old copies are never reused.
    let v = version(file);
    if file.visibility == "public" && !super::tenancy::shared() {
        return Ok(Some(format!("/api/v1/assets/{}?v={v}", file.id)));
    }
    let at = now() + ttl_seconds.max(60);
    let expires = (at + 3599) / 3600 * 3600;
    let sig = majan_core::image::sign(&signing_key()?, file.id, expires);
    Ok(Some(format!(
        "/api/v1/assets/{}?v={v}&expires={expires}&sig={sig}",
        file.id
    )))
}

/// Short tag of what a variant depends on besides its parameters.
pub fn version(file: &FileRow) -> String {
    let focal = file.focal().map(|f| format!("{}:{}", f.x, f.y)).unwrap_or_default();
    let digest = Sha256::digest(format!("{}|{focal}", file.key).as_bytes());
    digest.iter().take(4).map(|b| format!("{b:02x}")).collect()
}

pub fn verify(file_id: i64, expires: i64, sig: &str) -> bool {
    signing_key().is_ok_and(|k| majan_core::image::verify(&k, file_id, expires, sig, now()))
}

/// Cached variants kept per file; past this, variants are made but not stored.
const MAX_VARIANTS_PER_FILE: usize = 50;
/// How long a request waits for a free renderer before a 503.
const RENDER_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Renders running at once (`MAJAN_IMAGE_WORKERS`, default 2).
fn renders() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| {
        let n = std::env::var("MAJAN_IMAGE_WORKERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|n| (1..=64).contains(n))
            .unwrap_or(2);
        tokio::sync::Semaphore::new(n)
    })
}

async fn variant_count(disk: &storage::Disk, file_id: i64) -> usize {
    use futures::StreamExt;
    disk.files(&majan_core::image::variants_dir(file_id))
        .take(MAX_VARIANTS_PER_FILE)
        .count()
        .await
}

/// The variant's bytes, from the cache or freshly made.
pub async fn variant(file: &FileRow, t: &Transform) -> laravel::Result<Vec<u8>> {
    let mut t = *t;
    if t.fit == Fit::Cover {
        t.focal = file.focal();
    }
    let t = &t;
    let disk = storage::disk(&file.disk)?;
    let key = t.cache_key(file.id, &file.key);
    if disk.exists(&key).await.unwrap_or(false)
        && let Ok(bytes) = disk.get(&key).await
    {
        return Ok(bytes.to_vec());
    }
    // Anyone may ask for any size of a public file: bound how many variants
    // one file can leave on disk, and how many renders run at once.
    let cache = variant_count(&disk, file.id).await < MAX_VARIANTS_PER_FILE;
    let _permit = match tokio::time::timeout(RENDER_WAIT, renders().acquire()).await {
        Ok(Ok(permit)) => permit,
        _ => return Err(laravel::abort_with(503, "image service busy; try again")),
    };
    let source = disk
        .get_with_limit(&file.key, MAX_SOURCE_BYTES)
        .await
        .map_err(|_| laravel::abort_with(422, "the original is too large to transform"))?;
    let t = *t;
    let out = tokio::task::spawn_blocking(move || render(&source, &t))
        .await
        .map_err(|e| laravel::Error::msg(e.to_string()))??;
    if !cache {
        tracing::warn!(file = file.id, "variant cap reached; serving without caching");
        return Ok(out);
    }
    // A failed cache write only costs a re-render next time.
    if let Err(e) = disk.put(&key, out.clone()).await {
        tracing::warn!(error = %e, "could not cache image variant");
    }
    Ok(out)
}

/// Decodes (with limits), resizes and encodes. Never enlarges.
pub fn render(source: &[u8], t: &Transform) -> laravel::Result<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(source))
        .with_guessed_format()
        .map_err(|_| laravel::abort_with(422, "unreadable image"))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let img = reader.decode().map_err(|_| laravel::abort_with(422, "unreadable or too large image"))?;
    let img = resize(img, t);
    let mut out = Cursor::new(Vec::new());
    match t.format {
        Format::Jpeg => {
            // JPEG has no alpha channel.
            let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
            let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, t.quality);
            rgb.write_with_encoder(enc).map_err(|e| laravel::Error::msg(e.to_string()))?;
        }
        Format::Png => img.write_to(&mut out, ImageFormat::Png).map_err(|e| laravel::Error::msg(e.to_string()))?,
        // The pure-Rust WebP encoder is lossless.
        Format::Webp => img.write_to(&mut out, ImageFormat::WebP).map_err(|e| laravel::Error::msg(e.to_string()))?,
    }
    Ok(out.into_inner())
}

fn resize(img: DynamicImage, t: &Transform) -> DynamicImage {
    let (w0, h0) = (img.width(), img.height());
    let w = t.width.unwrap_or(w0).min(w0);
    let h = t.height.unwrap_or(h0).min(h0);
    match (t.fit, t.width, t.height) {
        (Fit::Cover, Some(_), Some(_)) => {
            let (x, y, cw, ch) = majan_core::image::cover_crop((w0, h0), (w.max(1), h.max(1)), t.focal);
            img.crop_imm(x, y, cw, ch)
                .resize_exact(w.max(1), h.max(1), FilterType::Lanczos3)
        }
        (_, None, None) => img,
        // `resize` keeps the aspect ratio inside the box.
        (_, Some(_), None) => img.resize(w, u32::MAX, FilterType::Lanczos3),
        (_, None, Some(_)) => img.resize(u32::MAX, h, FilterType::Lanczos3),
        _ => img.resize(w, h, FilterType::Lanczos3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use majan_core::image::TransformParams;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::new_rgba8(w, h);
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn t(width: Option<u32>, height: Option<u32>, fit: Option<Fit>, format: Option<Format>) -> Transform {
        Transform::parse(&TransformParams { width, height, fit, format, quality: None }, "image/png").unwrap().unwrap()
    }

    fn size(bytes: &[u8]) -> (u32, u32) {
        let img = image::load_from_memory(bytes).unwrap();
        (img.width(), img.height())
    }

    #[test]
    fn resizes_keeping_ratio_and_never_enlarges() {
        let src = png(400, 200);
        assert_eq!(size(&render(&src, &t(Some(100), None, None, None)).unwrap()), (100, 50));
        assert_eq!(size(&render(&src, &t(None, Some(50), None, None)).unwrap()), (100, 50));
        assert_eq!(size(&render(&src, &t(Some(1000), None, None, None)).unwrap()), (400, 200));
        assert_eq!(size(&render(&src, &t(Some(80), Some(80), Some(Fit::Cover), None)).unwrap()), (80, 80));
    }

    #[test]
    fn cover_keeps_the_focal_point_in_view() {
        // Left half red, right half blue: a square crop follows the focal point.
        let mut img = image::RgbImage::new(400, 200);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x < 200 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            };
        }
        let mut src = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(img)
            .write_to(&mut src, ImageFormat::Png)
            .unwrap();
        let src = src.into_inner();
        let mut cover = t(Some(20), Some(20), Some(Fit::Cover), None);
        let pixel = |t: &Transform| {
            image::load_from_memory(&render(&src, t).unwrap())
                .unwrap()
                .to_rgb8()
                .get_pixel(10, 10)
                .0
        };
        cover.focal = majan_core::image::Focal::from_fractions(0.1, 0.5);
        assert_eq!(pixel(&cover), [255, 0, 0]);
        cover.focal = majan_core::image::Focal::from_fractions(0.9, 0.5);
        assert_eq!(pixel(&cover), [0, 0, 255]);
    }

    #[test]
    fn converts_formats() {
        let src = png(40, 20);
        let jpg = render(&src, &t(Some(20), None, None, Some(Format::Jpeg))).unwrap();
        assert_eq!(image::guess_format(&jpg).unwrap(), ImageFormat::Jpeg);
        let webp = render(&src, &t(Some(20), None, None, Some(Format::Webp))).unwrap();
        assert_eq!(image::guess_format(&webp).unwrap(), ImageFormat::WebP);
    }

    #[test]
    fn rejects_garbage() {
        assert!(render(b"not an image", &t(Some(10), None, None, None)).is_err());
    }
}
