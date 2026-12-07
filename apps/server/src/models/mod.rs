//! Two separate identities, two separate tables:
//! - [`Admin`]: panel (back-office) users, table `majan_admins`
//! - [`User`]:  application end users, table `users`
//!
//! They never share credentials, tokens or roles.
mod admin;
mod user;

pub use admin::Admin;
pub use user::{User, UserFactory};
