//! Maps domain and storage errors to HTTP responses without leaking internals.
use majan_core::CoreError;

pub fn core(e: CoreError) -> laravel::Error {
    laravel::abort_with(e.status(), e.to_string())
}

/// Constraint violations are the caller's to fix (422); anything else is logged as a 500.
pub fn port(e: majan_core::ports::PortError) -> laravel::Error {
    if let Some(sqlx::Error::Database(d)) = e.downcast_ref::<sqlx::Error>() {
        if d.is_unique_violation() && d.constraint().is_some_and(|c| c.starts_with("majan_single_")) {
            return laravel::abort_with(409, "this collection holds a single item; update it instead");
        }
        if d.is_unique_violation() {
            return laravel::abort_with(422, "a value that must be unique is already used");
        }
        if d.is_foreign_key_violation() {
            return laravel::abort_with(422, "a related item does not exist or is still referenced");
        }
        if d.is_check_violation() || d.code().as_deref() == Some("23502") {
            return laravel::abort_with(422, "a required value is missing");
        }
        // Too long for the column, or out of a numeric column's range.
        if matches!(d.code().as_deref(), Some("22001" | "22003")) {
            return laravel::abort_with(422, "a value does not fit its column");
        }
        // Row-Level Security refused the row: another tenant's data.
        if d.code().as_deref() == Some("42501") {
            return laravel::abort_with(403, "forbidden");
        }
    }
    tracing::error!(error = %e, "storage error");
    laravel::Error::msg("storage error")
}

/// Same mapping for plain SQLx errors.
pub fn database(e: sqlx::Error) -> laravel::Error {
    port(Box::new(e))
}
