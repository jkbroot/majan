//! # majan-core
//!
//! The framework-independent heart of Majan. Nothing in this crate knows about
//! HTTP, Laravel for Rust, or a concrete database driver. The web layer
//! (`apps/server`) depends on this crate, never the other way around
//! (Dependency Inversion). Upgrading Laravel for Rust therefore never touches
//! the business rules that live here.
//!
//! Modules:
//! - [`ident`]       validated SQL identifiers (the first line of defence against injection)
//! - [`schema`]      collections, fields and relations (m2o / o2m / m2m) defined at runtime
//! - [`ddl`]         plans data-model edits (create/alter/rename/drop) as safe DDL
//! - [`filter`]      the JSON filter language (`{"price": {"_gt": 10}}`)
//! - [`query`]       a read query and its compilation to SQL through a [`dialect::Dialect`]
//! - [`dialect`]     SQL dialects (open for extension: add MySQL/SQLite without touching the compiler)
//! - [`permission`]  role-based + row-level + field-level access control
//! - [`tenancy`]     single / multi-tenant strategies
//! - [`install`]     the install profile chosen by the user when bootstrapping a project
//! - [`dashboard`]   dynamic dashboard widgets compiled to safe aggregate queries
//! - [`access`]      access policies, roles with inheritance, user policies
//! - [`auth`]        login methods (password, phone OTP, social, OIDC, passkeys, external JWT)
//! - [`oauth`]       OIDC and GitHub sign-in: provider config, PKCE, ID token claim checks
//! - [`webauthn`]    passkeys: CBOR/COSE parsing and the relying-party ceremony checks
//! - [`flow`]        durable automation graphs
//! - [`bookmark`]    saved views of a collection (filter, sort, search, layout) and who sees them
//! - [`layout`]      how the panel lists a collection (table, cards, kanban, calendar, extension)
//! - [`panel_ext`]   panel extensions of plugins (interfaces, layouts, modules) and references to them
//! - [`marketplace`] the plugin marketplace: signed index, pinned artifacts, versions
//! - [`panel`]       the app panel: navigation, resources and dashboards, and what each viewer sees
//! - [`graphql`]     the GraphQL schema a caller gets, and selections as read queries
//! - [`endpoint`]    custom API endpoints defined from the panel
//! - [`i18n`]        translatable fields (one jsonb column, locale fallback chain)
//! - [`settings`]    system settings changed from the panel (project name, content languages)
//! - [`storage`]     multi-disk S3-compatible storage with visibility rules
//! - [`branch`]      database branches: names, which tables keep their rows, start checks
//! - [`ports`]       traits the infrastructure layer implements

pub mod access;
pub mod assistant;
pub mod auth;
pub mod backup;
pub mod branch;
pub mod csvio;
pub mod dashboard;
pub mod ddl;
pub mod dialect;
pub mod endpoint;
pub mod error;
pub mod bookmark;
pub mod branding;
pub mod channel;
pub mod collab;
pub mod filter;
pub mod flow;
pub mod form;
pub mod layout;
pub mod marketplace;
pub mod geo;
pub mod graphql;
pub mod i18n;
pub mod ident;
pub mod image;
pub mod install;
pub mod interfaces;
pub mod introspect;
pub mod kinds;
pub mod mcp;
pub mod mcp_oauth;
pub mod metrics;
pub mod naming;
pub mod oidc;
pub mod oauth;
pub mod panel;
pub mod panel_ext;
pub mod openapi;
pub mod permission;
pub mod plugin;
pub mod preview;
pub mod resumable;
pub mod ports;
pub mod query;
pub mod revision;
pub mod richtext;
pub mod version;
pub mod schema;
pub mod sealed;
pub mod search;
pub mod settings;
pub mod snapshot;
pub mod sms;
pub mod script;
pub mod storage;
pub mod template;
pub mod tenancy;
pub mod translation;
pub mod typegen;
pub mod totp;
pub mod webauthn;
pub mod workflow;

pub use error::{CoreError, CoreResult};
