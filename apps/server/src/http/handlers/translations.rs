//! Translation tools for a collection (panel): how much is untranslated per
//! language, and the translatable text as XLIFF 1.2 or CSV for translators
//! (`majan_core::translation`). Reads go through the caller's read scope;
//! imports are ordinary item updates, one per item, through DataService.
use std::collections::BTreeMap;

use laravel::http::UploadedFile;
use laravel::prelude::*;
use majan_core::query::ReadQuery;
use majan_core::translation;
use serde_json::{Map, Value, json};

use crate::http::handlers::items::admin_principal;
use crate::models::Admin;
use crate::services::data::DataService;
use crate::services::engine::Engine;

const PAGE: u32 = 500;
const MAX_ROWS: u32 = 20_000;
const IMPORT_MAX_BYTES: u64 = 10 * 1024 * 1024;

fn service<'a>(engine: &'a Engine, admin: &Admin, ip: Option<String>) -> DataService<'a> {
    // Every locale of each value: translatable fields come as objects.
    DataService {
        engine,
        principal: admin_principal(admin),
        ip,
        locale: None,
        depth: 0,
    }
}

/// Every readable item, with the fields the caller may read (asking for a
/// field outside the read scope would refuse the whole list).
async fn rows(svc: &DataService<'_>, collection: &str) -> laravel::Result<Vec<Value>> {
    let mut out = Vec::new();
    let mut offset = 0;
    loop {
        let q = ReadQuery {
            sort: vec!["id".into()],
            limit: Some(PAGE),
            offset: Some(offset),
            ..ReadQuery::default()
        };
        let page = svc.list(collection, &q).await?;
        let list = page["data"].as_array().cloned().unwrap_or_default();
        let done = (list.len() as u32) < PAGE;
        out.extend(list);
        offset += PAGE;
        if done || offset >= MAX_ROWS {
            return Ok(out);
        }
    }
}

async fn locales(engine: &Engine) -> laravel::Result<(Vec<String>, String)> {
    let s = crate::services::settings::effective(engine).await?;
    Ok((s.locales, s.default_locale))
}

fn known(locales: &[String], l: &str) -> laravel::Result<()> {
    if locales.iter().any(|x| x == l) {
        Ok(())
    } else {
        Err(laravel::abort_with(
            422,
            format!("`{l}` is not a content language of this project"),
        ))
    }
}

/// `GET /admin/items/{c}/translations`: untranslated values per language.
pub async fn summary(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let svc = service(&engine, &admin, Some(request.ip().to_string()));
    let def = svc.collection(&collection).await?;
    let (locales, default_locale) = locales(&engine).await?;
    let fields: Vec<String> = translation::fields(&def).iter().map(|f| f.name.to_string()).collect();
    let missing: Map<String, Value> = if fields.is_empty() {
        Map::new()
    } else {
        let list = rows(&svc, &collection).await?;
        translation::missing_counts(&def, &list, &locales)
            .into_iter()
            .map(|(l, n)| (l, json!(n)))
            .collect()
    };
    Ok(Json(json!({ "data": {
        "fields": fields,
        "locales": locales,
        "default_locale": default_locale,
        "missing": missing,
    }})))
}

#[laravel::query]
pub struct ExportParams {
    source: Option<String>,
    target: String,
    /// `xliff` (default) or `csv`.
    format: Option<String>,
    /// Only values without a translation (default true).
    missing: Option<bool>,
}

/// `GET /admin/items/{c}/translations/export?target=en[&source=ar&format=csv&missing=false]`.
pub async fn export(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    Query(p): Query<ExportParams>,
    request: Request,
) -> laravel::Result<Response> {
    let svc = service(&engine, &admin, Some(request.ip().to_string()));
    let def = svc.collection(&collection).await?;
    let (locales, default_locale) = locales(&engine).await?;
    let source = p.source.unwrap_or(default_locale);
    known(&locales, &source)?;
    known(&locales, &p.target)?;
    if source == p.target {
        return Err(laravel::abort_with(422, "source and target languages must differ"));
    }
    let list = rows(&svc, &collection).await?;
    let mut units = translation::units(&def, &list, &source, &p.target, p.missing.unwrap_or(true));
    units.truncate(translation::MAX_UNITS);
    let (body, kind, ext) = match p.format.as_deref().unwrap_or("xliff") {
        "xliff" => (
            translation::to_xliff(&collection, &source, &p.target, &units),
            "application/x-xliff+xml",
            "xlf",
        ),
        "csv" => (
            translation::to_csv(&units).map_err(crate::http::error::core)?,
            "text/csv",
            "csv",
        ),
        _ => return Err(laravel::abort_with(422, "format must be xliff or csv")),
    };
    Ok(body
        .into_response()
        .with_header("content-type", format!("{kind}; charset=utf-8"))
        .with_header(
            "content-disposition",
            format!("attachment; filename=\"{collection}.{source}-{}.{ext}\"", p.target),
        )
        .with_header("cache-control", "no-store"))
}

#[laravel::input]
#[validate(anyone)]
pub struct Import {
    #[validate(required)]
    file: UploadedFile,
    /// The language the file's text is in; XLIFF files may name it themselves.
    target: Option<String>,
    /// Check only; write nothing.
    dry_run: Option<bool>,
}

/// `POST /admin/items/{c}/translations/import` (multipart `file`): writes
/// each item's translated fields with one ordinary update; an item that
/// fails is reported and the others still go in, as with the CSV import.
pub async fn import(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    Valid(form): Valid<Import>,
) -> laravel::Result<Json<Value>> {
    if form.file.size() > IMPORT_MAX_BYTES {
        laravel::abort!(413, "the file is larger than 10 MB");
    }
    let name = form.file.client_name().to_ascii_lowercase();
    let bytes = form.file.bytes().await?;
    let text =
        String::from_utf8(bytes.to_vec()).map_err(|_| laravel::abort_with(422, "the file must be UTF-8 text"))?;
    let (units, file_target) = if name.ends_with(".csv") {
        (translation::parse_csv(&text).map_err(crate::http::error::core)?, None)
    } else {
        let p = translation::parse_xliff(&text).map_err(crate::http::error::core)?;
        (p.units, p.target_language)
    };
    let target = match (form.target.filter(|t| !t.is_empty()), file_target) {
        (Some(t), Some(f)) if t != f => {
            return Err(laravel::abort_with(422, format!("the file is in `{f}`, not `{t}`")));
        }
        (Some(t), _) | (None, Some(t)) => t,
        (None, None) => return Err(laravel::abort_with(422, "name the target language")),
    };
    let (locales, _) = locales(&engine).await?;
    known(&locales, &target)?;
    // The body is consumed by `Valid`; the audit log keeps the actor.
    let svc = service(&engine, &admin, None);
    let def = svc.collection(&collection).await?;
    translation::check_units(&def, &units).map_err(crate::http::error::core)?;

    let mut by_item: BTreeMap<i64, Map<String, Value>> = BTreeMap::new();
    for (item, field, text) in &units {
        by_item
            .entry(*item)
            .or_default()
            .insert(field.clone(), json!({ target.as_str(): text }));
    }
    let dry_run = form.dry_run.unwrap_or(false);
    let mut errors = Vec::new();
    let mut updated = 0u32;
    for (id, payload) in &by_item {
        let result = if dry_run {
            def.validate_payload(payload, false)
                .map(|_| ())
                .map_err(|e| e.to_string())
        } else {
            svc.update(&collection, *id, payload)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        match result {
            Ok(()) => updated += 1,
            Err(message) => errors.push(json!({ "id": id, "message": message })),
        }
    }
    Ok(Json(json!({
        "dry_run": dry_run,
        "target": target,
        "units": units.len(),
        "items": by_item.len(),
        "updated": updated,
        "errors": errors,
    })))
}
