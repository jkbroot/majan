use laravel::db::AnyTransaction;

/// Email sign-up and sign-in of app users. Accounts that signed up and have
/// not confirmed their address are `signup_pending`: they hold an unusable
/// random password until the link in the email sets the chosen one, so an
/// address cannot be claimed by someone who does not read its inbox.
/// `majan_email_challenges` keeps one row per email sent (for per-address
/// limits) and the hashed six-digit sign-in codes with their attempts.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(
        "ALTER TABLE users ADD COLUMN signup_pending BOOLEAN NOT NULL DEFAULT false;
         CREATE TABLE majan_email_challenges (
             id BIGSERIAL PRIMARY KEY,
             tenant_id BIGINT NULL,
             email VARCHAR(255) NOT NULL,
             purpose VARCHAR(16) NOT NULL,
             code_hash CHAR(64) NULL,
             attempts INTEGER NOT NULL DEFAULT 0,
             ip VARCHAR(64) NULL,
             consumed_at TIMESTAMPTZ NULL,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now()
         );
         CREATE INDEX majan_email_challenges_address ON majan_email_challenges ((coalesce(tenant_id, 0)), email, created_at);",
    )
    .unprepared()
    .await?;
    Ok(())
}
