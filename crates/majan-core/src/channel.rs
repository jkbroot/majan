//! WebSocket channels: broadcast and presence between clients, without a
//! database write.
//!
//! A channel is a dotted name (`room.42`, `game.lobby`). Policies grant
//! channels by pattern (`ChannelGrant`): `read` lets a connection join (hear
//! broadcasts and see who is present), `publish` lets it broadcast and share a
//! presence state. Patterns are deny by default: a channel no grant matches
//! cannot be joined. Channels never cross tenants (the server keys every
//! channel by the connection's tenant).
//!
//! Pattern segments are literal names, `{user}` (the connection's own user
//! id, so `inbox.{user}` is private to each user) or a final `*` (one or more
//! further segments).
//!
//! This module also parses the client messages of the WebSocket protocol and
//! holds its limits.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};

/// Largest client message (one WebSocket message), in bytes.
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;
/// Largest broadcast payload, serialized.
pub const MAX_PAYLOAD_BYTES: usize = 8 * 1024;
/// Largest presence state, serialized.
pub const MAX_STATE_BYTES: usize = 1024;
/// Subscriptions per connection.
pub const MAX_SUBSCRIPTIONS: usize = 50;
/// Subscriptions with a filter (each costs a read per matching change).
pub const MAX_FILTERED_SUBSCRIPTIONS: usize = 5;
/// Joined channels per connection.
pub const MAX_CHANNELS: usize = 20;
/// Members listed when joining a channel.
pub const MAX_PRESENCE_LIST: usize = 200;
/// Client messages per `RATE_WINDOW_SECS`.
pub const RATE_MESSAGES: u32 = 100;
pub const RATE_WINDOW_SECS: u64 = 10;
/// Seconds to authenticate after connecting.
pub const AUTH_DEADLINE_SECS: u64 = 10;
/// Seconds between server pings; a connection silent for `IDLE_SECS` is closed.
pub const PING_SECS: u64 = 30;
pub const IDLE_SECS: u64 = 75;
/// Seconds between re-checks of the token, the account and its access.
pub const RECHECK_SECS: u64 = 300;
/// Presence entries are refreshed every `PRESENCE_BEAT_SECS` and dropped
/// when older than `PRESENCE_TTL_SECS`.
pub const PRESENCE_BEAT_SECS: u64 = 20;
pub const PRESENCE_TTL_SECS: i64 = 60;

const MAX_NAME: usize = 100;
const MAX_SEGMENTS: usize = 8;
const MAX_GRANTS: usize = 100;

/// Close codes sent by the server.
pub mod close {
    /// Not authenticated in time, or the token was refused.
    pub const AUTH: u16 = 4401;
    /// The session ended (revoked token, disabled account, lost access).
    pub const SESSION_ENDED: u16 = 4403;
    /// Too many messages.
    pub const RATE: u16 = 4429;
    /// A malformed or unknown message.
    pub const PROTOCOL: u16 = 4400;
    /// Silent for too long.
    pub const IDLE: u16 = 4408;
}

/// Channels a policy grants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelGrant {
    pub pattern: String,
    /// Join: hear broadcasts and see presence.
    #[serde(default)]
    pub read: bool,
    /// Broadcast and share a presence state.
    #[serde(default)]
    pub publish: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Read,
    Publish,
}

fn segment_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A concrete channel name: dotted segments of letters, digits, `_` and `-`.
pub fn check_name(name: &str) -> CoreResult<()> {
    let segments: Vec<&str> = name.split('.').collect();
    if name.len() > MAX_NAME
        || segments.len() > MAX_SEGMENTS
        || !segments.iter().all(|s| segment_ok(s))
    {
        return Err(CoreError::InvalidConfig(format!(
            "`{}` is not a channel name (dotted segments of letters, digits, `_` and `-`)",
            name.chars().take(MAX_NAME).collect::<String>()
        )));
    }
    Ok(())
}

/// A grant pattern: like a name, with `{user}` segments and a final `*`.
pub fn check_pattern(pattern: &str) -> CoreResult<()> {
    let segments: Vec<&str> = pattern.split('.').collect();
    let ok = pattern.len() <= MAX_NAME
        && segments.len() <= MAX_SEGMENTS
        && segments.iter().enumerate().all(|(i, s)| {
            segment_ok(s) || *s == "{user}" || (*s == "*" && i == segments.len() - 1)
        });
    if !ok {
        return Err(CoreError::InvalidConfig(format!(
            "`{}` is not a channel pattern (segments, `{{user}}`, and a final `*`)",
            pattern.chars().take(MAX_NAME).collect::<String>()
        )));
    }
    Ok(())
}

pub fn check_grants(grants: &[ChannelGrant]) -> CoreResult<()> {
    if grants.len() > MAX_GRANTS {
        return Err(CoreError::InvalidConfig("too many channel grants".into()));
    }
    for g in grants {
        check_pattern(&g.pattern)?;
        if !g.read && !g.publish {
            return Err(CoreError::InvalidConfig(format!(
                "channel grant `{}` grants nothing",
                g.pattern
            )));
        }
    }
    Ok(())
}

/// Whether `pattern` covers `name` for a connection of user `user`.
pub fn matches(pattern: &str, name: &str, user: Option<i64>) -> bool {
    let pat: Vec<&str> = pattern.split('.').collect();
    let seg: Vec<&str> = name.split('.').collect();
    let user = user.map(|u| u.to_string());
    for (i, p) in pat.iter().enumerate() {
        if *p == "*" && i == pat.len() - 1 {
            return seg.len() > i;
        }
        let Some(s) = seg.get(i) else { return false };
        let ok = match *p {
            "{user}" => user.as_deref() == Some(*s),
            lit => lit == *s,
        };
        if !ok {
            return false;
        }
    }
    pat.len() == seg.len()
}

/// Whether `grants` allow `op` on channel `name`. `full` (super admins and
/// `admin_access` policies) allows every channel.
pub fn allowed(full: bool, grants: &[ChannelGrant], name: &str, user: Option<i64>, op: Op) -> bool {
    if check_name(name).is_err() {
        return false;
    }
    full || grants.iter().any(|g| {
        let has = match op {
            Op::Read => g.read,
            Op::Publish => g.publish,
        };
        has && matches(&g.pattern, name, user)
    })
}

// ---- protocol -------------------------------------------------------------------

/// A message from the client.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientMessage {
    /// First message: the bearer token (none = public role on app sockets)
    /// and, where the tenant comes from a header, the tenant slug.
    Auth {
        #[serde(default)]
        access_token: Option<String>,
        #[serde(default)]
        tenant: Option<String>,
    },
    Ping {},
    /// Item changes of `collection` (every event the connection may hear when
    /// absent), narrowed by `filter` (needs `collection`).
    Subscribe {
        uid: String,
        #[serde(default)]
        collection: Option<String>,
        #[serde(default)]
        filter: Option<Value>,
    },
    Unsubscribe {
        uid: String,
    },
    Join {
        channel: String,
    },
    Leave {
        channel: String,
    },
    Broadcast {
        channel: String,
        event: String,
        #[serde(default)]
        payload: Value,
    },
    /// Shares (or with `null`, clears) this connection's state in a channel.
    Presence {
        channel: String,
        #[serde(default)]
        state: Value,
    },
}

fn uid_ok(uid: &str) -> bool {
    !uid.is_empty() && uid.len() <= 64 && uid.bytes().all(|b| b.is_ascii_graphic())
}

/// Event names of broadcasts: 1-64 of letters, digits, `_ . : -`.
pub fn event_ok(event: &str) -> bool {
    !event.is_empty()
        && event.len() <= 64
        && event
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// Parses and checks one client message (shape and sizes; permissions are
/// the server's).
pub fn parse(raw: &str) -> CoreResult<ClientMessage> {
    if raw.len() > MAX_MESSAGE_BYTES {
        return Err(CoreError::InvalidConfig("message too large".into()));
    }
    let msg: ClientMessage = serde_json::from_str(raw)
        .map_err(|e| CoreError::InvalidConfig(format!("unreadable message: {e}")))?;
    match &msg {
        ClientMessage::Auth {
            access_token,
            tenant,
        } => {
            if access_token
                .as_ref()
                .is_some_and(|t| t.is_empty() || t.len() > 4096)
            {
                return Err(CoreError::InvalidConfig("invalid access_token".into()));
            }
            if tenant
                .as_ref()
                .is_some_and(|t| t.is_empty() || t.len() > 100)
            {
                return Err(CoreError::InvalidConfig("invalid tenant".into()));
            }
        }
        ClientMessage::Subscribe {
            uid,
            collection,
            filter,
        } => {
            if !uid_ok(uid) {
                return Err(CoreError::InvalidConfig(
                    "uid must be 1-64 visible characters".into(),
                ));
            }
            if filter.is_some() && collection.is_none() {
                return Err(CoreError::InvalidConfig(
                    "a filter needs a collection".into(),
                ));
            }
            if let Some(c) = collection {
                crate::ident::Ident::parse(c)?;
            }
            if let Some(f) = filter {
                crate::filter::Filter::parse(f)?;
            }
        }
        ClientMessage::Unsubscribe { uid } if !uid_ok(uid) => {
            return Err(CoreError::InvalidConfig(
                "uid must be 1-64 visible characters".into(),
            ));
        }
        ClientMessage::Join { channel } | ClientMessage::Leave { channel } => check_name(channel)?,
        ClientMessage::Broadcast {
            channel,
            event,
            payload,
        } => {
            check_name(channel)?;
            if !event_ok(event) {
                return Err(CoreError::InvalidConfig(
                    "event must be 1-64 of letters, digits, `_ . : -`".into(),
                ));
            }
            if payload.to_string().len() > MAX_PAYLOAD_BYTES {
                return Err(CoreError::InvalidConfig("payload too large".into()));
            }
        }
        ClientMessage::Presence { channel, state } => {
            check_name(channel)?;
            if state.to_string().len() > MAX_STATE_BYTES {
                return Err(CoreError::InvalidConfig("presence state too large".into()));
            }
        }
        _ => {}
    }
    Ok(msg)
}

/// Fixed-window message limit for one connection.
#[derive(Debug, Clone)]
pub struct RateLimit {
    window_start: u64,
    count: u32,
}

impl RateLimit {
    pub fn new(now: u64) -> Self {
        RateLimit {
            window_start: now,
            count: 0,
        }
    }

    /// Counts a message at `now` (seconds); `false` once over the limit.
    pub fn allow(&mut self, now: u64) -> bool {
        if now >= self.window_start + RATE_WINDOW_SECS {
            self.window_start = now;
            self.count = 0;
        }
        self.count += 1;
        self.count <= RATE_MESSAGES
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn grant(p: &str, read: bool, publish: bool) -> ChannelGrant {
        ChannelGrant {
            pattern: p.into(),
            read,
            publish,
        }
    }

    #[test]
    fn names_and_patterns() {
        assert!(check_name("room.42").is_ok());
        assert!(check_name("game-lobby").is_ok());
        assert!(check_name("").is_err());
        assert!(check_name("room..1").is_err());
        assert!(check_name("room.*").is_err());
        assert!(check_name("room.{user}").is_err());
        assert!(check_name("a b").is_err());
        assert!(check_name("a.".repeat(9).trim_end_matches('.')).is_err());
        assert!(check_pattern("room.*").is_ok());
        assert!(check_pattern("inbox.{user}").is_ok());
        assert!(check_pattern("*.room").is_err());
        assert!(check_pattern("room.{id}").is_err());
        assert!(check_grants(&[grant("room.*", false, false)]).is_err());
    }

    #[test]
    fn matching() {
        assert!(matches("room.*", "room.1", None));
        assert!(matches("room.*", "room.1.chat", None));
        assert!(!matches("room.*", "room", None));
        assert!(!matches("room.*", "rooms.1", None));
        assert!(matches("lobby", "lobby", None));
        assert!(!matches("lobby", "lobby.x", None));
        assert!(matches("inbox.{user}", "inbox.7", Some(7)));
        assert!(!matches("inbox.{user}", "inbox.8", Some(7)));
        assert!(!matches("inbox.{user}", "inbox.7", None));
        assert!(matches("*", "anything.at.all", None));
    }

    #[test]
    fn grants_are_deny_by_default() {
        let g = vec![
            grant("room.*", true, false),
            grant("chat.{user}", true, true),
        ];
        assert!(allowed(false, &g, "room.1", Some(1), Op::Read));
        assert!(!allowed(false, &g, "room.1", Some(1), Op::Publish));
        assert!(allowed(false, &g, "chat.1", Some(1), Op::Publish));
        assert!(!allowed(false, &g, "chat.2", Some(1), Op::Read));
        assert!(!allowed(false, &[], "room.1", Some(1), Op::Read));
        assert!(allowed(true, &[], "room.1", None, Op::Publish));
        // A full grant still needs a valid name.
        assert!(!allowed(true, &[], "room.*", None, Op::Read));
    }

    #[test]
    fn parsing_checks_shapes_and_sizes() {
        assert_eq!(
            parse(r#"{"type":"auth","access_token":"t"}"#).unwrap(),
            ClientMessage::Auth {
                access_token: Some("t".into()),
                tenant: None
            }
        );
        assert!(parse(r#"{"type":"auth","access_token":""}"#).is_err());
        assert!(parse(r#"{"type":"nope"}"#).is_err());
        assert!(parse(r#"{"type":"ping","extra":1}"#).is_err());
        assert!(parse(r#"{"type":"subscribe","uid":"a","filter":{"x":{"_eq":1}}}"#).is_err());
        assert!(parse(r#"{"type":"subscribe","uid":"a","collection":"bad name"}"#).is_err());
        assert!(parse(r#"{"type":"subscribe","uid":"","collection":"posts"}"#).is_err());
        assert!(parse(r#"{"type":"subscribe","uid":"a","collection":"posts","filter":{"status":{"_eq":"x"}}}"#).is_ok());
        assert!(
            parse(r#"{"type":"broadcast","channel":"room.1","event":"bad event","payload":{}}"#)
                .is_err()
        );
        let big = json!({ "type": "broadcast", "channel": "room.1", "event": "e", "payload": "x".repeat(MAX_PAYLOAD_BYTES) });
        assert!(parse(&big.to_string()).is_err());
        let state = json!({ "type": "presence", "channel": "room.1", "state": { "n": "x".repeat(MAX_STATE_BYTES) } });
        assert!(parse(&state.to_string()).is_err());
        assert!(parse(&"x".repeat(MAX_MESSAGE_BYTES + 1)).is_err());
    }

    #[test]
    fn rate_limit_windows() {
        let mut r = RateLimit::new(100);
        for _ in 0..RATE_MESSAGES {
            assert!(r.allow(100));
        }
        assert!(!r.allow(105));
        assert!(r.allow(100 + RATE_WINDOW_SECS));
    }
}
