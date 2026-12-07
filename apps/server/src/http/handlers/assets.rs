//! `GET /assets/{id}`: images resized on request, for `<img>` tags.
//!
//! Public files need nothing; private files need the signed `expires`/`sig`
//! the file API returns (an `<img>` cannot send a token). Without parameters
//! the request redirects to the original file.
use majan_core::image::{Format, Transform, TransformParams};
use majan_core::settings::TransformPolicy;
use laravel::http::Redirect;
use laravel::prelude::*;

use crate::services::engine::Engine;
use crate::services::{assets, files, settings, tenancy};

#[laravel::query]
pub struct AssetQuery {
    // Numbers arrive as text so a bad value is a 422, not silently ignored.
    width: Option<String>,
    height: Option<String>,
    fit: Option<String>,
    format: Option<String>,
    quality: Option<String>,
    /// A named preset from the settings, instead of the parameters above.
    key: Option<String>,
    /// The file's version tag (`assets::version`); only tagged URLs are cached for long.
    v: Option<String>,
    expires: Option<i64>,
    sig: Option<String>,
}

fn word<T: serde::de::DeserializeOwned>(v: &Option<String>, what: &str) -> laravel::Result<Option<T>> {
    v.as_ref()
        .map(|s| serde_json::from_value(serde_json::Value::String(s.to_lowercase())).map_err(|_| laravel::abort_with(422, format!("invalid {what}"))))
        .transpose()
}

fn number<T: std::str::FromStr>(v: &Option<String>, what: &str) -> laravel::Result<Option<T>> {
    v.as_deref().map(|s| s.trim().parse::<T>().map_err(|_| laravel::abort_with(422, format!("invalid {what}")))).transpose()
}

pub async fn show(engine: Inject<Engine>, Params(id): Params<i64>, Query(q): Query<AssetQuery>) -> laravel::Result<Response> {
    let signed = matches!((q.expires, q.sig.as_deref()), (Some(e), Some(s)) if assets::verify(id, e, s));
    let row = if signed {
        // The signature was issued to someone allowed to see the file.
        tenancy::with_scope(Some(tenancy::Scope::Platform), files::find(&engine, id)).await?
    } else {
        tenancy::for_app(None)?;
        files::find(&engine, id).await?.filter(|f| f.visibility == "public")
    };
    // Private files without a valid signature look missing.
    let row = row.or_abort(404)?;
    let (policy, presets) = settings::images(&engine).await?;
    let free = [&q.width, &q.height, &q.fit, &q.format, &q.quality].iter().any(|v| v.is_some());
    let (params, preset) = match &q.key {
        Some(_) if free => laravel::abort!(422, "use either a preset key or transformation parameters"),
        Some(key) => {
            let p = presets.iter().find(|p| &p.key == key).ok_or_else(|| laravel::abort_with(422, "unknown preset"))?;
            (p.params(), true)
        }
        None => (
            TransformParams {
                width: number(&q.width, "width")?,
                height: number(&q.height, "height")?,
                fit: word(&q.fit, "fit")?,
                format: word(&q.format, "format")?,
                quality: number(&q.quality, "quality")?,
            },
            false,
        ),
    };
    let Some(t) = Transform::parse(&params, &row.content_type).map_err(crate::http::error::core)? else {
        return Ok(Redirect::to(files::url(&row).await?).into_response());
    };
    let source = Format::for_source(&row.content_type).or_abort(422)?;
    // Presets run unless transformations are off; the panel's thumbnails always run.
    let allowed = (preset && policy != TransformPolicy::None) || majan_core::settings::transform_allowed(policy, &t, source);
    if !allowed {
        laravel::abort!(403, "this transformation is not allowed; use a preset");
    }
    let bytes = assets::variant(&row, &t).await?;
    // A replace or focal change gives a new tag; untagged URLs must not keep the old image.
    let tagged = q.v.as_deref() == Some(assets::version(&row).as_str());
    let cache = match (row.visibility == "public", tagged) {
        (true, true) => "public, max-age=31536000, immutable",
        (true, false) => "public, max-age=300",
        (false, _) => "private, max-age=3600",
    };
    Ok((
        [
            ("content-type", t.format.content_type().to_owned()),
            ("cache-control", cache.to_owned()),
            ("x-content-type-options", "nosniff".to_owned()),
            ("content-security-policy", "default-src 'none'".to_owned()),
        ],
        bytes,
    )
        .into_response())
}
