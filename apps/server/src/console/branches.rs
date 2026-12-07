use laravel::console::command;
use laravel::container::Inject;
use majan_core::branch::Data;
use majan_core::snapshot::Diff;

use crate::services::branches::{self, PromoteError};
use crate::services::engine::Engine;
use crate::services::schema::ApplyError;

fn print_diff(d: &Diff) {
    for c in &d.conflicts {
        println!("conflict  {}.{}: {}", c.collection, c.field, c.reason);
    }
    for c in &d.changes {
        let what = c
            .field
            .as_ref()
            .map_or(c.collection.clone(), |f| format!("{}.{f}", c.collection));
        let note = if c.skipped {
            "  (kept: run with --allow-delete)"
        } else {
            ""
        };
        println!("{:?}  {what}{note}", c.action);
    }
    if d.is_empty() {
        println!("main already has the branch model");
    }
}

/// `majan branch:create NAME [--data model|copy]`: makes a branch database
/// `<db>__br_NAME` from this one. `model` (the default) copies the model and
/// configuration with empty collections; `copy` copies content too. Never
/// copied: sessions, tokens, API keys, sign-in challenges, logs, runs.
#[command("branch:create")]
async fn create(
    /// Lowercase letters, digits and _, starting with a letter (at most 30).
    name: String,
    /// `model` (configuration only) or `copy` (configuration and content).
    #[arg(long)]
    data: Option<String>,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let data = Data::parse(data.as_deref()).map_err(crate::http::error::core)?;
    let b = branches::create(&engine, &name, data, branches::Actor::console()).await?;
    println!("branch `{}` ({}) in database {}", b.name, b.data.as_str(), b.database);
    println!("run a server on it with its own APP_KEY and Redis database (see docs/branches.ar.md)");
    Ok(())
}

/// `majan branch:list`: the branches of this database.
#[command("branch:list")]
async fn list(engine: Inject<Engine>) -> laravel::Result<()> {
    if let Some(here) = branches::current() {
        println!("this server runs branch `{here}`");
    }
    for b in branches::list(&engine).await? {
        let gone = if b.exists { "" } else { "  (database missing)" };
        println!(
            "{}\t{}\t{}\t{}{gone}",
            b.name,
            b.data.as_str(),
            b.database,
            b.created_at
        );
    }
    Ok(())
}

/// `majan branch:diff NAME [--allow-delete]`: what promoting the branch
/// model would change here.
#[command("branch:diff")]
async fn diff(
    name: String,
    /// Also list collections and fields the branch removed.
    #[arg(long)]
    allow_delete: bool,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let name = branches::name(&name)?;
    let (d, branch_hash) = branches::diff(&engine, &name, allow_delete).await?;
    print_diff(&d);
    println!("main {}  branch {branch_hash}", d.hash);
    Ok(())
}

/// `majan branch:promote NAME [--allow-delete] --force`: applies the branch
/// model to this database in one transaction. Only the model moves; content
/// made in the branch stays there.
#[command("branch:promote")]
async fn promote(
    name: String,
    /// Drop collections and fields the branch removed (their data is lost).
    #[arg(long)]
    allow_delete: bool,
    /// Required: this changes the main data model.
    #[arg(long)]
    force: bool,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let name = branches::name(&name)?;
    let (d, branch_hash) = branches::diff(&engine, &name, allow_delete).await?;
    if !force {
        print_diff(&d);
        return Err(laravel::Error::msg("nothing applied: run again with --force"));
    }
    match branches::promote(&engine, &name, allow_delete, &d.hash, &branch_hash).await {
        Ok(applied) => {
            print_diff(&applied);
            Ok(())
        }
        Err(PromoteError::BranchChanged { .. }) | Err(PromoteError::Apply(ApplyError::Changed { .. })) => {
            Err(laravel::Error::msg("a model changed meanwhile; run again"))
        }
        Err(PromoteError::Apply(ApplyError::Conflicts(d))) => {
            print_diff(&d);
            Err(laravel::Error::msg(
                "nothing applied: the branch changes field types or relations",
            ))
        }
        Err(PromoteError::Apply(ApplyError::Failed(e))) => Err(e),
    }
}

/// `majan branch:delete NAME --force`: drops the branch database.
#[command("branch:delete")]
async fn delete(
    name: String,
    /// Required: the branch database and everything in it are dropped.
    #[arg(long)]
    force: bool,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    if !force {
        return Err(laravel::Error::msg(
            "this drops the branch database: run again with --force",
        ));
    }
    let name = branches::name(&name)?;
    let b = branches::delete(&engine, &name, branches::Actor::console()).await?;
    println!("branch `{}` deleted (database {} dropped)", b.name, b.database);
    Ok(())
}
