//! CSV export and import for a collection (panel). Rows go through the same
//! DataService as the REST API: validation, permissions, presets and audit.
use majan_core::csvio::{self, RowError};
use majan_core::query::ReadQuery;
use laravel::http::UploadedFile;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::http::handlers::items::admin_principal;
use crate::models::Admin;
use crate::services::data::DataService;
use crate::services::engine::Engine;

const EXPORT_PAGE: u32 = 500;
const EXPORT_MAX_ROWS: u32 = 50_000;
const IMPORT_MAX_BYTES: u64 = 10 * 1024 * 1024;

#[laravel::query]
pub struct ExportParams {
    locale: Option<String>,
    search: Option<String>,
    filter: Option<String>,
}

pub async fn export(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    Query(p): Query<ExportParams>,
    request: Request,
) -> laravel::Result<Response> {
    let locale = p.locale.filter(|l| !l.is_empty() && l != "*");
    let svc = DataService { engine: &engine, principal: admin_principal(&admin), ip: Some(request.ip().to_string()), locale: locale.clone(), depth: 0 };
    let def = svc.collection(&collection).await?;
    let locales = crate::services::settings::effective(&engine).await?.locales;
    let filter = match p.filter.filter(|f| !f.is_empty()) {
        Some(f) => Some(serde_json::from_str(&f).map_err(|_| laravel::abort_with(422, "filter must be JSON"))?),
        None => None,
    };

    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let q = ReadQuery {
            fields: Some(csvio::export_fields(&def)),
            filter: filter.clone(),
            sort: vec!["id".into()],
            limit: Some(EXPORT_PAGE),
            offset: Some(offset),
            search: p.search.clone(),
        };
        let page = svc.list(&collection, &q).await?;
        let rows = page["data"].as_array().cloned().unwrap_or_default();
        let done = (rows.len() as u32) < EXPORT_PAGE;
        items.extend(rows);
        offset += EXPORT_PAGE;
        if done || offset >= EXPORT_MAX_ROWS {
            break;
        }
    }

    let headers = csvio::export_headers(&def, &locales, locale.as_deref());
    let csv = csvio::export_csv(&headers, &items).map_err(crate::http::error::core)?;
    Ok(csv
        .into_response()
        .with_header("content-type", "text/csv; charset=utf-8")
        .with_header("content-disposition", format!("attachment; filename=\"{collection}.csv\""))
        .with_header("cache-control", "no-store"))
}

#[laravel::input]
#[validate(anyone)]
pub struct Import {
    #[validate(required)]
    file: UploadedFile,
    /// Validate only; write nothing.
    dry_run: Option<bool>,
    /// Locale for bare translatable columns (defaults to the project's default locale).
    locale: Option<String>,
}

pub async fn import(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    Valid(form): Valid<Import>,
) -> laravel::Result<Json<Value>> {
    if form.file.size() > IMPORT_MAX_BYTES {
        laravel::abort!(413, "the CSV file is larger than 10 MB");
    }
    let bytes = form.file.bytes().await?;
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| laravel::abort_with(422, "the file must be UTF-8 encoded CSV"))?;
    let p = crate::services::settings::effective(&engine).await?;
    let import_locale = form.locale.filter(|l| p.locales.contains(l)).unwrap_or_else(|| p.default_locale.clone());
    let svc = DataService {
        engine: &engine,
        principal: admin_principal(&admin),
        // The request body is consumed by `Valid`; the audit log keeps the actor.
        ip: None,
        locale: Some(import_locale.clone()),
        depth: 0,
    };
    let def = svc.collection(&collection).await?;
    let (rows, mut errors) = csvio::parse_import(&def, &text, &p.locales, &import_locale).map_err(crate::http::error::core)?;

    let dry_run = form.dry_run.unwrap_or(false);
    let (mut created, mut updated) = (0u32, 0u32);
    if dry_run {
        // Same field rules the write would apply (types, required, min/max, pattern, choices).
        for row in rows.iter() {
            if let Err(e) = def.validate_payload(&row.payload, row.id.is_none()) {
                errors.push(RowError { line: row.line, message: e.to_string() });
            }
        }
    } else {
        for row in rows.iter() {
            let payload: Map<String, Value> = row.payload.clone();
            let result = match row.id {
                Some(id) => svc.update(&collection, id, &payload).await.map(|_| updated += 1),
                None => svc.create(&collection, &payload).await.map(|_| created += 1),
            };
            if let Err(e) = result {
                errors.push(RowError { line: row.line, message: e.to_string() });
            }
        }
    }
    errors.sort_by_key(|e| e.line);
    Ok(Json(json!({
        "dry_run": dry_run,
        "rows": rows.len(),
        "created": created,
        "updated": updated,
        "errors": errors,
    })))
}
