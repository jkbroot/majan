use laravel::console::command;
use laravel::container::Inject;

use crate::services::engine::Engine;
use crate::services::schema;

/// `majan types:generate [--out file]`: TypeScript declarations of the data
/// model for `createClient<Schema>()` in `@majan/sdk` (to stdout without `--out`).
#[command("types:generate")]
async fn generate(
    /// Where to write the declarations, e.g. `src/majan.d.ts`.
    #[arg(long)]
    out: Option<String>,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let ts = schema::typescript(&engine).await?;
    match out {
        Some(path) => {
            tokio::fs::write(&path, &ts)
                .await
                .map_err(|e| laravel::Error::msg(format!("{path}: {e}")))?;
            println!("{path}: written");
        }
        None => print!("{ts}"),
    }
    Ok(())
}
