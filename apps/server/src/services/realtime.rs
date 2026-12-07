//! Realtime change events.
//!
//! Writes publish small events on a Redis channel, so every process (API
//! servers, the scheduler running flows) reaches every connected client. Each
//! process keeps one subscription and fans events out to its connections.
//!
//! Events carry references, never data: a client that hears "items of
//! `orders` changed" refetches through the normal API, which applies its
//! permissions. Each connection also filters events by what its principal may
//! read, and row keys are withheld when the read rule has a row filter.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use majan_core::permission::{Action, Principal};
use laravel::redis;
use laravel::stream::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use super::access::Access;

/// The Redis channel of data events. Pub/sub channels are shared by the
/// whole Redis server, whatever the database number, so the name carries an
/// id derived from `APP_KEY`: another install or a database branch on the
/// same Redis never receives these events.
pub fn channel() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| format!("majan:{}:events", super::sockets::install()))
}
/// Keys per event; bigger batches are sent without keys.
const MAX_KEYS: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Items of a collection were created, updated or deleted.
    Items {
        collection: String,
        action: Action,
        keys: Vec<i64>,
        /// Shared installs: the tenant whose rows changed (`None` = unknown, sent to all).
        #[serde(default)]
        tenant: Option<i64>,
    },
    /// New notifications for these admins.
    Notification { admins: Vec<i64> },
    /// The data model changed (collections or fields).
    Schema { collection: Option<String> },
    /// Comments of an item changed (panel admins only).
    Comments {
        collection: String,
        item: i64,
        #[serde(default)]
        tenant: Option<i64>,
    },
    /// Someone opened, left or moved to another field of an item.
    Presence {
        collection: String,
        item: i64,
        #[serde(default)]
        tenant: Option<i64>,
    },
}

/// Publishes an event. Realtime is best effort: a failure is logged and never
/// fails the write that caused it.
pub async fn publish(event: Event) {
    let result = match redis::default_connection() {
        Ok(conn) => conn.publish(channel(), &event).await.map(|_| ()),
        Err(e) => Err(e),
    };
    if let Err(e) = result {
        tracing::warn!(error = %e, "could not publish realtime event");
    }
}

pub async fn items_changed(collection: &str, action: Action, keys: Vec<i64>) {
    let keys = if keys.len() > MAX_KEYS { vec![] } else { keys };
    publish(Event::Items { collection: collection.to_owned(), action, keys, tenant: super::tenancy::current_tenant() }).await;
}

// ---- fan-out ------------------------------------------------------------------

static BUS: OnceLock<broadcast::Sender<Event>> = OnceLock::new();

/// A receiver of every event, starting this process's Redis subscription on
/// first use. The subscription reconnects on its own after a lost connection.
pub fn receiver() -> broadcast::Receiver<Event> {
    BUS.get_or_init(|| {
        let (tx, _) = broadcast::channel(1024);
        let sender = tx.clone();
        // Runs for the life of the process; it needs the application context
        // (Redis manager), which `laravel::task::spawn` carries over. It reads
        // nothing else from the request that started it.
        drop(laravel::task::spawn(async move {
            loop {
                match redis::default_connection() {
                    Ok(conn) => match conn.subscribe(channel()).await {
                        Ok(mut messages) => {
                            while let Some(msg) = messages.next().await {
                                match msg.json::<Event>() {
                                    // No receivers is fine: nobody is connected.
                                    Ok(event) => drop(sender.send(event)),
                                    Err(e) => tracing::warn!(error = %e, "ignoring malformed realtime event"),
                                }
                            }
                        }
                        Err(e) => tracing::warn!(error = %e, "realtime subscription failed"),
                    },
                    Err(e) => tracing::warn!(error = %e, "realtime has no Redis connection"),
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }));
        tx
    })
    .subscribe()
}

// ---- connection limits ----------------------------------------------------------

static OPEN: AtomicUsize = AtomicUsize::new(0);

/// Open realtime connections of this process.
pub fn open_connections() -> usize {
    OPEN.load(Ordering::Relaxed)
}

/// Counts an open connection; dropping it releases the slot.
pub struct Slot;

impl Slot {
    pub fn acquire() -> Option<Slot> {
        let max = std::env::var("MAJAN_REALTIME_MAX_CONNECTIONS").ok().and_then(|v| v.parse().ok()).unwrap_or(2_000usize);
        let prev = OPEN.fetch_add(1, Ordering::SeqCst);
        if prev >= max {
            OPEN.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(Slot)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::SeqCst);
    }
}

// ---- per-connection filtering -----------------------------------------------------

/// What one connection may hear, fixed when it connects. Connections are
/// short-lived (see the handler), so permission changes apply on reconnect.
#[derive(Debug, Clone, Default)]
pub struct Audience {
    /// Panel admin id: receives its notifications and schema events.
    pub admin_id: Option<i64>,
    /// Reads everything (super admin or admin_access policy).
    pub full: bool,
    /// Readable collections; `true` when every read rule has a row filter.
    pub readable: BTreeMap<String, bool>,
    /// Shared installs: only this tenant's events (`None` = platform, all).
    pub tenant: Option<i64>,
}

impl Audience {
    pub fn new(principal: &Principal, access: &Access, tenant: Option<i64>) -> Self {
        let admin_id = match principal {
            Principal::Admin { id, .. } => Some(*id),
            _ => None,
        };
        let mut readable: BTreeMap<String, bool> = BTreeMap::new();
        for r in access.rules.iter().filter(|r| r.action == Action::Read && (r.role == "*" || r.role == principal.role())) {
            let filtered = r.filter.as_ref().is_some_and(|f| !f.is_null() && f.as_object().is_none_or(|o| !o.is_empty()));
            let entry = readable.entry(r.collection.clone()).or_insert(true);
            *entry = *entry && filtered;
        }
        Audience { admin_id, full: access.full, readable, tenant }
    }

    /// Comments and presence: panel admins of the tenant who can read the
    /// collection; row-filtered readers learn the collection, not the item.
    fn item_view(&self, name: &'static str, collection: &str, item: i64, tenant: Option<i64>) -> Option<(&'static str, Value)> {
        self.admin_id?;
        if let (Some(event_tenant), Some(mine)) = (tenant, self.tenant)
            && event_tenant != mine
        {
            return None;
        }
        let item = if self.full {
            Some(item)
        } else {
            match self.readable.get(collection)? {
                true => None,
                false => Some(item),
            }
        };
        Some((name, json!({ "collection": collection, "item": item })))
    }

    /// The event as this connection should see it, or `None` to skip it.
    pub fn view(&self, event: &Event) -> Option<(&'static str, Value)> {
        match event {
            Event::Items { collection, action, keys, tenant } => {
                if let (Some(event_tenant), Some(mine)) = (tenant, self.tenant)
                    && *event_tenant != mine
                {
                    return None;
                }
                let keys = if self.full {
                    keys.clone()
                } else {
                    match self.readable.get(collection) {
                        None => return None,
                        // Row-filtered readers learn that something changed, not which rows.
                        Some(true) => vec![],
                        Some(false) => keys.clone(),
                    }
                };
                Some(("items", json!({ "collection": collection, "action": action, "keys": keys })))
            }
            Event::Notification { admins } => self.admin_id.filter(|id| admins.contains(id)).map(|_| ("notification", json!({}))),
            Event::Schema { collection } => self.admin_id.map(|_| ("schema", json!({ "collection": collection }))),
            Event::Comments { collection, item, tenant } => self.item_view("comments", collection, *item, *tenant),
            Event::Presence { collection, item, tenant } => self.item_view("presence", collection, *item, *tenant),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use majan_core::permission::Rule;

    fn rule(collection: &str, action: Action, filter: Option<Value>) -> Rule {
        serde_json::from_value(json!({ "collection": collection, "action": action, "filter": filter })).unwrap()
    }

    fn items(c: &str) -> Event {
        Event::Items { collection: c.into(), action: Action::Update, keys: vec![7], tenant: None }
    }

    #[test]
    fn readers_only_hear_collections_they_can_read() {
        let p = Principal::AppUser { id: 5, role: "customer".into() };
        let access = Access {
            rules: vec![
                rule("posts", Action::Read, None),
                rule("orders", Action::Read, Some(json!({ "user_id": { "_eq": "$CURRENT_USER" } }))),
                rule("secrets", Action::Update, None),
            ],
            ..Default::default()
        };
        let a = Audience::new(&p, &access, None);
        assert_eq!(a.view(&items("posts")).unwrap().1["keys"], json!([7]));
        assert_eq!(a.view(&items("orders")).unwrap().1["keys"], json!([]));
        assert!(a.view(&items("secrets")).is_none());
        assert!(a.view(&items("other")).is_none());
        assert!(a.view(&Event::Notification { admins: vec![5] }).is_none());
        assert!(a.view(&Event::Schema { collection: None }).is_none());
    }

    #[test]
    fn an_unfiltered_rule_wins_over_a_filtered_one() {
        let p = Principal::Public;
        let access = Access { rules: vec![rule("posts", Action::Read, Some(json!({ "status": { "_eq": "published" } }))), rule("posts", Action::Read, None)], ..Default::default() };
        assert_eq!(Audience::new(&p, &access, None).view(&items("posts")).unwrap().1["keys"], json!([7]));
    }

    #[test]
    fn admins_get_their_own_notifications_only() {
        let p = Principal::Admin { id: 3, role: "editor".into(), super_admin: false };
        let a = Audience::new(&p, &Access::default(), None);
        assert!(a.view(&Event::Notification { admins: vec![3, 9] }).is_some());
        assert!(a.view(&Event::Notification { admins: vec![9] }).is_none());
        assert!(a.view(&Event::Schema { collection: None }).is_some());
        assert!(a.view(&items("posts")).is_none());
        let full = Audience::new(&p, &Access { full: true, ..Default::default() }, None);
        assert_eq!(full.view(&items("anything")).unwrap().1["keys"], json!([7]));
    }

    #[test]
    fn events_round_trip_through_json() {
        let e = Event::Items { collection: "posts".into(), action: Action::Delete, keys: vec![1, 2], tenant: Some(4) };
        let text = serde_json::to_string(&e).unwrap();
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), e);
    }

    #[test]
    fn tenants_only_hear_their_own_changes() {
        let p = Principal::Admin { id: 1, role: "admin".into(), super_admin: true };
        let mut a = Audience::new(&p, &Access { full: true, ..Default::default() }, None);
        a.tenant = Some(2);
        let mine = Event::Items { collection: "posts".into(), action: Action::Create, keys: vec![1], tenant: Some(2) };
        let theirs = Event::Items { collection: "posts".into(), action: Action::Create, keys: vec![1], tenant: Some(3) };
        assert!(a.view(&mine).is_some());
        assert!(a.view(&theirs).is_none());
        a.tenant = None;
        assert!(a.view(&theirs).is_some(), "platform audiences hear every tenant");
    }

    #[test]
    fn comments_and_presence_reach_readers_of_the_item_only() {
        let ev = |t: Option<i64>| Event::Comments { collection: "orders".into(), item: 7, tenant: t };
        let admin = Principal::Admin { id: 3, role: "editor".into(), super_admin: false };
        let plain = Access { rules: vec![rule("orders", Action::Read, None)], ..Default::default() };
        let filtered = Access { rules: vec![rule("orders", Action::Read, Some(json!({ "owner": { "_eq": "$CURRENT_USER" } })))], ..Default::default() };
        assert_eq!(Audience::new(&admin, &plain, None).view(&ev(None)).unwrap().1["item"], json!(7));
        assert_eq!(Audience::new(&admin, &filtered, None).view(&ev(None)).unwrap().1["item"], Value::Null, "row-filtered readers do not learn the item");
        assert!(Audience::new(&admin, &Access::default(), None).view(&ev(None)).is_none(), "no read, no event");
        let user = Principal::AppUser { id: 3, role: "editor".into() };
        assert!(Audience::new(&user, &plain, None).view(&ev(None)).is_none(), "app users never hear them");
        let mut a = Audience::new(&admin, &plain, None);
        a.tenant = Some(2);
        assert!(a.view(&ev(Some(3))).is_none(), "another tenant");
        assert!(a.view(&ev(Some(2))).is_some());
        let p = Event::Presence { collection: "orders".into(), item: 7, tenant: Some(2) };
        assert_eq!(a.view(&p).unwrap().0, "presence");
    }

}
