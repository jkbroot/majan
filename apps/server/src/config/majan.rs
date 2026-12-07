use laravel::config::Section;

/// Majan-specific settings, read from the environment.
#[derive(Debug, Clone, Section)]
pub struct MajanConfig {
    /// Path of the install profile written by the setup wizard.
    #[env("MAJAN_PROFILE", default = "majan.toml")]
    pub profile_path: String,
    /// Lifetime of panel access tokens, in minutes.
    #[env("MAJAN_ADMIN_TOKEN_TTL", default = 120)]
    pub admin_token_ttl: i64,
    /// Lifetime of application user tokens, in minutes.
    #[env("MAJAN_APP_TOKEN_TTL", default = 10080)]
    pub app_token_ttl: i64,
    #[env("DATABASE_URL")]
    pub database_url: String,
}
