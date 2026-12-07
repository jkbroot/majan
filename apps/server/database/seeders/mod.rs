use laravel::db::{self, seeder};
use laravel::hash;

/// Creates the first super admin from MAJAN_ADMIN_EMAIL / MAJAN_ADMIN_PASSWORD.
/// Refuses weak or missing passwords; never ships a default credential.
#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    let email = std::env::var("MAJAN_ADMIN_EMAIL").unwrap_or_else(|_| "admin@example.com".into()).to_lowercase();
    let password = std::env::var("MAJAN_ADMIN_PASSWORD")
        .map_err(|_| laravel::Error::msg("set MAJAN_ADMIN_PASSWORD to create the first admin"))?;
    if password.len() < 12 {
        return Err(laravel::Error::msg("MAJAN_ADMIN_PASSWORD must be at least 12 characters"));
    }
    let hashed = hash::make(&password).await?;
    let hashed = hashed.as_str().to_owned();
    db::query!(
        "INSERT INTO majan_admins (name, email, password, role, super_admin, created_at, updated_at)
         VALUES ('Administrator', {email}, {hashed}, 'admin', true, now(), now())
         ON CONFLICT (email) DO NOTHING"
    )
    .insert()
    .await?;
    Ok(())
}
