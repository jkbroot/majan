//! SQL identifiers that are safe by construction.
//!
//! Collections and fields are created at runtime, so their names end up inside
//! SQL text (identifiers cannot be bound as parameters). An [`Ident`] can only
//! exist if its name passed [`Ident::parse`], and the dialect always quotes it.
//! Two independent defences: a strict allowlist and quoting.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};

/// Prefix of every system table. User collections may not use it.
pub const SYSTEM_PREFIX: &str = "majan_";

const MAX_LEN: usize = 63; // PostgreSQL's NAMEDATALEN - 1

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct Ident(String);

impl Ident {
    /// Accepts `^[a-z_][a-z0-9_]*$`, at most 63 bytes.
    pub fn parse(name: &str) -> CoreResult<Self> {
        let valid = !name.is_empty()
            && name.len() <= MAX_LEN
            && name
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_lowercase() || (i > 0 && b.is_ascii_digit()));
        if valid {
            Ok(Self(name.to_owned()))
        } else {
            Err(CoreError::InvalidIdentifier(name.to_owned()))
        }
    }

    /// Like [`Ident::parse`] but also rejects system names, for anything a user creates.
    pub fn parse_user(name: &str) -> CoreResult<Self> {
        let ident = Self::parse(name)?;
        if ident.0.starts_with(SYSTEM_PREFIX) || RESERVED.contains(&ident.0.as_str()) {
            return Err(CoreError::ReservedIdentifier(name.to_owned()));
        }
        Ok(ident)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Names that would collide with framework tables or SQL keywords we rely on.
const RESERVED: &[&str] = &[
    "users",
    "jobs",
    "failed_jobs",
    "job_batches",
    "cache",
    "cache_locks",
    "sessions",
    "migrations",
    "password_reset_tokens",
    "select",
    "from",
    "where",
    "table",
    "user",
    "order",
    "group",
];

impl<'de> Deserialize<'de> for Ident {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ident::parse(&s).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for Ident {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_snake_case() {
        assert!(Ident::parse("blog_posts").is_ok());
        assert!(Ident::parse("_x1").is_ok());
    }

    #[test]
    fn rejects_injection_attempts() {
        for bad in [
            "",
            "Posts",
            "1abc",
            "a b",
            "a;drop table x",
            "a\"b",
            "é",
            &"a".repeat(64),
        ] {
            assert!(Ident::parse(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn user_names_cannot_shadow_system_tables() {
        assert_eq!(
            Ident::parse_user("majan_admins"),
            Err(CoreError::ReservedIdentifier("majan_admins".into()))
        );
        assert!(Ident::parse_user("users").is_err());
        assert!(Ident::parse_user("products").is_ok());
    }
}
