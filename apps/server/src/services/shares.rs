//! Public share links for one item (`majan_shares`).
//!
//! - A panel admin who can read an item makes a link: a random token, of
//!   which only a SHA-256 hash is stored, and the token is shown once.
//! - The link reads as that admin, through `DataService`, limited to the
//!   fields chosen when it was made (all the fields the admin reads when
//!   none were chosen). The admin's access is checked again on every open
//!   (active account, same tenant, panel access, read scope), so a lost
//!   grant or a deleted admin ends the link.
//! - It ends at its expiry, after `max_uses` opens (counted atomically), or
//!   when revoked by its creator or a super admin. It goes with the item and
//!   with the collection.

use majan_core::permission::Principal;
use majan_core::query::ReadQuery;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use majan_core::ports::{AuditEntry, AuditLog};

use super::data::DataService;
use super::engine::Engine;
use crate::http::error;
use crate::models::Admin;

/// The longest a link may live.
pub const MAX_HOURS: i64 = 24 * 365;

fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn db(e: sqlx::Error) -> laravel::Error {
    error::database(e)
}

/// Links work only while the `share_links` security setting is on.
async fn enabled(engine: &Engine) -> laravel::Result<bool> {
    Ok(super::settings::security(engine).await?.share_links)
}

/// The tenant a link is pinned to must still be active.
async fn tenant_active(engine: &Engine, tenant: i64) -> laravel::Result<bool> {
    let active: Option<bool> = sqlx::query_scalar("SELECT active FROM majan_tenants WHERE id = $1")
        .bind(tenant)
        .fetch_optional(engine.pool())
        .await
        .map_err(db)?;
    Ok(active.unwrap_or(false))
}

/// What a new link allows.
pub struct NewShare {
    pub name: String,
    pub fields: Option<Vec<String>>,
    pub expires_in_hours: Option<i64>,
    pub max_uses: Option<i32>,
}

impl NewShare {
    /// Reads `{name?, fields?, expires_in_hours?, max_uses?}`.
    pub fn parse(body: &Map<String, Value>) -> laravel::Result<Self> {
        for k in body.keys() {
            if !["name", "fields", "expires_in_hours", "max_uses"].contains(&k.as_str()) {
                return Err(laravel::abort_with(422, format!("unknown key `{k}`")));
            }
        }
        let name = match body.get("name") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) if s.chars().count() <= 120 => s.trim().to_owned(),
            Some(_) => {
                return Err(laravel::abort_with(
                    422,
                    "`name` must be text of at most 120 characters",
                ));
            }
        };
        let fields = match body.get("fields") {
            None | Some(Value::Null) => None,
            Some(Value::Array(list)) if !list.is_empty() && list.len() <= 200 => Some(
                list.iter()
                    .map(|v| {
                        v.as_str()
                            .filter(|s| majan_core::ident::Ident::parse(s).is_ok())
                            .map(str::to_owned)
                            .ok_or_else(|| laravel::abort_with(422, "`fields` must be field names"))
                    })
                    .collect::<laravel::Result<Vec<_>>>()?,
            ),
            Some(_) => return Err(laravel::abort_with(422, "`fields` must be a list of field names")),
        };
        let expires_in_hours = match body.get("expires_in_hours") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_i64() {
                Some(h) if (1..=MAX_HOURS).contains(&h) => Some(h),
                _ => {
                    return Err(laravel::abort_with(
                        422,
                        format!("`expires_in_hours` must be 1 to {MAX_HOURS}"),
                    ));
                }
            },
        };
        let max_uses = match body.get("max_uses") {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_i64() {
                Some(n) if (1..=1_000_000).contains(&n) => Some(n as i32),
                _ => return Err(laravel::abort_with(422, "`max_uses` must be 1 to 1000000")),
            },
        };
        Ok(Self {
            name,
            fields,
            expires_in_hours,
            max_uses,
        })
    }
}

fn query_for(fields: Option<&[String]>) -> ReadQuery {
    match fields {
        Some(f) => {
            let mut all = vec!["id".to_owned()];
            all.extend(f.iter().filter(|n| n.as_str() != "id").cloned());
            ReadQuery {
                fields: Some(all),
                ..ReadQuery::default()
            }
        }
        None => ReadQuery::default(),
    }
}

fn data<'a>(engine: &'a Engine, admin: &Admin, ip: Option<String>) -> DataService<'a> {
    let principal: Principal = crate::http::handlers::items::admin_principal(admin);
    DataService {
        engine,
        principal,
        ip,
        locale: None,
        depth: 0,
    }
}

/// Makes a link. Reading the item with the chosen fields first proves the
/// admin may share it (an unreadable field is refused).
pub async fn create(
    engine: &Engine,
    admin: &Admin,
    ip: Option<String>,
    collection: &str,
    item: i64,
    new: NewShare,
) -> laravel::Result<Value> {
    if !enabled(engine).await? {
        return Err(laravel::abort_with(403, "share links are turned off in the settings"));
    }
    data(engine, admin, ip)
        .get(collection, item, &query_for(new.fields.as_deref()))
        .await?;
    let token = super::challenges::random_secret(32);
    let tenant = super::tenancy::current_tenant();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO majan_shares (tenant_id, collection, item, token_hash, name, fields, created_by, expires_at, max_uses, two_factor)
         VALUES ($1, $2, $3, $4, $5, $6, $7,
                 CASE WHEN $8::bigint IS NULL THEN NULL ELSE now() + make_interval(hours => $8::int) END, $9, $10)
         RETURNING id",
    )
    .bind(tenant)
    .bind(collection)
    .bind(item)
    .bind(hash(&token))
    .bind(&new.name)
    .bind(&new.fields)
    .bind(admin.id)
    .bind(new.expires_in_hours)
    .bind(new.max_uses)
    .bind(laravel::context::get_hidden::<bool>("majan.two_factor").unwrap_or(false))
    .fetch_one(engine.pool())
    .await
    .map_err(db)?;
    let what = json!({ "share": id, "name": new.name, "fields": new.fields,
                       "expires_in_hours": new.expires_in_hours, "max_uses": new.max_uses });
    audit(engine, admin.id, "share_create", collection, Some(item), what).await;
    Ok(json!({ "id": id, "token": token }))
}

/// The links of an item the admin can read, newest first (no tokens).
pub async fn list(
    engine: &Engine,
    admin: &Admin,
    ip: Option<String>,
    collection: &str,
    item: i64,
) -> laravel::Result<Value> {
    let only_id = ReadQuery {
        fields: Some(vec!["id".into()]),
        ..ReadQuery::default()
    };
    data(engine, admin, ip).get(collection, item, &only_id).await?;
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(x) FROM (
           SELECT s.id, s.name, s.fields, s.created_by, a.name AS creator, s.expires_at, s.max_uses, s.uses,
                  s.revoked_at, s.last_used_at, s.created_at,
                  (s.revoked_at IS NULL AND (s.expires_at IS NULL OR s.expires_at > now())
                   AND (s.max_uses IS NULL OR s.uses < s.max_uses)) AS active
             FROM majan_shares s LEFT JOIN majan_admins a ON a.id = s.created_by
            WHERE s.collection = $1 AND s.item = $2 AND s.tenant_id IS NOT DISTINCT FROM $3
            ORDER BY s.id DESC LIMIT 100) x",
    )
    .bind(collection)
    .bind(item)
    .bind(super::tenancy::current_tenant())
    .fetch_all(engine.pool())
    .await
    .map_err(db)?;
    Ok(json!({ "data": rows }))
}

/// Revokes a link: its creator, or a super admin, in the same tenant.
pub async fn revoke(engine: &Engine, admin: &Admin, id: i64) -> laravel::Result<()> {
    let done: Option<(String, i64)> = sqlx::query_as(
        "UPDATE majan_shares SET revoked_at = now()
          WHERE id = $1 AND revoked_at IS NULL AND tenant_id IS NOT DISTINCT FROM $2
            AND (created_by = $3 OR $4)
          RETURNING collection, item",
    )
    .bind(id)
    .bind(super::tenancy::current_tenant())
    .bind(admin.id)
    .bind(admin.super_admin)
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    let Some((collection, item)) = done else {
        return Err(laravel::abort_with(404, "not found"));
    };
    audit(
        engine,
        admin.id,
        "share_revoke",
        &collection,
        Some(item),
        json!({ "share": id }),
    )
    .await;
    Ok(())
}

/// id, tenant, collection, item, fields, creator, two_factor
type Found = (i64, Option<i64>, String, i64, Option<Vec<String>>, i64, bool);

/// Opens a link: the item with the shared fields, plus how to show them.
/// `None` when the link is unknown, ended or its creator lost access.
pub async fn open(engine: &Engine, token: &str, ip: &str) -> laravel::Result<Option<Value>> {
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(None);
    }
    if !enabled(engine).await? {
        return Ok(None);
    }
    let row: Option<Found> = sqlx::query_as(
        "SELECT id, tenant_id, collection, item, fields, created_by, two_factor FROM majan_shares
          WHERE token_hash = $1 AND revoked_at IS NULL
            AND (expires_at IS NULL OR expires_at > now())
            AND (max_uses IS NULL OR uses < max_uses)",
    )
    .bind(hash(token))
    .fetch_optional(engine.pool())
    .await
    .map_err(db)?;
    let Some((id, tenant, collection, item, fields, creator, two_factor)) = row else {
        return Ok(None);
    };
    let Some(admin) = Admin::find(creator).await?.filter(|a| a.active) else {
        return Ok(None);
    };
    if admin.tenant_id.is_some() && admin.tenant_id != tenant {
        return Ok(None);
    }
    if let Some(t) = tenant
        && !tenant_active(engine, t).await?
    {
        return Ok(None);
    }
    super::tenancy::for_grant(tenant)?;
    laravel::context::add_hidden("majan.two_factor", two_factor);
    super::observability::set_actor(format!("admin:{}", admin.id));
    let svc = data(engine, &admin, Some(ip.to_owned()));
    if !super::access::resolve(engine, &svc.principal, Some(ip)).await?.panel {
        return Ok(None);
    }
    // Only an open that passed the checks counts. Counting re-checks the
    // limits in one statement, so two opens can never both take the last use.
    let counted = sqlx::query(
        "UPDATE majan_shares SET uses = uses + 1, last_used_at = now()
          WHERE id = $1 AND revoked_at IS NULL
            AND (expires_at IS NULL OR expires_at > now())
            AND (max_uses IS NULL OR uses < max_uses)",
    )
    .bind(id)
    .execute(engine.pool())
    .await
    .map_err(db)?;
    if counted.rows_affected() == 0 {
        return Ok(None);
    }
    let catalog = super::schema::catalog(engine).await?;
    let Some(c) = catalog.get(&collection) else {
        return Ok(None);
    };
    // A field deleted since the link was made is left out; a link whose
    // fields are all gone shows nothing.
    let fields = match fields {
        Some(list) => {
            let kept: Vec<String> = list.into_iter().filter(|f| c.find_field(f).is_some()).collect();
            if kept.is_empty() {
                return Ok(None);
            }
            Some(kept)
        }
        None => None,
    };
    let read = match svc.get(&collection, item, &query_for(fields.as_deref())).await {
        Ok(v) => v,
        Err(e) if matches!(e.status().as_u16(), 403 | 404) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut row = read.get("data").cloned().unwrap_or(Value::Null);
    // Encrypted values never leave through a public link: masked in
    // relations, left out at the top.
    majan_core::sealed::reveal(&catalog, &collection, &mut row, &|_| {
        Some(majan_core::sealed::MASK.to_owned())
    });
    if let Value::Object(m) = &mut row {
        for f in majan_core::sealed::fields(c) {
            m.remove(f);
        }
    }
    // Labels and interfaces of the fields shown, so the page reads well.
    let shown: Vec<Value> = row
        .as_object()
        .map(|m| {
            let mut list: Vec<_> = c
                .fields
                .iter()
                .filter(|f| f.name.as_str() != "id" && m.contains_key(f.name.as_str()))
                .collect();
            list.sort_by_key(|f| f.meta.sort);
            list.into_iter()
                .map(|f| {
                    // Only what the page needs to show a value; rules and
                    // relation targets stay private.
                    json!({
                        "name": f.name,
                        "type": f.kind,
                        "meta": { "labels": f.meta.labels, "interface": f.meta.interface, "options": f.meta.options },
                        "translations": f.translations,
                        "relation": f.relation.is_some(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(json!({
        "collection": collection,
        "labels": c.labels,
        "fields": shown,
        "data": row,
    })))
}

/// Links of a deleted item go with it.
pub async fn delete_item(engine: &Engine, tenant: Option<i64>, collection: &str, item: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM majan_shares WHERE collection = $1 AND item = $2 AND tenant_id IS NOT DISTINCT FROM $3")
        .bind(collection)
        .bind(item)
        .bind(tenant)
        .execute(engine.pool())
        .await?;
    Ok(())
}

async fn audit(engine: &Engine, admin: i64, action: &str, collection: &str, item: Option<i64>, payload: Value) {
    let entry = AuditEntry {
        actor: format!("admin:{admin}"),
        action: action.into(),
        collection: collection.into(),
        item,
        ip: None,
        payload: Some(payload),
    };
    if let Err(e) = engine.record(entry).await {
        tracing::error!(error = %e, "audit log write failed");
    }
}
