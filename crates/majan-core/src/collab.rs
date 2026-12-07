//! Collaboration on items: comments with mentions, and presence (who has the
//! item open, and which field they are editing).
//!
//! Comments and presence belong to one item of one collection in one tenant;
//! who may see them is the item's read scope, decided by `DataService`.
//! Presence is advisory: it warns, it never locks a field.

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};

/// Characters in one comment.
pub const MAX_BODY: usize = 5_000;
/// Admins mentioned by one comment.
pub const MAX_MENTIONS: usize = 10;
/// A presence entry without a heartbeat for this long is gone.
pub const PRESENCE_TTL_SECS: i64 = 45;
/// Viewers listed for one item.
pub const MAX_VIEWERS: usize = 50;

/// A comment body as stored: trimmed, not empty, bounded, and free of
/// control characters other than line breaks and tabs.
pub fn check_body(raw: &str) -> CoreResult<String> {
    let body = raw.replace("\r\n", "\n").replace('\r', "\n");
    let body = body.trim();
    if body.is_empty() {
        return Err(CoreError::InvalidValue {
            field: "body".into(),
            reason: "a comment cannot be empty".into(),
        });
    }
    if body.chars().count() > MAX_BODY {
        return Err(CoreError::InvalidValue {
            field: "body".into(),
            reason: format!("a comment holds at most {MAX_BODY} characters"),
        });
    }
    if body
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(CoreError::InvalidValue {
            field: "body".into(),
            reason: "a comment cannot hold control characters".into(),
        });
    }
    Ok(body.to_owned())
}

/// Mentioned admins: distinct, never the author, at most [`MAX_MENTIONS`].
pub fn mentions(ids: &[i64], author: i64) -> CoreResult<Vec<i64>> {
    let mut out: Vec<i64> = Vec::new();
    for &id in ids {
        if id > 0 && id != author && !out.contains(&id) {
            out.push(id);
        }
    }
    if out.len() > MAX_MENTIONS {
        return Err(CoreError::InvalidValue {
            field: "mentions".into(),
            reason: format!("a comment mentions at most {MAX_MENTIONS} people"),
        });
    }
    Ok(out)
}

/// One admin on an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Presence {
    pub admin: i64,
    pub name: String,
    /// The field being edited, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Unix seconds of the last heartbeat.
    pub at: i64,
}

/// The Redis hash of an item's presence. `collection` is a catalog name and
/// `item` a row id, so the key holds nothing from the request body.
pub fn presence_key(tenant: Option<i64>, collection: &str, item: i64) -> String {
    match tenant {
        Some(t) => format!("majan:presence:t{t}:{collection}:{item}"),
        None => format!("majan:presence:p:{collection}:{item}"),
    }
}

/// Splits stored entries into live ones (oldest heartbeat first) and the
/// admins whose entries expired or no longer parse.
pub fn live(
    entries: impl IntoIterator<Item = (String, String)>,
    now: i64,
) -> (Vec<Presence>, Vec<String>) {
    let mut alive = Vec::new();
    let mut stale = Vec::new();
    for (k, v) in entries {
        match serde_json::from_str::<Presence>(&v) {
            Ok(p) if p.admin.to_string() == k && now - p.at <= PRESENCE_TTL_SECS => alive.push(p),
            _ => stale.push(k),
        }
    }
    alive.sort_by_key(|p| (p.at, p.admin));
    alive.truncate(MAX_VIEWERS);
    (alive, stale)
}

/// Whether a heartbeat changes what others see (so it is worth an event):
/// a newcomer, or a different field.
pub fn changed(before: Option<&Presence>, after: &Presence) -> bool {
    before.is_none_or(|b| b.field != after.field)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies() {
        assert_eq!(check_body("  hello\r\nworld \t ").unwrap(), "hello\nworld");
        assert!(check_body("   \n ").is_err());
        assert!(check_body(&"x".repeat(MAX_BODY + 1)).is_err());
        assert!(
            check_body(&"ب".repeat(MAX_BODY)).is_ok(),
            "counted in characters, not bytes"
        );
        assert!(check_body("a\u{0}b").is_err());
        assert!(check_body("a\u{1b}[31mb").is_err());
        assert_eq!(check_body("سطر\tو\nسطر").unwrap(), "سطر\tو\nسطر");
    }

    #[test]
    fn mention_lists() {
        assert_eq!(mentions(&[3, 3, 7, 1, -2, 0], 1).unwrap(), vec![3, 7]);
        assert!(mentions(&(1..=12).collect::<Vec<_>>(), 99).is_err());
        assert_eq!(
            mentions(&(1..=11).collect::<Vec<_>>(), 5).unwrap().len(),
            10,
            "the author does not count"
        );
    }

    #[test]
    fn presence_entries() {
        let p = |admin: i64, field: Option<&str>, at: i64| Presence {
            admin,
            name: format!("a{admin}"),
            field: field.map(Into::into),
            at,
        };
        let raw = |p: &Presence| (p.admin.to_string(), serde_json::to_string(p).unwrap());
        let now = 1_000;
        let (alive, stale) = live(
            vec![
                raw(&p(1, Some("title"), now - 5)),
                raw(&p(2, None, now - PRESENCE_TTL_SECS - 1)),
                ("3".into(), "not json".into()),
                // An entry stored under another admin's key is not trusted.
                ("4".into(), serde_json::to_string(&p(5, None, now)).unwrap()),
                raw(&p(6, None, now - 30)),
            ],
            now,
        );
        assert_eq!(
            alive.iter().map(|x| x.admin).collect::<Vec<_>>(),
            vec![6, 1]
        );
        let mut stale = stale;
        stale.sort();
        assert_eq!(stale, vec!["2", "3", "4"]);
        assert!(changed(None, &p(1, None, now)));
        assert!(changed(Some(&p(1, None, now)), &p(1, Some("x"), now)));
        assert!(!changed(
            Some(&p(1, Some("x"), now - 20)),
            &p(1, Some("x"), now)
        ));
        assert_eq!(
            presence_key(Some(4), "posts", 9),
            "majan:presence:t4:posts:9"
        );
        assert_eq!(presence_key(None, "posts", 9), "majan:presence:p:posts:9");
    }
}
