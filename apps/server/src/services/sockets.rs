//! WebSocket connections (`/api/v1/ws` for apps, `/api/v1/admin/ws` for the
//! panel): item change subscriptions, broadcast and presence on channels.
//!
//! - The token comes in the first message, never in the URL; the endpoint
//!   fixes its kind (panel or app). Authentication runs the same guards as a
//!   request, so expiry, disabled accounts, panel access, 2FA facts and the
//!   tenant rules apply. The socket task shares the upgrade request's
//!   context, which holds the tenant scope the guard pinned.
//! - Every few minutes the token, the account, the tenant and the access are
//!   checked again; a failure closes the connection.
//! - Item events go through `Audience::view` (what the principal may read),
//!   and a subscription filter is evaluated as the principal, so it can only
//!   narrow what the connection hears.
//! - Channels are deny by default (`majan_core::channel`); broadcasts and
//!   presence carry data, so they reach only connections of exactly the same
//!   tenant. They travel over Redis, so every server process takes part.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use laravel::auth::RequestGuard;
use laravel::prelude::*;
use laravel::redis;
use laravel::stream::StreamExt;
use majan_core::channel::{self as ch, ClientMessage, Op, close};
use majan_core::permission::Principal;
use majan_core::query::ReadQuery;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast::{self, error::RecvError};

use super::access::{self, Access};
use super::data::DataService;
use super::engine::{self, Engine};
use super::realtime::{self, Audience};
use super::tenancy;

/// Channel data must not reach another install that shares the Redis
/// server, so the bus and presence keys carry an id derived from `APP_KEY`.
/// Realtime events use it too (`realtime::channel`).
pub(crate) fn install() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        use sha2::Digest;
        let key = std::env::var("APP_KEY").unwrap_or_default();
        hex::encode(&sha2::Sha256::digest(format!("majan-channels:{key}").as_bytes())[..8])
    })
}

fn bus() -> String {
    format!("majan:{}:channels", install())
}
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Admin,
    App,
}

/// A broadcast or presence change, as published on Redis.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Envelope {
    /// The sender's tenant; delivered only to connections of the same one.
    tenant: Option<i64>,
    channel: String,
    /// Connection id of the sender (never echoed back to it).
    from: String,
    body: Body,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Body {
    Broadcast {
        event: String,
        payload: Value,
        sender: Value,
    },
    Presence {
        event: String,
        member: Value,
    },
}

static BUS: OnceLock<broadcast::Sender<Envelope>> = OnceLock::new();

/// Every channel envelope of every process, starting this process's Redis
/// subscription on first use (it reconnects on its own).
fn channel_receiver() -> broadcast::Receiver<Envelope> {
    BUS.get_or_init(|| {
        let (tx, _) = broadcast::channel(1024);
        let sender = tx.clone();
        drop(laravel::task::spawn(async move {
            loop {
                match redis::default_connection() {
                    Ok(conn) => match conn.subscribe(bus()).await {
                        Ok(mut messages) => {
                            while let Some(msg) = messages.next().await {
                                match msg.json::<Envelope>() {
                                    Ok(env) => drop(sender.send(env)),
                                    Err(e) => tracing::warn!(error = %e, "ignoring malformed channel message"),
                                }
                            }
                        }
                        Err(e) => tracing::warn!(error = %e, "channel subscription failed"),
                    },
                    Err(e) => tracing::warn!(error = %e, "channels have no Redis connection"),
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }));
        tx
    })
    .subscribe()
}

async fn publish(env: &Envelope) -> bool {
    let result = match redis::default_connection() {
        Ok(conn) => conn.publish(&bus(), env).await.map(|_| ()),
        Err(e) => Err(e),
    };
    if let Err(e) = &result {
        tracing::warn!(error = %e, "could not publish channel message");
    }
    result.is_ok()
}

/// `MAJAN_WS_RECHECK_SECS` (10-300, default 300): how often a connection's
/// token, account and access are checked again.
fn recheck_secs() -> u64 {
    std::env::var("MAJAN_WS_RECHECK_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(ch::RECHECK_SECS)
        .clamp(10, ch::RECHECK_SECS)
}

// ---- connection limits ----------------------------------------------------------
//
// Sockets have their own pool: unlike server-sent events they never expire,
// so they must not be able to starve `/realtime`. Each client address holds
// a few at most.

static OPEN: AtomicUsize = AtomicUsize::new(0);
static PER_ADDRESS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

fn env_limit(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Open WebSocket connections of this process.
pub fn open_connections() -> usize {
    OPEN.load(Ordering::Relaxed)
}

/// One open socket; dropping it frees the place.
pub struct SocketSlot {
    address: String,
}

impl SocketSlot {
    /// `MAJAN_WS_MAX_CONNECTIONS` per process (default 2000) and
    /// `MAJAN_WS_PER_ADDRESS` per client address (default 20).
    pub fn acquire(address: &str) -> Option<SocketSlot> {
        let mut guard = PER_ADDRESS.lock().ok()?;
        let map = guard.get_or_insert_with(HashMap::new);
        let held = map.get(address).copied().unwrap_or(0);
        if held >= env_limit("MAJAN_WS_PER_ADDRESS", 20) {
            return None;
        }
        if OPEN.fetch_add(1, Ordering::SeqCst) >= env_limit("MAJAN_WS_MAX_CONNECTIONS", 2_000) {
            OPEN.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        map.insert(address.to_owned(), held + 1);
        Some(SocketSlot {
            address: address.to_owned(),
        })
    }
}

impl Drop for SocketSlot {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::SeqCst);
        if let Ok(mut guard) = PER_ADDRESS.lock()
            && let Some(map) = guard.as_mut()
            && let Some(n) = map.get_mut(&self.address)
        {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(&self.address);
            }
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn presence_key(tenant: Option<i64>, channel: &str) -> String {
    match tenant {
        Some(t) => format!("majan:{}:presence:{t}:{channel}", install()),
        None => format!("majan:{}:presence:p:{channel}", install()),
    }
}

fn sender_of(p: &Principal) -> Value {
    match p {
        Principal::AppUser { id, .. } => json!({ "kind": "user", "id": id }),
        Principal::Admin { id, .. } => json!({ "kind": "admin", "id": id }),
        _ => json!({ "kind": "public" }),
    }
}

/// Only app users have a `{user}` in channel patterns (admin and user ids
/// overlap; admins use explicit grants or full access).
fn channel_user(p: &Principal) -> Option<i64> {
    match p {
        Principal::AppUser { id, .. } => Some(*id),
        _ => None,
    }
}

/// Whether the browser page opening the socket may: configured app origins,
/// or the server's own host. Clients outside a browser send no `Origin`.
pub fn origin_allowed(request: &Request) -> bool {
    let Some(origin) = request.header("origin") else {
        return true;
    };
    if super::mcp::origin_allowed(Some(origin)) {
        return true;
    }
    let Some(authority) = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
    else {
        return false;
    };
    let host = request.header("host").unwrap_or_default();
    // A proxy may pass the host without its port (nginx `$host` strips it).
    authority == host || (!host.contains(':') && authority.split(':').next() == Some(host))
}

struct Sub {
    collection: Option<String>,
    filter: Option<Value>,
}

/// Who is connected, fixed at authentication and refreshed by re-checks.
struct Session {
    principal: Principal,
    access: Access,
    audience: Audience,
    tenant: Option<i64>,
    token: Option<String>,
}

pub struct Conn {
    request: Request,
    kind: Kind,
    ip: String,
    id: String,
    session: Option<Session>,
    subs: BTreeMap<String, Sub>,
    joined: BTreeSet<String>,
    /// Channels where this connection shares a presence state.
    tracked: BTreeMap<String, Value>,
}

enum Flow {
    Continue,
    Close(u16, &'static str),
}

impl Conn {
    pub fn new(request: Request, kind: Kind, ip: String) -> Self {
        let id = hex::encode(rand::random::<[u8; 12]>());
        Conn {
            request,
            kind,
            ip,
            id,
            session: None,
            subs: BTreeMap::new(),
            joined: BTreeSet::new(),
            tracked: BTreeMap::new(),
        }
    }

    fn engine(&self) -> laravel::Result<&'static Engine> {
        engine::shared()
    }

    fn data(&self) -> laravel::Result<DataService<'static>> {
        let session = self
            .session
            .as_ref()
            .ok_or_else(|| laravel::abort_with(401, "not authenticated"))?;
        Ok(DataService {
            engine: self.engine()?,
            principal: session.principal.clone(),
            ip: Some(self.ip.clone()),
            locale: None,
            depth: 0,
        })
    }

    /// Runs the request guard for `token` (panel or app, by endpoint).
    async fn authenticate(&mut self, token: Option<&str>) -> laravel::Result<Principal> {
        let headers = self.request.headers_mut();
        headers.remove(laravel::http::header::AUTHORIZATION);
        if let Some(t) = token {
            let value = laravel::http::HeaderValue::from_str(&format!("Bearer {t}"))
                .map_err(|_| laravel::abort_with(401, "invalid token"))?;
            headers.insert(laravel::http::header::AUTHORIZATION, value);
        }
        let principal = match self.kind {
            Kind::Admin => {
                if token.is_none() {
                    return Err(laravel::abort_with(401, "a panel token is required"));
                }
                let admin = crate::http::guards::AdminTokens
                    .user(&self.request)
                    .await?
                    .ok_or_else(|| laravel::abort_with(401, "invalid or expired token"))?;
                crate::http::handlers::items::admin_principal(&admin)
            }
            Kind::App => crate::http::handlers::items::app_principal(&self.request).await?,
        };
        // The headers hold the token only while the guard runs.
        self.request.headers_mut().remove(laravel::http::header::AUTHORIZATION);
        Ok(principal)
    }

    async fn open_session(&mut self, token: Option<String>, tenant: Option<String>) -> laravel::Result<()> {
        if let Some(slug) = tenant {
            // The scope is fixed by the first authentication (channels and
            // presence are keyed by it).
            if self.session.is_some() {
                return Err(laravel::abort_with(
                    400,
                    "the tenant cannot change on an open connection",
                ));
            }
            if !tenancy::shared() {
                return Err(laravel::abort_with(400, "this install has no tenants"));
            }
            let id = tenancy::lookup(&slug)
                .await?
                .ok_or_else(|| laravel::abort_with(404, "unknown tenant"))?;
            match tenancy::requested() {
                Some(asked) if asked != id => {
                    return Err(laravel::abort_with(400, "a different tenant was already requested"));
                }
                Some(_) => {}
                None => tenancy::set_requested(id),
            }
        }
        let principal = self.authenticate(token.as_deref()).await?;
        if let Some(old) = &self.session
            && (old.principal.id() != principal.id()
                || std::mem::discriminant(&old.principal) != std::mem::discriminant(&principal))
        {
            return Err(laravel::abort_with(403, "a connection cannot change accounts"));
        }
        let access = access::resolve(self.engine()?, &principal, Some(&self.ip)).await?;
        let tenant = tenancy::current_tenant();
        let audience = Audience::new(&principal, &access, tenant);
        self.session = Some(Session {
            principal,
            access,
            audience,
            tenant,
            token,
        });
        Ok(())
    }

    /// The re-check: token, account, tenant and access as they are now.
    async fn recheck(&mut self) -> laravel::Result<Vec<Value>> {
        let token = self.session.as_ref().and_then(|s| s.token.clone());
        self.open_session(token, None).await?;
        if let Some(t) = self.session.as_ref().and_then(|s| s.tenant) {
            let active: Option<bool> = sqlx::query_scalar("SELECT active FROM majan_tenants WHERE id = $1")
                .bind(t)
                .fetch_optional(self.engine()?.pool())
                .await
                .map_err(|e| laravel::Error::msg(e.to_string()))?;
            if active != Some(true) {
                return Err(laravel::abort_with(403, "the tenant is not active"));
            }
        }
        // Drop what is no longer allowed.
        let mut notices = Vec::new();
        let uids: Vec<String> = self.subs.keys().cloned().collect();
        for uid in uids {
            let probe = match &self.subs[&uid] {
                Sub {
                    collection: Some(c),
                    filter,
                } => self.probe(c, filter.clone()).await.err(),
                _ => None,
            };
            if let Some(e) = probe {
                self.subs.remove(&uid);
                notices.push(json!({ "type": "subscription", "uid": uid, "event": "error", "error": message_of(&e) }));
            }
        }
        for channel in self.joined.clone() {
            if !self.may(&channel, Op::Read) {
                self.leave(&channel).await;
                notices.push(json!({ "type": "left", "channel": channel, "reason": "forbidden" }));
            } else if self.tracked.contains_key(&channel) && !self.may(&channel, Op::Publish) {
                self.untrack(&channel).await;
            }
        }
        Ok(notices)
    }

    fn may(&self, channel: &str, op: Op) -> bool {
        self.session.as_ref().is_some_and(|s| {
            ch::allowed(
                s.access.full,
                &s.access.channels,
                channel,
                channel_user(&s.principal),
                op,
            )
        })
    }

    /// A read of the collection as the principal: refuses collections it
    /// cannot read and filters it may not use.
    async fn probe(&self, collection: &str, filter: Option<Value>) -> laravel::Result<()> {
        let q = ReadQuery {
            fields: Some(vec!["id".into()]),
            filter,
            limit: Some(1),
            ..Default::default()
        };
        self.data()?.rows(collection, &q).await.map(|_| ())
    }

    /// Keys among `keys` that match `filter` for this principal.
    async fn matching(&self, collection: &str, filter: &Value, keys: &[i64]) -> laravel::Result<Vec<i64>> {
        let both = json!({ "_and": [filter, { "id": { "_in": keys } }] });
        let q = ReadQuery {
            fields: Some(vec!["id".into()]),
            filter: Some(both),
            limit: Some(keys.len() as u32),
            ..Default::default()
        };
        let rows = self.data()?.rows(collection, &q).await?;
        Ok(rows
            .as_array()
            .map(|a| a.iter().filter_map(|r| r.get("id").and_then(Value::as_i64)).collect())
            .unwrap_or_default())
    }

    async fn handle(&mut self, msg: ClientMessage) -> laravel::Result<(Flow, Vec<Value>)> {
        let mut out = Vec::new();
        match msg {
            ClientMessage::Auth { access_token, tenant } => {
                // A later `auth` refreshes the token of the same account.
                if let Err(e) = self.open_session(access_token, tenant).await {
                    out.push(json!({ "type": "auth", "status": "error", "error": message_of(&e) }));
                    return Ok((Flow::Close(close::AUTH, "authentication failed"), out));
                }
                out.push(json!({ "type": "auth", "status": "ok", "connection": self.id }));
            }
            ClientMessage::Ping {} => out.push(json!({ "type": "pong" })),
            ClientMessage::Subscribe {
                uid,
                collection,
                filter,
            } => {
                let filtered = self
                    .subs
                    .iter()
                    .filter(|(k, s)| s.filter.is_some() && **k != uid)
                    .count();
                if !self.subs.contains_key(&uid) && self.subs.len() >= ch::MAX_SUBSCRIPTIONS {
                    out.push(error_msg("limit", "too many subscriptions", Some(("uid", &uid))));
                } else if filter.is_some() && filtered >= ch::MAX_FILTERED_SUBSCRIPTIONS {
                    out.push(error_msg(
                        "limit",
                        "too many filtered subscriptions",
                        Some(("uid", &uid)),
                    ));
                } else if let Some(c) = &collection
                    && let Err(e) = self.probe(c, filter.clone()).await
                {
                    out.push(json!({ "type": "subscription", "uid": uid, "event": "error", "error": message_of(&e) }));
                } else {
                    self.subs.insert(uid.clone(), Sub { collection, filter });
                    out.push(json!({ "type": "subscription", "uid": uid, "event": "init" }));
                }
            }
            ClientMessage::Unsubscribe { uid } => {
                self.subs.remove(&uid);
                out.push(json!({ "type": "subscription", "uid": uid, "event": "end" }));
            }
            ClientMessage::Join { channel } => {
                if !self.may(&channel, Op::Read) {
                    out.push(error_msg(
                        "forbidden",
                        "this channel is not granted",
                        Some(("channel", &channel)),
                    ));
                } else if !self.joined.contains(&channel) && self.joined.len() >= ch::MAX_CHANNELS {
                    out.push(error_msg("limit", "too many channels", Some(("channel", &channel))));
                } else {
                    self.joined.insert(channel.clone());
                    let members = self.members(&channel).await;
                    out.push(json!({ "type": "joined", "channel": channel, "presence": members }));
                }
            }
            ClientMessage::Leave { channel } => {
                self.leave(&channel).await;
                out.push(json!({ "type": "left", "channel": channel }));
            }
            ClientMessage::Broadcast {
                channel,
                event,
                payload,
            } => {
                if !self.joined.contains(&channel) {
                    out.push(error_msg(
                        "not_joined",
                        "join the channel first",
                        Some(("channel", &channel)),
                    ));
                } else if !self.may(&channel, Op::Publish) {
                    out.push(error_msg(
                        "forbidden",
                        "publishing to this channel is not granted",
                        Some(("channel", &channel)),
                    ));
                } else {
                    let s = self.session.as_ref().expect("authenticated");
                    let env = Envelope {
                        tenant: s.tenant,
                        channel: channel.clone(),
                        from: self.id.clone(),
                        body: Body::Broadcast {
                            event,
                            payload,
                            sender: sender_of(&s.principal),
                        },
                    };
                    if !publish(&env).await {
                        out.push(error_msg(
                            "unavailable",
                            "broadcast is unavailable",
                            Some(("channel", &channel)),
                        ));
                    }
                }
            }
            ClientMessage::Presence { channel, state } => {
                if !self.joined.contains(&channel) {
                    out.push(error_msg(
                        "not_joined",
                        "join the channel first",
                        Some(("channel", &channel)),
                    ));
                } else if !self.may(&channel, Op::Publish) {
                    out.push(error_msg(
                        "forbidden",
                        "presence in this channel is not granted",
                        Some(("channel", &channel)),
                    ));
                } else if state.is_null() {
                    self.untrack(&channel).await;
                } else {
                    let event = if self.tracked.contains_key(&channel) {
                        "update"
                    } else {
                        "join"
                    };
                    self.tracked.insert(channel.clone(), state);
                    if let Err(e) = self.beat(&channel).await {
                        tracing::warn!(error = %e, "presence unavailable");
                        out.push(error_msg(
                            "unavailable",
                            "presence is unavailable",
                            Some(("channel", &channel)),
                        ));
                    } else {
                        self.announce(&channel, event).await;
                    }
                }
            }
        }
        Ok((Flow::Continue, out))
    }

    fn member(&self, channel: &str) -> Value {
        let sender = self
            .session
            .as_ref()
            .map(|s| sender_of(&s.principal))
            .unwrap_or(Value::Null);
        let state = self.tracked.get(channel).cloned().unwrap_or(Value::Null);
        json!({ "id": self.id, "sender": sender, "state": state })
    }

    /// Stores (refreshes) this connection's presence entry in `channel`.
    async fn beat(&self, channel: &str) -> laravel::Result<()> {
        let tenant = self.session.as_ref().and_then(|s| s.tenant);
        let key = presence_key(tenant, channel);
        let mut entry = self.member(channel);
        entry["at"] = json!(now_secs());
        redis::hset(&key, self.id.clone(), entry.to_string()).await?;
        redis::expire(&key, (ch::PRESENCE_TTL_SECS * 3).seconds()).await?;
        Ok(())
    }

    async fn announce(&self, channel: &str, event: &str) {
        let tenant = self.session.as_ref().and_then(|s| s.tenant);
        let env = Envelope {
            tenant,
            channel: channel.to_owned(),
            from: self.id.clone(),
            body: Body::Presence {
                event: event.to_owned(),
                member: self.member(channel),
            },
        };
        publish(&env).await;
    }

    async fn untrack(&mut self, channel: &str) {
        if self.tracked.remove(channel).is_none() {
            return;
        }
        let tenant = self.session.as_ref().and_then(|s| s.tenant);
        if let Err(e) = redis::hdel(presence_key(tenant, channel), self.id.clone()).await {
            tracing::warn!(error = %e, "presence unavailable");
        }
        self.announce(channel, "leave").await;
    }

    async fn leave(&mut self, channel: &str) {
        self.untrack(channel).await;
        self.joined.remove(channel);
    }

    /// Members present in `channel` now (live entries only).
    async fn members(&self, channel: &str) -> Vec<Value> {
        let tenant = self.session.as_ref().and_then(|s| s.tenant);
        let key = presence_key(tenant, channel);
        let Ok(stored) = redis::hgetall(&key).await else {
            return vec![];
        };
        let fresh = now_secs() as i64 - ch::PRESENCE_TTL_SECS;
        let mut stale = Vec::new();
        let mut members = Vec::new();
        for (id, raw) in stored {
            match serde_json::from_str::<Value>(&raw) {
                Ok(mut v) if v.get("at").and_then(Value::as_i64).unwrap_or(0) >= fresh => {
                    if let Some(o) = v.as_object_mut() {
                        o.remove("at");
                    }
                    members.push(v);
                }
                _ => stale.push(id),
            }
        }
        if !stale.is_empty() {
            drop(redis::hdel(&key, stale).await);
        }
        members.truncate(ch::MAX_PRESENCE_LIST);
        members
    }

    /// An item or system event as this connection's subscriptions see it.
    async fn deliver_event(&self, event: &realtime::Event) -> Vec<Value> {
        let Some(session) = &self.session else { return vec![] };
        let Some((name, data)) = session.audience.view(event) else {
            return vec![];
        };
        let mut out = Vec::new();
        // One read per distinct filter, however many subscriptions share it.
        let mut matched: BTreeMap<String, Option<Vec<i64>>> = BTreeMap::new();
        for (uid, sub) in &self.subs {
            match &sub.collection {
                None => out.push(json!({ "type": "subscription", "uid": uid, "event": name, "data": data })),
                Some(c) if name == "items" && data["collection"] == json!(c) => {
                    let mut data = data.clone();
                    let keys: Vec<i64> = data["keys"]
                        .as_array()
                        .map(|a| a.iter().filter_map(Value::as_i64).collect())
                        .unwrap_or_default();
                    // Deleted rows cannot be matched any more; keyless events
                    // (row-filtered readers, large batches) carry nothing to match.
                    if let Some(f) = &sub.filter
                        && !keys.is_empty()
                        && data["action"] != json!("delete")
                    {
                        let key = f.to_string();
                        if !matched.contains_key(&key) {
                            let found = self.matching(c, f, &keys).await.ok();
                            matched.insert(key.clone(), found);
                        }
                        match matched.get(&key).cloned().flatten() {
                            Some(m) if !m.is_empty() => data["keys"] = json!(m),
                            _ => continue,
                        }
                    }
                    out.push(json!({ "type": "subscription", "uid": uid, "event": "items", "data": data }));
                }
                _ => {}
            }
        }
        out
    }

    fn deliver_envelope(&self, env: &Envelope) -> Option<Value> {
        let session = self.session.as_ref()?;
        // Exact tenant match: channel data never crosses tenants.
        if env.tenant != session.tenant || env.from == self.id || !self.joined.contains(&env.channel) {
            return None;
        }
        Some(match &env.body {
            Body::Broadcast { event, payload, sender } => {
                json!({ "type": "broadcast", "channel": env.channel, "event": event, "payload": payload, "sender": sender })
            }
            Body::Presence { event, member } => {
                json!({ "type": "presence", "channel": env.channel, "event": event, "member": member })
            }
        })
    }

    async fn cleanup(&mut self) {
        for channel in self.tracked.keys().cloned().collect::<Vec<_>>() {
            self.untrack(&channel).await;
        }
    }
}

/// Client errors (4xx) keep their message; anything else is logged and
/// answered with a fixed text, so driver or Redis details never reach clients.
fn message_of(e: &laravel::Error) -> String {
    if !e.status().is_client_error() {
        tracing::warn!(error = %e, "websocket request failed");
        return "internal error".into();
    }
    let text = e.to_string();
    if text.is_empty() {
        "refused".into()
    } else {
        text.chars().take(300).collect()
    }
}

fn error_msg(code: &str, message: &str, about: Option<(&str, &str)>) -> Value {
    let mut v = json!({ "type": "error", "code": code, "message": message });
    if let Some((k, val)) = about {
        v[k] = json!(val);
    }
    v
}

async fn send(socket: &mut WebSocket, value: &Value) -> bool {
    matches!(
        tokio::time::timeout(SEND_TIMEOUT, socket.send(Message::Text(value.to_string().into()))).await,
        Ok(Ok(()))
    )
}

async fn close_with(socket: &mut WebSocket, code: u16, reason: &'static str) {
    let frame = CloseFrame {
        code,
        reason: reason.into(),
    };
    drop(tokio::time::timeout(SEND_TIMEOUT, socket.send(Message::Close(Some(frame)))).await);
}

/// Runs one connection until it closes.
pub async fn serve(mut socket: WebSocket, mut conn: Conn, slot: SocketSlot) {
    let _slot = slot;
    let reason = run(&mut socket, &mut conn).await;
    conn.cleanup().await;
    if let Some((code, text)) = reason {
        close_with(&mut socket, code, text).await;
    }
}

async fn run(socket: &mut WebSocket, conn: &mut Conn) -> Option<(u16, &'static str)> {
    let mut rate = ch::RateLimit::new(now_secs());
    let mut events = realtime::receiver();
    let mut channels = channel_receiver();
    let auth_deadline = tokio::time::sleep(Duration::from_secs(ch::AUTH_DEADLINE_SECS));
    tokio::pin!(auth_deadline);
    let mut ping = tokio::time::interval(Duration::from_secs(ch::PING_SECS));
    ping.tick().await;
    let mut recheck = tokio::time::interval(Duration::from_secs(recheck_secs()));
    recheck.tick().await;
    let mut beat = tokio::time::interval(Duration::from_secs(ch::PRESENCE_BEAT_SECS));
    beat.tick().await;
    let mut last_seen = now_secs();

    loop {
        tokio::select! {
            _ = &mut auth_deadline, if conn.session.is_none() => return Some((close::AUTH, "authentication timed out")),
            incoming = socket.recv() => {
                let Some(Ok(frame)) = incoming else { return None };
                last_seen = now_secs();
                let text = match frame {
                    Message::Text(t) => t,
                    Message::Close(_) => return None,
                    Message::Ping(_) | Message::Pong(_) => continue,
                    Message::Binary(_) => return Some((close::PROTOCOL, "binary messages are not supported")),
                };
                if !rate.allow(now_secs()) {
                    return Some((close::RATE, "too many messages"));
                }
                let msg = match ch::parse(text.as_str()) {
                    Ok(m) => m,
                    Err(e) => {
                        if !send(socket, &error_msg("invalid", &e.to_string(), None)).await { return None }
                        continue;
                    }
                };
                if conn.session.is_none() && !matches!(msg, ClientMessage::Auth { .. } | ClientMessage::Ping {}) {
                    return Some((close::AUTH, "authenticate first"));
                }
                let (flow, replies) = match conn.handle(msg).await {
                    Ok(r) => r,
                    Err(e) => (Flow::Continue, vec![error_msg("error", &message_of(&e), None)]),
                };
                for r in &replies {
                    if !send(socket, r).await { return None }
                }
                if let Flow::Close(code, text) = flow {
                    return Some((code, text));
                }
            }
            event = events.recv() => match event {
                Ok(event) => {
                    for m in conn.deliver_event(&event).await {
                        if !send(socket, &m).await { return None }
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    if !send(socket, &json!({ "type": "resync" })).await { return None }
                }
                Err(RecvError::Closed) => return None,
            },
            env = channels.recv() => match env {
                Ok(env) => {
                    if let Some(m) = conn.deliver_envelope(&env)
                        && !send(socket, &m).await
                    {
                        return None;
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    if !send(socket, &json!({ "type": "resync" })).await { return None }
                }
                Err(RecvError::Closed) => return None,
            },
            _ = ping.tick() => {
                if now_secs().saturating_sub(last_seen) > ch::IDLE_SECS {
                    return Some((close::IDLE, "connection idle"));
                }
                if tokio::time::timeout(SEND_TIMEOUT, socket.send(Message::Ping(Vec::new().into()))).await.map_or(true, |r| r.is_err()) {
                    return None;
                }
            }
            _ = recheck.tick(), if conn.session.is_some() => match conn.recheck().await {
                Ok(notices) => {
                    for n in &notices {
                        if !send(socket, n).await { return None }
                    }
                }
                Err(e) => {
                    // The connection closes either way.
                    let _sent = send(socket, &json!({ "type": "auth", "status": "ended", "error": message_of(&e) })).await;
                    return Some((close::SESSION_ENDED, "session ended"));
                }
            },
            _ = beat.tick(), if !conn.tracked.is_empty() => {
                for channel in conn.tracked.keys().cloned().collect::<Vec<_>>() {
                    if let Err(e) = conn.beat(&channel).await {
                        tracing::warn!(error = %e, "presence unavailable");
                    }
                }
            }
        }
    }
}
