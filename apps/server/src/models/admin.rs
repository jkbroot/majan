use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel::time::Timestamp;

/// A panel user. Serialization skips every secret column.
#[model(table = "majan_admins")]
#[derive(Authenticatable)]
pub struct Admin {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    /// Role name from `majan_roles` (panel scope).
    pub role: String,
    pub super_admin: bool,
    /// `None` = platform admin; otherwise the tenant this admin belongs to.
    pub tenant_id: Option<i64>,
    pub locale: String,
    pub theme: String,
    pub active: bool,
    pub totp_enabled: bool,
    pub last_login_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
