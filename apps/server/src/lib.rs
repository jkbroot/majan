//! Majan server: the HTTP/infrastructure layer.
//!
//! Layering (dependencies point inwards only):
//!
//! ```text
//! routes → http::handlers → services (use-cases) → majan_core (domain)
//!                         ↘ infra adapters (SQLx engine) implement majan_core::ports
//! ```
//!
//! Everything that imports `laravel::` lives in this crate, so a framework
//! upgrade is contained here.

mod app;
pub mod config;
mod console;
pub mod http;
pub mod models;
pub mod routes;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod services;
pub mod testing;

pub use app::{configure, create};
