use laravel::console::command;

use crate::services::profile;

/// `majan majan:doctor`: prints the active install profile and validates it.
#[command("majan:doctor")]
async fn doctor() -> laravel::Result<()> {
    let p = profile::load()?;
    println!("project:  {}", p.project_name);
    println!("tenancy:  {:?}", p.tenancy);
    println!("locales:  {:?} (default {})", p.locales, p.default_locale);
    println!("features: {:?}", p.features);
    Ok(())
}
