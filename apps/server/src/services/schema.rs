//! Data model snapshots: export the collections, compare a snapshot with this
//! install, and apply it in one transaction under the schema lock.

use majan_core::ddl::{Catalog, SchemaPlan};
use majan_core::ports::SchemaRepository;
use majan_core::snapshot::{self, Diff, Snapshot};

use super::engine::{EditError, Engine};
use super::profile;
use crate::http::error;

/// The catalog as `Engine::edit` sees it, with the built-in files collection.
pub(crate) async fn catalog(engine: &Engine) -> laravel::Result<Catalog> {
    Ok(engine
        .list()
        .await
        .map_err(error::port)?
        .into_iter()
        .map(|c| (c.name.to_string(), c))
        .chain(std::iter::once((
            majan_core::schema::FILES.to_owned(),
            majan_core::schema::files_collection(),
        )))
        .collect())
}

/// TypeScript declarations of the data model (`majan_core::typegen`).
pub async fn typescript(engine: &Engine) -> laravel::Result<String> {
    Ok(majan_core::typegen::typescript(&catalog(engine).await?))
}

pub async fn take(engine: &Engine) -> laravel::Result<Snapshot> {
    Ok(snapshot::take(&catalog(engine).await?))
}

/// What applying the snapshot would change, without changing anything.
pub async fn diff(engine: &Engine, target: &Snapshot, allow_delete: bool) -> laravel::Result<Diff> {
    let tenant_column = profile::load()?.is_multi_tenant();
    snapshot::diff(
        &engine.dialect,
        &catalog(engine).await?,
        target,
        tenant_column,
        allow_delete,
    )
    .map_err(error::core)
}

/// Why an apply did not happen.
pub enum ApplyError {
    /// The catalog is not the one the diff was computed against.
    Changed {
        hash: String,
    },
    Conflicts(Box<Diff>),
    Failed(laravel::Error),
}

/// Applies the snapshot. With `expected`, refuses a catalog whose hash
/// differs (someone changed the model after the diff was reviewed).
pub async fn apply(
    engine: &Engine,
    target: &Snapshot,
    allow_delete: bool,
    expected: Option<&str>,
) -> Result<Diff, ApplyError> {
    let tenant_column = profile::load().map_err(ApplyError::Failed)?.is_multi_tenant();
    let mut outcome: Option<Result<Diff, ApplyError>> = None;
    let result = engine
        .edit(|cat| {
            let hash = snapshot::hash(cat);
            if expected.is_some_and(|e| e != hash) {
                outcome = Some(Err(ApplyError::Changed { hash }));
                return Ok(SchemaPlan::default());
            }
            let mut d = snapshot::diff(&engine.dialect, cat, target, tenant_column, allow_delete)?;
            if !d.conflicts.is_empty() {
                outcome = Some(Err(ApplyError::Conflicts(Box::new(d))));
                return Ok(SchemaPlan::default());
            }
            let plan = std::mem::take(&mut d.plan);
            outcome = Some(Ok(d));
            Ok(plan)
        })
        .await;
    match result {
        Ok(_) => outcome.unwrap_or_else(|| Err(ApplyError::Failed(laravel::Error::msg("no outcome")))),
        Err(EditError::Plan(e)) => Err(ApplyError::Failed(error::core(e))),
        Err(EditError::Apply(e)) => Err(ApplyError::Failed(laravel::abort_with(422, e.to_string()))),
    }
}
