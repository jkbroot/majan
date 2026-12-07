//! App panels.
//!
//! - `/admin/panels[/{key}]`: the builder. Platform super admins only, audited.
//! - `/panel/*`: the panel itself, for signed-in app users. Items are read and
//!   written through the ordinary `/items/*` API; these routes add the panel
//!   definition, the data of stored widgets and the file library.
use std::collections::BTreeSet;

use laravel::http::UploadedFile;
use laravel::prelude::*;
use majan_core::dashboard::WidgetQuery;
use majan_core::panel::{self, Panel, WidgetKind};
use majan_core::permission::Action;
use majan_core::ports::{AuditEntry, AuditLog, SchemaRepository};
use majan_core::query::ReadQuery;
use majan_core::schema::{FILES, Relation};
use serde_json::{Value, json};

use crate::http::error;
use crate::http::handlers::access::require_platform;
use crate::models::{Admin, User};
use crate::services::engine::Engine;
use crate::services::files;
use crate::services::panels::{self, Viewer};

async fn audit(engine: &Engine, admin: &Admin, request: &Request, action: &str, key: &str) {
    let entry = AuditEntry {
        actor: format!("admin:{}", admin.id),
        action: action.into(),
        collection: "majan_panels".into(),
        item: None,
        ip: Some(request.ip().to_string()),
        payload: Some(json!({ "key": key })),
    };
    if let Err(e) = engine.record(entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}

fn summary(s: &panels::Stored) -> Value {
    json!({
        "key": s.key,
        "title": s.panel.title,
        "roles": s.panel.roles,
        "resources": s.panel.resources.len(),
        "dashboards": s.panel.dashboards.len(),
        "version": s.version,
    })
}

/// `GET /admin/panels`
pub async fn index(Authenticated(admin): Authenticated<Admin>, engine: Inject<Engine>) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let list: Vec<Value> = panels::list(&engine).await?.iter().map(summary).collect();
    Ok(Json(json!({ "data": list })))
}

/// `GET /admin/panels/{key}`: the stored panel, fitted to the current data model.
pub async fn show(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    let mut stored = panels::find(&engine, &key).await?.or_abort(404)?;
    let catalog = panels::with_files(engine.list().await.map_err(error::port)?);
    panel::reconcile(&mut stored.panel, &catalog);
    Ok(Json(
        json!({ "data": { "key": key, "version": stored.version, "panel": stored.panel } }),
    ))
}

/// `PUT /admin/panels/{key}` with `{ "panel": {...}, "version": n }`. Without
/// `version` the panel is created or replaced; with it, the save fails (409)
/// when someone else saved in between.
pub async fn save(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    require_platform(&admin)?;
    panel::check_key(&key).map_err(error::core)?;
    let raw: Value = request.json()?;
    let expected = raw.get("version").and_then(Value::as_i64);
    let p: Panel = serde_json::from_value(raw.get("panel").cloned().unwrap_or(Value::Null))
        .map_err(|e| laravel::abort_with(422, e.to_string()))?;
    let catalog = panels::with_files(engine.list().await.map_err(error::port)?);
    let roles: BTreeSet<String> = crate::services::access::load_roles(&engine, "app")
        .await?
        .into_keys()
        .collect();
    panel::check(&p, &catalog, Some(&roles)).map_err(error::core)?;
    let version = panels::save(&engine, &key, &p, expected, admin.id).await?;
    audit(&engine, &admin, &request, "update", &key).await;
    Ok(Json(json!({ "data": { "key": key, "version": version, "panel": p } })))
}

/// `DELETE /admin/panels/{key}`
pub async fn destroy(
    Authenticated(admin): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<StatusCode> {
    require_platform(&admin)?;
    if !panels::delete(&engine, &key).await? {
        laravel::abort!(404);
    }
    audit(&engine, &admin, &request, "delete", &key).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---- the panel, for app users ----------------------------------------------

#[laravel::query]
pub struct LocaleParam {
    locale: Option<String>,
}

async fn viewer<'a>(
    engine: &'a Engine,
    user: &User,
    request: &Request,
    locale: Option<String>,
) -> laravel::Result<Viewer<'a>> {
    let locale = locale.or_else(|| request.header("content-language").map(str::to_owned));
    Viewer::load(engine, user, Some(&request.ip().to_string()), locale).await
}

/// `GET /panel`: the panels the user may enter.
pub async fn mine(
    Authenticated(user): Authenticated<User>,
    engine: Inject<Engine>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let v = viewer(&engine, &user, &request, None).await?;
    let list: Vec<Value> = panels::list(&engine)
        .await?
        .into_iter()
        .filter(|s| v.may_enter(&s.panel))
        .map(|s| json!({ "key": s.key, "title": s.panel.title, "color": s.panel.color }))
        .collect();
    Ok(Json(json!({ "data": list })))
}

/// `GET /panel/{key}`: the panel as this user sees it.
pub async fn open(
    Authenticated(user): Authenticated<User>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let v = viewer(&engine, &user, &request, None).await?;
    let p = v.open(&key).await?;
    let files = v
        .grants
        .get(FILES)
        .map(|g| json!({ "read": g.read.is_some(), "upload": g.create.is_some() }));
    Ok(Json(json!({ "data": { "key": key, "panel": p, "files": files } })))
}

/// `GET /panel/{key}/collections`: the definitions the panel needs, cut to
/// the fields the user may read (same shape as `/admin/collections`).
pub async fn collections(
    Authenticated(user): Authenticated<User>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let v = viewer(&engine, &user, &request, None).await?;
    let p = v.open(&key).await?;
    let mut list = panel::visible_collections(&p, &v.catalog, &v.grants);
    let mut out = Vec::with_capacity(list.len());
    for c in list.iter_mut() {
        c.fields.sort_by_key(|f| f.meta.sort);
        let mut value = serde_json::to_value(&*c).map_err(|e| laravel::Error::msg(e.to_string()))?;
        // Policies with a field list may leave out `id` and the timestamps.
        let system = v
            .grants
            .get(c.name.as_str())
            .map(|g| g.readable_system())
            .unwrap_or_default();
        value["readable_system"] = json!(system);
        out.push(value);
    }
    Ok(Json(json!({ "data": out })))
}

/// `GET /panel/{key}/interfaces`: the field interface catalog.
pub async fn interfaces(
    Authenticated(user): Authenticated<User>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    viewer(&engine, &user, &request, None).await?.open(&key).await?;
    Ok(Json(json!({ "data": majan_core::interfaces::catalog_json() })))
}

/// The `fields=` of a widget list: relations expand only into collections
/// the viewer may read.
fn list_fields(v: &Viewer<'_>, collection: &str, names: &[&str]) -> Vec<String> {
    let c = v.catalog.get(collection);
    let reads_id = v.grants.get(collection).is_some_and(|g| g.reads("id"));
    let mut out: Vec<String> = if reads_id { vec!["id".to_owned()] } else { Vec::new() };
    for n in names {
        let rel = c.and_then(|c| c.find_field(n)).and_then(|f| f.relation.as_ref());
        let field = match rel {
            Some(Relation::M2o { collection: target, .. })
                if v.grants.get(target.as_str()).is_some_and(|g| g.read.is_some()) =>
            {
                format!("{n}.*")
            }
            _ => (*n).to_owned(),
        };
        if !out.contains(&field) {
            out.push(field);
        }
    }
    out
}

/// `GET /panel/{key}/widgets/{dashboard}/{widget}`: runs a stored widget with
/// the user's own policies. The query always comes from the stored panel.
pub async fn widget(
    Authenticated(user): Authenticated<User>,
    engine: Inject<Engine>,
    Params((key, dashboard, id)): Params<(String, String, String)>,
    Query(params): Query<LocaleParam>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let v = viewer(&engine, &user, &request, params.locale).await?;
    let p = v.open(&key).await?;
    let d = p.dashboards.iter().find(|d| d.key == dashboard).or_abort(404)?;
    let w = d.widgets.iter().find(|w| w.id == id).or_abort(404)?;
    let collection_of = |resource: &str| {
        p.resources
            .iter()
            .find(|r| r.key == resource)
            .map(|r| r.collection.clone())
    };
    let out = match &w.kind {
        WidgetKind::Stat { query, trend, .. } => {
            let rows = v.data.aggregate(query).await?;
            let value = rows.get(0).and_then(|r| r.get("value")).cloned().unwrap_or(Value::Null);
            let trend = match trend {
                Some(t) => {
                    let q = WidgetQuery {
                        time_bucket: Some(*t),
                        limit: Some(500),
                        ..query.clone()
                    };
                    let all = v.data.aggregate(&q).await?;
                    let points = all.as_array().cloned().unwrap_or_default();
                    // The latest points (the list is oldest first).
                    let skip = points.len().saturating_sub(30);
                    Value::Array(points.into_iter().skip(skip).collect())
                }
                None => Value::Null,
            };
            json!({ "value": value, "trend": trend })
        }
        WidgetKind::Chart { query, .. } => json!({ "points": v.data.aggregate(query).await? }),
        WidgetKind::Table {
            resource,
            columns,
            sort,
            filter,
            limit,
        } => {
            let collection = collection_of(resource).or_abort(404)?;
            let names: Vec<&str> = columns.iter().map(String::as_str).collect();
            let q = ReadQuery {
                fields: Some(list_fields(&v, &collection, &names)),
                filter: filter.clone(),
                sort: sort.iter().cloned().collect(),
                limit: Some(*limit),
                ..Default::default()
            };
            json!({ "rows": v.data.rows(&collection, &q).await? })
        }
        WidgetKind::List {
            resource,
            title,
            subtitle,
            sort,
            filter,
            limit,
        } => {
            let collection = collection_of(resource).or_abort(404)?;
            let mut names = vec![title.as_str()];
            names.extend(subtitle.as_deref());
            let q = ReadQuery {
                fields: Some(list_fields(&v, &collection, &names)),
                filter: filter.clone(),
                sort: sort.iter().cloned().collect(),
                limit: Some(*limit),
                ..Default::default()
            };
            json!({ "rows": v.data.rows(&collection, &q).await? })
        }
        WidgetKind::Markdown { .. } | WidgetKind::Links { .. } => Value::Null,
    };
    Ok(Json(json!({ "data": out })))
}

#[laravel::query]
pub struct FileParams {
    search: Option<String>,
    kind: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

/// `GET /panel/{key}/files`: the files the user's policies let them read
/// (row filters included), newest first, with URLs.
pub async fn files_index(
    Authenticated(user): Authenticated<User>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    Query(p): Query<FileParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let v = viewer(&engine, &user, &request, None).await?;
    v.open(&key).await?;
    let mut conditions = Vec::new();
    if let Some(s) = p.search.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        conditions.push(json!({ "original_name": { "_contains": s } }));
    }
    if let Some(k) = p
        .kind
        .as_deref()
        .filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase()))
    {
        conditions.push(json!({ "content_type": { "_starts_with": format!("{k}/") } }));
    }
    let q = ReadQuery {
        fields: Some(vec!["id".into()]),
        filter: (!conditions.is_empty()).then(|| json!({ "_and": conditions })),
        sort: vec!["-id".into()],
        limit: Some(p.limit.unwrap_or(48).clamp(1, 200)),
        offset: p.offset,
        ..Default::default()
    };
    let page = v.data.list(FILES, &q).await?;
    let mut data = Vec::new();
    for id in page["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["id"].as_i64())
    {
        if let Some(row) = files::find(&engine, id).await? {
            data.push(files::with_url(row).await?);
        }
    }
    Ok(Json(json!({ "data": data, "meta": page["meta"] })))
}

#[laravel::input]
#[validate(anyone)]
pub struct Upload {
    #[validate(required)]
    file: UploadedFile,
    folder: Option<String>,
}

/// `POST /panel/{key}/files`: an upload, when the user's policies allow
/// creating files.
pub async fn files_store(
    Authenticated(user): Authenticated<User>,
    engine: Inject<Engine>,
    Params(key): Params<String>,
    form: laravel::validation::ValidRequest<Upload>,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    // The client address keeps policies bound to addresses working for uploads.
    let ip = form.request().ip().to_string();
    let v = Viewer::load(&engine, &user, Some(&ip), None).await?;
    v.open(&key).await?;
    if !v.data.allows(FILES, Action::Create).await? {
        laravel::abort!(403);
    }
    let folder = form.folder.clone().unwrap_or_default();
    let row = files::upload(&engine, &form.file, &folder, &format!("user:{}", user.id)).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": files::with_url(row).await? })),
    ))
}
