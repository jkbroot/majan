//! Comments and presence on items (`majan_core::collab`), for panel admins.
//!
//! Everything here is bound to an item the caller can read (`probe`) and to
//! the row's tenant. A mention notifies only admins who can read the item in
//! that tenant, and the notification carries no comment text. Realtime
//! events name the item only; clients refetch through these checks.

use laravel::prelude::*;
use laravel::redis;
use majan_core::collab::{self, Presence};
use majan_core::permission::{Action, Principal};
use serde_json::{Value, json};
use sqlx::Row;

use super::super::comments::{self, NewComment};
use super::super::realtime::{self, Event};
use super::{Context, DataService};
use crate::http::error;

/// Comments one item can hold.
const MAX_PER_ITEM: i64 = 2_000;

fn db(e: sqlx::Error) -> laravel::Error {
    error::port(Box::new(e))
}

impl DataService<'_> {
    fn admin_id(&self) -> laravel::Result<i64> {
        match &self.principal {
            Principal::Admin { id, .. } => Ok(*id),
            _ => Err(laravel::abort_with(403, "comments are for panel admins")),
        }
    }

    /// A user collection's item the caller can read, and the row's tenant.
    async fn collab_target(&self, name: &str, id: i64) -> laravel::Result<(Context, Option<i64>)> {
        if majan_core::schema::is_system_collection(name) {
            return Err(laravel::abort_with(404, "not found"));
        }
        let ctx = self.context().await?;
        if !ctx.catalog.contains_key(name) {
            return Err(laravel::abort_with(404, "not found"));
        }
        self.probe(&ctx, name, id, Action::Read).await?;
        let tenant = self.revision_tenant(&ctx, name, id).await;
        Ok((ctx, tenant))
    }

    /// Of `candidates`, the active admins who can read the item in its tenant,
    /// with their names. Tenant membership is checked here, not left to the
    /// request's scope: a platform request runs without one.
    async fn readers_among(
        &self,
        name: &str,
        id: i64,
        tenant: Option<i64>,
        candidates: &[i64],
    ) -> laravel::Result<Vec<(i64, String)>> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            "SELECT id, name, role, super_admin FROM majan_admins
             WHERE active AND id = ANY($1) AND ($2::bigint IS NULL OR tenant_id IS NULL OR tenant_id = $2)
             ORDER BY id",
        )
        .bind(candidates)
        .bind(tenant)
        .fetch_all(self.engine.pool())
        .await
        .map_err(db)?;
        let mut out = Vec::new();
        for r in rows {
            let (aid, aname, role, super_admin): (i64, String, String, bool) = (
                r.try_get("id").map_err(db)?,
                r.try_get("name").map_err(db)?,
                r.try_get("role").map_err(db)?,
                r.try_get("super_admin").map_err(db)?,
            );
            let as_them = DataService {
                engine: self.engine,
                principal: Principal::Admin {
                    id: aid,
                    role,
                    super_admin,
                },
                ip: None,
                locale: None,
                depth: self.depth,
            };
            if as_them.readable_ids(name, &[id]).await.is_ok_and(|v| v.contains(&id)) {
                out.push((aid, aname));
            }
        }
        Ok(out)
    }

    async fn admin_name(&self, id: i64) -> laravel::Result<String> {
        sqlx::query_scalar("SELECT name FROM majan_admins WHERE id = $1")
            .bind(id)
            .fetch_optional(self.engine.pool())
            .await
            .map_err(db)
            .map(Option::unwrap_or_default)
    }

    /// `GET /admin/items/{c}/{id}/comments`
    pub async fn comments(&self, name: &str, id: i64) -> laravel::Result<Value> {
        let me = self.admin_id()?;
        let (ctx, tenant) = self.collab_target(name, id).await?;
        let rows = comments::list(self.engine, tenant, name, id).await.map_err(db)?;
        Ok(json!({ "data": rows, "meta": { "me": me, "moderator": ctx.full } }))
    }

    /// `POST /admin/items/{c}/{id}/comments`
    pub async fn add_comment(&self, name: &str, id: i64, body: &str, mentions: &[i64]) -> laravel::Result<Value> {
        let me = self.admin_id()?;
        let body = collab::check_body(body).map_err(error::core)?;
        let mentions = collab::mentions(mentions, me).map_err(error::core)?;
        let (_, tenant) = self.collab_target(name, id).await?;
        if comments::count(self.engine, tenant, name, id).await.map_err(db)? >= MAX_PER_ITEM {
            return Err(laravel::abort_with(
                422,
                format!("an item can have at most {MAX_PER_ITEM} comments"),
            ));
        }
        let notify: Vec<i64> = self
            .readers_among(name, id, tenant, &mentions)
            .await?
            .into_iter()
            .map(|(aid, _)| aid)
            .collect();
        let cid = comments::create(
            self.engine,
            NewComment {
                tenant,
                collection: name,
                item: id,
                author: me,
                body: &body,
                mentions: &notify,
            },
        )
        .await
        .map_err(db)?;
        self.audit(
            "comment_create",
            name,
            Some(id),
            Some(json!({ "comment": cid, "mentions": notify })),
        )
        .await;
        if !notify.is_empty() {
            let author = self.admin_name(me).await?;
            let n = super::super::notifications::NewNotification {
                kind: "mention",
                title: Some(author),
                message: format!("{name} #{id}"),
                link: Some(format!("/content/{name}/{id}?comments=1")),
                data: json!({ "collection": name, "item": id, "comment": cid }),
            };
            if let Err(e) = super::super::notifications::send(self.engine, &notify, &n).await {
                tracing::error!(error = %e, "mention notification failed");
            }
        }
        realtime::publish(Event::Comments {
            collection: name.to_owned(),
            item: id,
            tenant,
        })
        .await;
        let row = comments::find(self.engine, tenant, name, id, cid).await.map_err(db)?;
        Ok(json!({ "data": row }))
    }

    /// `PATCH /admin/items/{c}/{id}/comments/{comment}`: the author's own only.
    pub async fn edit_comment(&self, name: &str, id: i64, cid: i64, body: &str) -> laravel::Result<Value> {
        let me = self.admin_id()?;
        let body = collab::check_body(body).map_err(error::core)?;
        let (_, tenant) = self.collab_target(name, id).await?;
        if !comments::edit(self.engine, tenant, name, id, cid, me, &body)
            .await
            .map_err(db)?
        {
            let exists = comments::find(self.engine, tenant, name, id, cid)
                .await
                .map_err(db)?
                .is_some();
            return Err(laravel::abort_with(if exists { 403 } else { 404 }, "not your comment"));
        }
        self.audit("comment_update", name, Some(id), Some(json!({ "comment": cid })))
            .await;
        realtime::publish(Event::Comments {
            collection: name.to_owned(),
            item: id,
            tenant,
        })
        .await;
        let row = comments::find(self.engine, tenant, name, id, cid).await.map_err(db)?;
        Ok(json!({ "data": row }))
    }

    /// `DELETE /admin/items/{c}/{id}/comments/{comment}`: the author, or an
    /// admin who reads everything.
    pub async fn delete_comment(&self, name: &str, id: i64, cid: i64) -> laravel::Result<()> {
        let me = self.admin_id()?;
        let (ctx, tenant) = self.collab_target(name, id).await?;
        let only = if ctx.full { None } else { Some(me) };
        if !comments::delete(self.engine, tenant, name, id, cid, only)
            .await
            .map_err(db)?
        {
            let exists = comments::find(self.engine, tenant, name, id, cid)
                .await
                .map_err(db)?
                .is_some();
            return Err(laravel::abort_with(if exists { 403 } else { 404 }, "not your comment"));
        }
        self.audit("comment_delete", name, Some(id), Some(json!({ "comment": cid })))
            .await;
        realtime::publish(Event::Comments {
            collection: name.to_owned(),
            item: id,
            tenant,
        })
        .await;
        Ok(())
    }

    /// `GET /admin/items/{c}/{id}/mentionable?q=`: admins who can read the
    /// item, by name (never by email), id and name only.
    pub async fn mentionable(&self, name: &str, id: i64, q: &str) -> laravel::Result<Value> {
        let me = self.admin_id()?;
        let (_, tenant) = self.collab_target(name, id).await?;
        let q: String = q.trim().chars().take(50).collect();
        let pattern = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM majan_admins
             WHERE active AND id <> $1 AND ($2::bigint IS NULL OR tenant_id IS NULL OR tenant_id = $2) AND name ILIKE $3
             ORDER BY name, id LIMIT 20",
        )
        .bind(me)
        .bind(tenant)
        .bind(pattern)
        .fetch_all(self.engine.pool())
        .await
        .map_err(db)?;
        let found = self.readers_among(name, id, tenant, &ids).await?;
        let data: Vec<Value> = found
            .into_iter()
            .take(8)
            .map(|(aid, n)| json!({ "id": aid, "name": n }))
            .collect();
        Ok(json!({ "data": data }))
    }

    /// `POST /admin/items/{c}/{id}/presence` (heartbeat, `field` being edited)
    /// and `DELETE` (left). Answers the other admins on the item. Presence is
    /// best effort: without Redis it answers nobody and never fails the page.
    pub async fn presence(&self, name: &str, id: i64, field: Option<&str>, leave: bool) -> laravel::Result<Value> {
        let me = self.admin_id()?;
        let (ctx, tenant) = self.collab_target(name, id).await?;
        let field = match field.filter(|f| !f.is_empty()) {
            Some(f) if ctx.catalog.get(name).and_then(|c| c.find_field(f)).is_some() => Some(f.to_owned()),
            Some(_) => return Err(laravel::abort_with(422, "unknown field")),
            None => None,
        };
        let key = collab::presence_key(tenant, name, id);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let entry = Presence {
            admin: me,
            name: self.admin_name(me).await?,
            field,
            at: now,
        };
        let result: Result<(Vec<Presence>, bool), laravel::Error> = async {
            let stored = redis::hgetall(&key).await?;
            let (mut alive, stale) = collab::live(stored, now);
            if !stale.is_empty() {
                redis::hdel(&key, stale).await?;
            }
            let before = alive.iter().position(|p| p.admin == me).map(|i| alive.remove(i));
            let changed = if leave {
                redis::hdel(&key, me.to_string()).await?;
                before.is_some()
            } else {
                let raw = serde_json::to_string(&entry).map_err(|e| laravel::Error::msg(e.to_string()))?;
                redis::hset(&key, me.to_string(), raw).await?;
                redis::expire(&key, (collab::PRESENCE_TTL_SECS * 3).seconds()).await?;
                collab::changed(before.as_ref(), &entry)
            };
            Ok((alive, changed))
        }
        .await;
        let others = match result {
            Ok((others, changed)) => {
                if changed {
                    realtime::publish(Event::Presence {
                        collection: name.to_owned(),
                        item: id,
                        tenant,
                    })
                    .await;
                }
                others
            }
            Err(e) => {
                tracing::warn!(error = %e, "presence unavailable");
                Vec::new()
            }
        };
        Ok(json!({ "data": others }))
    }
}
