//! Ports: what the core needs from the outside world.
//!
//! The server crate implements these with Laravel for Rust + SQLx. Tests or a
//! future runtime can implement them differently. Interfaces are small and
//! role-specific (Interface Segregation) rather than one giant "Database" trait.

use serde_json::Value;

use crate::ddl::SchemaPlan;
use crate::permission::Rule;
use crate::query::Compiled;
use crate::schema::Collection;

/// Boxed error so adapters can surface their own failures.
pub type PortError = Box<dyn std::error::Error + Send + Sync>;
pub type PortResult<T> = Result<T, PortError>;

/// Reads and writes collection metadata (`majan_collections`).
pub trait SchemaRepository: Send + Sync {
    fn list(&self) -> impl Future<Output = PortResult<Vec<Collection>>> + Send;
    fn find(&self, name: &str) -> impl Future<Output = PortResult<Option<Collection>>> + Send;
    /// Runs the plan's DDL and stores/removes definitions in one transaction.
    fn apply(&self, plan: &SchemaPlan) -> impl Future<Output = PortResult<()>> + Send;
}

/// Runs compiled statements that return a JSON array of rows.
pub trait RecordExecutor: Send + Sync {
    fn fetch_json(&self, q: &Compiled) -> impl Future<Output = PortResult<Value>> + Send;
    fn execute(&self, q: &Compiled) -> impl Future<Output = PortResult<u64>> + Send;
}

/// Loads permission rules for a role (cached by the adapter, invalidated on change).
pub trait RuleRepository: Send + Sync {
    fn rules_for_role(&self, role: &str) -> impl Future<Output = PortResult<Vec<Rule>>> + Send;
}

/// Append-only audit trail.
pub trait AuditLog: Send + Sync {
    fn record(&self, entry: AuditEntry) -> impl Future<Output = PortResult<()>> + Send;
}

#[derive(Debug, Clone)]
pub struct AuditEntry {
    pub actor: String,
    pub action: String,
    pub collection: String,
    pub item: Option<i64>,
    pub ip: Option<String>,
    pub payload: Option<Value>,
}
