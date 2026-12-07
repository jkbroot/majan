use laravel::console::command;
use laravel::container::Inject;

use crate::services::engine::Engine;
use crate::services::templates;

/// `majan template:list`: the built-in templates.
#[command("template:list")]
async fn list() -> laravel::Result<()> {
    for t in majan_core::template::builtin() {
        let name = t
            .name
            .get("en")
            .or_else(|| t.name.values().next())
            .cloned()
            .unwrap_or_default();
        println!("{}\t{}\t{}", t.id, t.version, name);
    }
    Ok(())
}

/// `majan template:apply <id|file.json>`: previews, then applies a built-in
/// template or a template file. Refused on any conflict.
#[command("template:apply")]
async fn apply(
    /// A built-in template id, or a path to a template JSON file.
    template: String,
    /// Only show what would be created, conflicts and warnings.
    #[arg(long)]
    dry_run: bool,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let t = if template.ends_with(".json") {
        let raw = std::fs::read_to_string(&template).map_err(|e| laravel::Error::msg(format!("{template}: {e}")))?;
        serde_json::from_str(&raw).map_err(|e| laravel::Error::msg(format!("{template}: {e}")))?
    } else {
        templates::builtin(&template)?
    };
    let preview = templates::preview(&engine, &t).await?;
    println!("{}", serde_json::to_string_pretty(&preview).unwrap_or_default());
    if dry_run {
        return Ok(());
    }
    templates::apply(&engine, &t).await?;
    println!("applied {} {}", t.id, t.version);
    Ok(())
}

/// `majan template:export <id>`: prints the project as a template (no secrets).
#[command("template:export")]
async fn export(
    /// The id to give the exported template.
    id: String,
    engine: Inject<Engine>,
) -> laravel::Result<()> {
    let t = templates::export(&engine, &id).await?;
    println!("{}", serde_json::to_string_pretty(&t).unwrap_or_default());
    Ok(())
}
