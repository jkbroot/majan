//! REST CRUD for dynamic collections: `/api/v1/items/{collection}[/{id}]`.
//! The same handlers serve panel admins and app users; the principal decides the rules.
use majan_core::permission::Principal;
use majan_core::query::ReadQuery;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::models::{Admin, User};
use crate::services::data::DataService;
use crate::services::engine::Engine;

pub fn admin_principal(a: &Admin) -> Principal {
    Principal::Admin { id: a.id, role: a.role.clone(), super_admin: a.super_admin }
}

pub fn user_principal(u: &User) -> Principal {
    Principal::AppUser { id: u.id, role: u.role.clone() }
}

/// Query string shape: `?fields=a,b&sort=-price&limit=10&offset=0&search=x&filter={json}`.
#[laravel::query]
pub struct ListParams {
    fields: Option<String>,
    sort: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    search: Option<String>,
    filter: Option<String>,
    /// `ar`, `en`, … or `*` for every translation.
    locale: Option<String>,
}

impl ListParams {
    fn into_query(self) -> laravel::Result<(ReadQuery, Option<String>)> {
        let split = |s: Option<String>| -> Vec<String> {
            s.map(|v| v.split(',').map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect())
                .unwrap_or_default()
        };
        let filter = match self.filter {
            Some(f) if f.len() > 8192 => laravel::abort!(413, "filter too large"),
            Some(f) => Some(serde_json::from_str(&f).map_err(|_| laravel::abort_with(422, "filter must be JSON"))?),
            None => None,
        };
        let query = ReadQuery {
            fields: self.fields.map(|f| split(Some(f))),
            filter,
            sort: split(self.sort),
            limit: self.limit,
            offset: self.offset,
            search: self.search,
        };
        Ok((query, self.locale))
    }
}

/// Locale from `?locale=` or, for writes, the `Content-Language` header.
fn locale_of(request: &Request, explicit: Option<String>) -> Option<String> {
    explicit.or_else(|| request.header("content-language").map(str::to_owned))
}

fn service<'a>(engine: &'a Engine, principal: Principal, request: &Request, locale: Option<String>) -> DataService<'a> {
    DataService { engine, principal, ip: Some(request.ip().to_string()), locale, depth: 0 }
}

macro_rules! crud_handlers {
    ($guard:ty, $principal:ident, $index:ident, $show:ident, $store:ident, $update:ident, $destroy:ident) => {
        pub async fn $index(
            Authenticated(who): Authenticated<$guard>,
            engine: Inject<Engine>,
            Params(collection): Params<String>,
            Query(params): Query<ListParams>,
            request: Request,
        ) -> laravel::Result<Json<Value>> {
            let (q, locale) = params.into_query()?;
            let locale = locale_of(&request, locale);
            Ok(Json(service(&engine, $principal(&who), &request, locale).list(&collection, &q).await?))
        }

        pub async fn $show(
            Authenticated(who): Authenticated<$guard>,
            engine: Inject<Engine>,
            Params((collection, id)): Params<(String, i64)>,
            Query(params): Query<ListParams>,
            request: Request,
        ) -> laravel::Result<Json<Value>> {
            let (q, locale) = params.into_query()?;
            let locale = locale_of(&request, locale);
            Ok(Json(service(&engine, $principal(&who), &request, locale).get(&collection, id, &q).await?))
        }

        pub async fn $store(
            Authenticated(who): Authenticated<$guard>,
            engine: Inject<Engine>,
            Params(collection): Params<String>,
            request: Request,
        ) -> laravel::Result<(StatusCode, Json<Value>)> {
            let out = store(
                &service(&engine, $principal(&who), &request, locale_of(&request, None)),
                &collection,
                &request,
            )
            .await?;
            Ok((StatusCode::CREATED, Json(out)))
        }

        pub async fn $update(
            Authenticated(who): Authenticated<$guard>,
            engine: Inject<Engine>,
            Params((collection, id)): Params<(String, i64)>,
            request: Request,
        ) -> laravel::Result<Json<Value>> {
            let payload: Map<String, Value> = request.json()?;
            Ok(Json(service(&engine, $principal(&who), &request, locale_of(&request, None)).update(&collection, id, &payload).await?))
        }

        pub async fn $destroy(
            Authenticated(who): Authenticated<$guard>,
            engine: Inject<Engine>,
            Params((collection, id)): Params<(String, i64)>,
            request: Request,
        ) -> laravel::Result<StatusCode> {
            service(&engine, $principal(&who), &request, None).delete(&collection, id).await?;
            Ok(StatusCode::NO_CONTENT)
        }
    };
}

crud_handlers!(Admin, admin_principal, admin_index, admin_show, admin_store, admin_update, admin_destroy);

/// `?limit=&offset=` for an item's revisions.
#[laravel::query]
pub struct RevisionParams {
    limit: Option<u32>,
    offset: Option<u32>,
}

/// An item's revisions, newest first (panel only).
pub async fn admin_revisions(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    Query(params): Query<RevisionParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let svc = service(&engine, admin_principal(&who), &request, None);
    Ok(Json(svc.revisions(&collection, id, params.limit, params.offset).await?))
}

pub async fn admin_revision(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id, rev)): Params<(String, i64, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    Ok(Json(
        service(&engine, admin_principal(&who), &request, None)
            .revision(&collection, id, rev)
            .await?,
    ))
}

/// Writes a revision's values back as an update of the item.
pub async fn admin_revert(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id, rev)): Params<(String, i64, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    Ok(Json(
        service(&engine, admin_principal(&who), &request, None)
            .revert(&collection, id, rev)
            .await?,
    ))
}
/// Deleted items of a collection, newest first (panel only).
pub async fn admin_deleted(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    Query(params): Query<RevisionParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let svc = service(&engine, admin_principal(&who), &request, None);
    Ok(Json(svc.deleted_items(&collection, params.limit, params.offset).await?))
}

/// Brings back the item a delete revision removed.
pub async fn admin_restore(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, rev)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    Ok(Json(
        service(&engine, admin_principal(&who), &request, None)
            .restore_deleted(&collection, rev)
            .await?,
    ))
}

/// The signed-in app user, or the anonymous `public` role. Deny-by-default
/// means anonymous callers see nothing until a policy on `public` allows it.
pub async fn app_principal(request: &Request) -> laravel::Result<Principal> {
    use laravel::auth::RequestGuard;
    if request.bearer_token().is_none() {
        return Ok(Principal::Public);
    }
    match crate::http::guards::AppTokens.user(request).await? {
        Some(u) => Ok(user_principal(&u)),
        None => laravel::abort!(401, "invalid or expired token"),
    }
}

pub async fn app_index(
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    Query(params): Query<ListParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let principal = app_principal(&request).await?;
    let (q, locale) = params.into_query()?;
    let locale = locale_of(&request, locale);
    Ok(Json(service(&engine, principal, &request, locale).list(&collection, &q).await?))
}

pub async fn app_show(
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    Query(params): Query<ListParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let principal = app_principal(&request).await?;
    let (q, locale) = params.into_query()?;
    let locale = locale_of(&request, locale);
    Ok(Json(service(&engine, principal, &request, locale).get(&collection, id, &q).await?))
}

pub async fn app_store(engine: Inject<Engine>, Params(collection): Params<String>, request: Request) -> laravel::Result<(StatusCode, Json<Value>)> {
    let principal = app_principal(&request).await?;
    let out = store(
        &service(&engine, principal, &request, locale_of(&request, None)),
        &collection,
        &request,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(out)))
}

pub async fn app_update(engine: Inject<Engine>, Params((collection, id)): Params<(String, i64)>, request: Request) -> laravel::Result<Json<Value>> {
    let principal = app_principal(&request).await?;
    let payload: Map<String, Value> = request.json()?;
    Ok(Json(service(&engine, principal, &request, locale_of(&request, None)).update(&collection, id, &payload).await?))
}

pub async fn app_destroy(engine: Inject<Engine>, Params((collection, id)): Params<(String, i64)>, request: Request) -> laravel::Result<StatusCode> {
    let principal = app_principal(&request).await?;
    service(&engine, principal, &request, None).delete(&collection, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- content versions (panel) ---------------------------------------------------

fn body_of(request: &Request) -> laravel::Result<Map<String, Value>> {
    let raw: Value = request.json()?;
    match raw {
        Value::Object(m) => Ok(m),
        _ => laravel::abort!(422, "send a JSON object"),
    }
}

fn only_keys(body: &Map<String, Value>, allowed: &[&str]) -> laravel::Result<()> {
    if let Some(k) = body.keys().find(|k| !allowed.contains(&k.as_str())) {
        laravel::abort!(422, "unknown key `{k}`");
    }
    Ok(())
}

pub async fn admin_versions(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    Ok(Json(service(&engine, admin_principal(&who), &request, None).versions(&collection, id).await?))
}

/// One version and the item as it reads with the version (`?fields=&locale=`).
pub async fn admin_version(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id, key)): Params<(String, i64, String)>,
    Query(params): Query<ListParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let (q, locale) = params.into_query()?;
    let locale = locale_of(&request, locale);
    Ok(Json(service(&engine, admin_principal(&who), &request, locale).version(&collection, id, &key, &q).await?))
}

/// `POST …/versions` with `{key, name}`.
pub async fn admin_version_store(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    let body = body_of(&request)?;
    only_keys(&body, &["key", "name"])?;
    let key = body.get("key").and_then(Value::as_str).unwrap_or_default();
    let name = body.get("name").and_then(Value::as_str).unwrap_or(key);
    let out = service(&engine, admin_principal(&who), &request, None).create_version(&collection, id, key, name).await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// `PATCH …/versions/{key}` with any of `{delta, name, publish_at}`;
/// `publish_at: null` unschedules.
pub async fn admin_version_update(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id, key)): Params<(String, i64, String)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body = body_of(&request)?;
    only_keys(&body, &["delta", "name", "publish_at"])?;
    let delta = match body.get("delta") {
        None => None,
        Some(Value::Object(m)) => Some(m),
        Some(_) => laravel::abort!(422, "`delta` must be an object of fields"),
    };
    let name = match body.get("name") {
        None => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => laravel::abort!(422, "`name` must be text"),
    };
    let publish_at = match body.get("publish_at") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.as_str())),
        Some(_) => laravel::abort!(422, "`publish_at` must be a date and time or null"),
    };
    let svc = service(&engine, admin_principal(&who), &request, locale_of(&request, None));
    Ok(Json(svc.save_version(&collection, id, &key, delta, name, publish_at).await?))
}

pub async fn admin_version_promote(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id, key)): Params<(String, i64, String)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    Ok(Json(service(&engine, admin_principal(&who), &request, None).promote_version(&collection, id, &key).await?))
}

pub async fn admin_version_destroy(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id, key)): Params<(String, i64, String)>,
    request: Request,
) -> laravel::Result<StatusCode> {
    service(&engine, admin_principal(&who), &request, None).delete_version(&collection, id, &key).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- comments and presence (panel admins) ------------------------------------

/// `GET /admin/items/{collection}/{id}/comments`
pub async fn admin_comments(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    Ok(Json(service(&engine, admin_principal(&who), &request, None).comments(&collection, id).await?))
}

fn mention_ids(body: &Map<String, Value>) -> laravel::Result<Vec<i64>> {
    match body.get("mentions") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() <= 50 => a
            .iter()
            .map(|v| v.as_i64().ok_or_else(|| laravel::abort_with(422, "mentions are admin ids")))
            .collect(),
        Some(_) => laravel::abort!(422, "mentions are admin ids"),
    }
}

/// `POST /admin/items/{collection}/{id}/comments` with `{body, mentions?}`
pub async fn admin_comment_store(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    let body = body_of(&request)?;
    only_keys(&body, &["body", "mentions"])?;
    let text = body.get("body").and_then(Value::as_str).unwrap_or_default();
    let mentions = mention_ids(&body)?;
    let out = service(&engine, admin_principal(&who), &request, None).add_comment(&collection, id, text, &mentions).await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// `PATCH /admin/items/{collection}/{id}/comments/{comment}` with `{body}`
pub async fn admin_comment_update(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id, comment)): Params<(String, i64, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body = body_of(&request)?;
    only_keys(&body, &["body"])?;
    let text = body.get("body").and_then(Value::as_str).unwrap_or_default();
    Ok(Json(service(&engine, admin_principal(&who), &request, None).edit_comment(&collection, id, comment, text).await?))
}

/// `DELETE /admin/items/{collection}/{id}/comments/{comment}`
pub async fn admin_comment_destroy(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id, comment)): Params<(String, i64, i64)>,
    request: Request,
) -> laravel::Result<StatusCode> {
    service(&engine, admin_principal(&who), &request, None).delete_comment(&collection, id, comment).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[laravel::query]
pub struct MentionParams {
    q: Option<String>,
}

/// `GET /admin/items/{collection}/{id}/mentionable?q=`
pub async fn admin_mentionable(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    Query(params): Query<MentionParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let q = params.q.unwrap_or_default();
    Ok(Json(service(&engine, admin_principal(&who), &request, None).mentionable(&collection, id, &q).await?))
}

/// `POST /admin/items/{collection}/{id}/presence` with `{field?}`: a heartbeat.
pub async fn admin_presence(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body = if request.content().is_some_and(|b| !b.is_empty()) { body_of(&request)? } else { Map::new() };
    only_keys(&body, &["field"])?;
    let field = match body.get("field") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => laravel::abort!(422, "field must be a field name"),
    };
    Ok(Json(service(&engine, admin_principal(&who), &request, None).presence(&collection, id, field, false).await?))
}

/// `DELETE /admin/items/{collection}/{id}/presence`: the admin left the item.
pub async fn admin_presence_leave(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<StatusCode> {
    service(&engine, admin_principal(&who), &request, None).presence(&collection, id, None, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /admin/items/{collection}/{id}/preview` with `{version?, locale?}`:
/// a fresh preview token and the rendered preview URL.
pub async fn admin_preview(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let body = body_of(&request)?;
    only_keys(&body, &["version", "locale"])?;
    let text = |k: &str| match body.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 64 => Ok(Some(s.clone())),
        Some(_) => Err(laravel::abort_with(422, format!("`{k}` must be short text"))),
    };
    let version = text("version")?;
    let locale = text("locale")?;
    let ip = Some(request.ip().to_string());
    let out = crate::services::preview::issue(&engine, &who, ip, &collection, id, version.as_deref(), locale).await?;
    Ok(Json(out))
}

/// `GET /preview` with the token in `X-Majan-Preview`: the previewed item
/// (or draft), read as the admin who opened the preview.
pub async fn preview_show(
    engine: Inject<Engine>,
    Query(params): Query<ListParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let token = request.header("x-majan-preview").unwrap_or_default().to_owned();
    let (q, locale) = params.into_query()?;
    let locale = locale_of(&request, locale);
    let ip = request.ip().to_string();
    match crate::services::preview::read(&engine, &token, &ip, &q, locale).await? {
        Some(out) => Ok(Json(out)),
        None => Err(laravel::abort_with(401, "this preview link is invalid or has expired")),
    }
}

// ---- share links ------------------------------------------------------------------

/// `POST /admin/items/{c}/{id}/shares`: a public link to one item. The token
/// is returned once.
pub async fn admin_share_store(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    let body = body_of(&request)?;
    let new = crate::services::shares::NewShare::parse(&body)?;
    let ip = Some(request.ip().to_string());
    let out = crate::services::shares::create(&engine, &who, ip, &collection, id, new).await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// `GET /admin/items/{c}/{id}/shares`
pub async fn admin_shares(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let ip = Some(request.ip().to_string());
    Ok(Json(
        crate::services::shares::list(&engine, &who, ip, &collection, id).await?,
    ))
}

/// `DELETE /admin/shares/{id}` revokes a link.
pub async fn admin_share_revoke(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(id): Params<i64>,
) -> laravel::Result<StatusCode> {
    crate::services::shares::revoke(&engine, &who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /shared` with the token in `X-Majan-Share` (never in the URL): the
/// shared item, read as the admin who made the link.
pub async fn shared_show(engine: Inject<Engine>, request: Request) -> laravel::Result<Json<Value>> {
    let token = request.header("x-majan-share").unwrap_or_default().to_owned();
    let ip = request.ip().to_string();
    match crate::services::shares::open(&engine, &token, &ip).await? {
        Some(out) => Ok(Json(out)),
        None => Err(laravel::abort_with(404, "this link is invalid or has ended")),
    }
}

// ---- many items at once, and aggregates -------------------------------------------

/// `POST /items/{c}` with an object creates one item; with an array, up to
/// 100 items in one transaction.
async fn store(svc: &DataService<'_>, collection: &str, request: &Request) -> laravel::Result<Value> {
    match request.json::<Value>()? {
        Value::Object(payload) => svc.create(collection, &payload).await,
        Value::Array(list) => {
            let items = list
                .into_iter()
                .map(|v| match v {
                    Value::Object(m) => Ok(m),
                    _ => Err(laravel::abort_with(422, "every item must be an object")),
                })
                .collect::<laravel::Result<Vec<_>>>()?;
            svc.create_many(collection, &items).await
        }
        _ => laravel::abort!(422, "send an item object or an array of items"),
    }
}

fn keys_of(body: &Map<String, Value>) -> laravel::Result<Vec<i64>> {
    match body.get("keys") {
        Some(Value::Array(list)) if list.len() > crate::services::data::MAX_BATCH => {
            laravel::abort!(422, format!("at most {} items per request", crate::services::data::MAX_BATCH))
        }
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| {
                v.as_i64()
                    .ok_or_else(|| laravel::abort_with(422, "`keys` must be item ids"))
            })
            .collect(),
        _ => laravel::abort!(422, "`keys` must be an array of item ids"),
    }
}

/// `PATCH /items/{c}` with `{keys, data}`: the same change on every item.
async fn update_many(svc: &DataService<'_>, collection: &str, request: &Request) -> laravel::Result<Value> {
    let body = body_of(request)?;
    only_keys(&body, &["keys", "data"])?;
    let keys = keys_of(&body)?;
    let Some(Value::Object(data)) = body.get("data") else {
        laravel::abort!(422, "`data` must be an object of fields");
    };
    svc.update_many(collection, &keys, data).await
}

/// `DELETE /items/{c}` with `{keys}`.
async fn destroy_many(svc: &DataService<'_>, collection: &str, request: &Request) -> laravel::Result<()> {
    let body = body_of(request)?;
    only_keys(&body, &["keys"])?;
    svc.delete_many(collection, &keys_of(&body)?).await
}

/// `?aggregate=count|sum|avg|min|max&field=&group_by=&time_bucket=&filter={json}&limit=`
#[laravel::query]
pub struct AggregateParams {
    aggregate: Option<String>,
    field: Option<String>,
    group_by: Option<String>,
    time_bucket: Option<String>,
    filter: Option<String>,
    limit: Option<u32>,
}

/// `GET /items/{c}/aggregate`: one value, or one per group, computed with
/// the caller's read scope (row filters and readable fields).
async fn aggregate(svc: &DataService<'_>, collection: &str, p: AggregateParams) -> laravel::Result<Value> {
    let filter = match p.filter.as_deref() {
        None | Some("") => None,
        Some(f) => {
            Some(serde_json::from_str::<Value>(f).map_err(|_| laravel::abort_with(400, "`filter` must be JSON"))?)
        }
    };
    let q = json!({
        "collection": collection,
        "aggregate": p.aggregate.as_deref().unwrap_or("count"),
        "field": p.field,
        "group_by": p.group_by,
        "time_bucket": p.time_bucket,
        "filter": filter,
        "limit": p.limit,
    });
    let q: majan_core::dashboard::WidgetQuery =
        serde_json::from_value(q).map_err(|e| laravel::abort_with(422, format!("invalid aggregate: {e}")))?;
    Ok(json!({ "data": svc.aggregate(&q).await? }))
}

pub async fn admin_update_many(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let svc = service(&engine, admin_principal(&who), &request, locale_of(&request, None));
    Ok(Json(update_many(&svc, &collection, &request).await?))
}

pub async fn admin_destroy_many(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    request: Request,
) -> laravel::Result<StatusCode> {
    destroy_many(
        &service(&engine, admin_principal(&who), &request, None),
        &collection,
        &request,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn admin_aggregate(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    Query(params): Query<AggregateParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    Ok(Json(
        aggregate(
            &service(&engine, admin_principal(&who), &request, None),
            &collection,
            params,
        )
        .await?,
    ))
}

pub async fn app_update_many(
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let principal = app_principal(&request).await?;
    let svc = service(&engine, principal, &request, locale_of(&request, None));
    Ok(Json(update_many(&svc, &collection, &request).await?))
}

pub async fn app_destroy_many(
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    request: Request,
) -> laravel::Result<StatusCode> {
    let principal = app_principal(&request).await?;
    destroy_many(&service(&engine, principal, &request, None), &collection, &request).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn app_aggregate(
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    Query(params): Query<AggregateParams>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let principal = app_principal(&request).await?;
    Ok(Json(
        aggregate(&service(&engine, principal, &request, None), &collection, params).await?,
    ))
}

/// `POST /items/{c}/reorder` with `{keys}`: the collection's sort field set
/// so the items come in this order (each write an ordinary update).
async fn reorder(svc: &DataService<'_>, collection: &str, request: &Request) -> laravel::Result<Value> {
    let body = body_of(request)?;
    only_keys(&body, &["keys"])?;
    svc.reorder(collection, &keys_of(&body)?).await
}

pub async fn admin_reorder(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    Ok(Json(
        reorder(
            &service(&engine, admin_principal(&who), &request, None),
            &collection,
            &request,
        )
        .await?,
    ))
}

pub async fn app_reorder(
    engine: Inject<Engine>,
    Params(collection): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let principal = app_principal(&request).await?;
    Ok(Json(
        reorder(&service(&engine, principal, &request, None), &collection, &request).await?,
    ))
}

/// `GET /admin/items/{c}/{id}/workflow`: the item's state and the transitions
/// the caller may take (`majan_core::workflow`).
pub async fn admin_workflow(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let svc = service(&engine, admin_principal(&who), &request, None);
    Ok(Json(svc.workflow(&collection, id).await?))
}

/// `GET /items/{c}/{id}/workflow`, for app users.
pub async fn app_workflow(
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let principal = app_principal(&request).await?;
    Ok(Json(
        service(&engine, principal, &request, None)
            .workflow(&collection, id)
            .await?,
    ))
}

/// The active manual flows offered on items of `collection`.
fn item_flow(rec: &crate::services::flows::FlowRecord, collection: &str) -> Option<Value> {
    let flow = &rec.flow;
    match &flow.trigger {
        majan_core::flow::Trigger::Manual { collections, confirm }
            if flow.active && collections.iter().any(|c| c == collection) =>
        {
            Some(json!({ "key": flow.id, "name": flow.name, "confirm": confirm }))
        }
        _ => None,
    }
}

/// `GET /admin/items/{collection}/{id}/flows`: manual flows any admin who
/// reads the item may run on it.
pub async fn admin_item_flows(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id)): Params<(String, i64)>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    service(&engine, admin_principal(&who), &request, None).readable_item(&collection, id).await?;
    let flows = crate::services::flows::load_all(&engine).await?;
    let data: Vec<Value> = flows.iter().filter_map(|r| item_flow(r, &collection)).collect();
    Ok(Json(json!({ "data": data })))
}

/// `POST /admin/items/{collection}/{id}/flows/{key}`: runs a manual flow on
/// the item as the caller.
pub async fn admin_item_flow_run(
    Authenticated(who): Authenticated<Admin>,
    engine: Inject<Engine>,
    Params((collection, id, key)): Params<(String, i64, String)>,
    request: Request,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    service(&engine, admin_principal(&who), &request, None).readable_item(&collection, id).await?;
    let rec = crate::services::flows::load(&engine, &key).await?.or_abort(404)?;
    item_flow(&rec, &collection).or_abort(404)?;
    let trigger = json!({ "type": "manual", "collection": collection, "keys": [id], "user": who.id });
    let run = crate::services::flows::start(&engine, rec.flow, trigger, admin_principal(&who), 0).await?;
    use majan_core::ports::AuditLog;
    let entry = majan_core::ports::AuditEntry {
        actor: format!("admin:{}", who.id),
        action: "flow_run".into(),
        collection: "majan_flows".into(),
        item: None,
        ip: Some(request.ip().to_string()),
        payload: Some(json!({ "key": key, "collection": collection, "item": id })),
    };
    if let Err(e) = engine.record(entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
    Ok((StatusCode::ACCEPTED, Json(json!({ "data": { "run": run } }))))
}
