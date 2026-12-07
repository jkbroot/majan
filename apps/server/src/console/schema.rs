use laravel::console::command;
use laravel::container::Inject;

use crate::services::engine::Engine;
use crate::services::schema::{self, ApplyError};

/// `majan schema:snapshot [file]`: writes the data model as JSON (to stdout
/// without a file), for `schema:apply` on another install.
#[command("schema:snapshot")]
async fn snapshot(
    /// Where to write the snapshot.
    file: Option<String>,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let s = schema::take(&engine).await?;
    let text = serde_json::to_string_pretty(&s).map_err(|e| laravel::Error::msg(e.to_string()))?;
    match file {
        Some(path) => {
            tokio::fs::write(&path, text + "\n")
                .await
                .map_err(|e| laravel::Error::msg(format!("{path}: {e}")))?;
            println!("{path}: {} collections, hash {}", s.collections.len(), s.hash);
        }
        None => println!("{text}"),
    }
    Ok(())
}

/// `majan schema:apply <file> [--delete] [--dry-run]`: brings this install's
/// data model to the snapshot in one transaction. Collections and fields the
/// snapshot lacks are dropped only with `--delete`.
#[command("schema:apply")]
async fn apply(
    /// A file written by `schema:snapshot`.
    file: String,
    /// Drop collections and fields the snapshot lacks (their data is lost).
    #[arg(long)]
    delete: bool,
    /// List the changes without applying them.
    #[arg(long)]
    dry_run: bool,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let text = tokio::fs::read_to_string(&file)
        .await
        .map_err(|e| laravel::Error::msg(format!("{file}: {e}")))?;
    let target =
        serde_json::from_str(&text).map_err(|e| laravel::Error::msg(format!("{file}: not a snapshot: {e}")))?;
    let d = if dry_run {
        schema::diff(&engine, &target, delete).await?
    } else {
        match schema::apply(&engine, &target, delete, None).await {
            Ok(d) => d,
            Err(ApplyError::Conflicts(d)) => {
                for c in &d.conflicts {
                    eprintln!("conflict  {}.{}: {}", c.collection, c.field, c.reason);
                }
                return Err(laravel::Error::msg(
                    "nothing applied: the snapshot changes field types or relations",
                ));
            }
            Err(ApplyError::Changed { .. }) => return Err(laravel::Error::msg("the data model changed; run again")),
            Err(ApplyError::Failed(e)) => return Err(e),
        }
    };
    for c in &d.conflicts {
        println!("conflict  {}.{}: {}", c.collection, c.field, c.reason);
    }
    for c in &d.changes {
        let what = c
            .field
            .as_ref()
            .map_or(c.collection.clone(), |f| format!("{}.{f}", c.collection));
        let note = if c.skipped { "  (kept: run with --delete)" } else { "" };
        println!("{:?}  {what}{note}", c.action);
    }
    if d.changes.iter().all(|c| c.skipped) && d.conflicts.is_empty() {
        println!("already up to date");
    } else if dry_run {
        println!("dry run: nothing applied");
    }
    Ok(())
}

/// `majan db:adopt <schema> [--table t]... [--as table=collection]... [--dry-run]`:
/// adopts the tables of an existing schema (a Laravel app's, for example) as
/// collections without changing them. Run it again after the app's
/// migrations change a table.
#[command("db:adopt")]
async fn adopt(
    /// The schema holding the tables (not Majan's own).
    schema: String,
    /// Only this table (repeat for more).
    #[arg(long = "table")]
    tables: Vec<String>,
    /// A collection name for a table, as `table=collection` (repeat for more).
    #[arg(long = "as")]
    names: Vec<String>,
    /// A secret-looking column to adopt anyway, as `table.column` (repeat for more).
    #[arg(long = "column")]
    columns: Vec<String>,
    /// Show what would be adopted without storing anything.
    #[arg(long)]
    dry_run: bool,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    use crate::services::adopt;
    let mut map = std::collections::BTreeMap::new();
    for n in names {
        let (t, c) = n
            .split_once('=')
            .ok_or_else(|| laravel::Error::msg(format!("--as {n}: expected table=collection")))?;
        map.insert(t.to_owned(), c.to_owned());
    }
    let req = adopt::Request {
        schema,
        tables,
        names: map,
        columns,
    };
    let plan = if dry_run {
        adopt::preview(&engine, &req).await?
    } else {
        adopt::apply(&engine, &req).await?
    };
    for a in &plan.adopted {
        println!("{:?}  {}.{} -> {}", a.status, req.schema, a.table, a.collection);
    }
    for s in &plan.skipped {
        let what = s
            .column
            .as_ref()
            .map_or(s.table.clone(), |c| format!("{}.{c}", s.table));
        println!("skipped  {what}: {}", s.reason);
    }
    if dry_run {
        println!("dry run: nothing stored");
    }
    Ok(())
}
