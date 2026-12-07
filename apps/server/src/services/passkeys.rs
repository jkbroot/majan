//! Use-case: passkey registration and sign-in for app users.
//! The ceremony rules live in `majan_core::webauthn`; this adapter stores
//! credentials, keeps challenges single-use and verifies signatures.

use majan_core::webauthn::{self as w, PublicKey, RelyingParty, SignatureCheck};
use jsonwebtoken::{Algorithm, DecodingKey};
use serde::Deserialize;
use serde_json::{Value, json};

use super::challenges;
use super::engine::shared;
use crate::models::User;

const REGISTER: &str = "passkey_register";
const LOGIN: &str = "passkey_login";

fn db(e: sqlx::Error) -> laravel::Error {
    crate::http::error::database(e)
}

/// `(id, user_id, user_handle, public_key, sign_count)`
type StoredPasskey = (i64, i64, Vec<u8>, Vec<u8>, i64);
/// `(id, name, backed_up, last_used_at, created_at)`
type PasskeyRow = (i64, Option<String>, bool, Option<String>, String);

fn rejected() -> laravel::Error {
    laravel::abort_with(401, "passkey sign-in failed")
}

/// The relying party, or 404 when passkeys are not configured.
pub fn rp() -> laravel::Result<RelyingParty> {
    super::profile::load()?
        .passkeys
        .clone()
        .ok_or_else(|| laravel::abort_with(404, "passkeys are not enabled"))
}

/// Verifies the signature the core checks asked for.
pub fn signature_valid(check: &SignatureCheck) -> bool {
    let key = match &check.key {
        PublicKey::Es256 { x, y } => {
            DecodingKey::from_ec_components(&w::b64(x), &w::b64(y)).map(|k| (k, Algorithm::ES256))
        }
        PublicKey::Ed25519 { x } => DecodingKey::from_ed_components(&w::b64(x)).map(|k| (k, Algorithm::EdDSA)),
        PublicKey::Rs256 { n, e } => {
            DecodingKey::from_rsa_components(&w::b64(n), &w::b64(e)).map(|k| (k, Algorithm::RS256))
        }
    };
    let Ok((key, alg)) = key else { return false };
    jsonwebtoken::crypto::verify(&w::b64(&check.signature), &check.message, &key, alg).unwrap_or(false)
}

fn challenge() -> Vec<u8> {
    use rand::RngCore;
    let mut c = vec![0u8; 32];
    rand::rng().fill_bytes(&mut c);
    c
}

/// The user's handle: reused across their passkeys, random for the first.
async fn user_handle(user: &User) -> laravel::Result<Vec<u8>> {
    let existing: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT user_handle FROM majan_passkeys WHERE user_id = $1 LIMIT 1")
            .bind(user.id)
            .fetch_optional(shared()?.pool())
            .await
            .map_err(db)?;
    Ok(existing.unwrap_or_else(challenge))
}

async fn below_cap(user: &User) -> laravel::Result<()> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM majan_passkeys WHERE user_id = $1")
        .bind(user.id)
        .fetch_one(shared()?.pool())
        .await
        .map_err(db)?;
    if n >= w::MAX_PER_USER {
        return Err(laravel::abort_with(
            422,
            format!("at most {} passkeys per user; remove one first", w::MAX_PER_USER),
        ));
    }
    Ok(())
}

/// Options for `navigator.credentials.create()` for the signed-in user.
pub async fn register_options(user: &User) -> laravel::Result<Value> {
    let rp = rp()?;
    below_cap(user).await?;
    let handle = user_handle(user).await?;
    let exclude: Vec<Vec<u8>> = sqlx::query_scalar("SELECT credential_id FROM majan_passkeys WHERE user_id = $1")
        .bind(user.id)
        .fetch_all(shared()?.pool())
        .await
        .map_err(db)?;
    let ch = challenge();
    let label = user
        .email
        .clone()
        .or_else(|| user.phone.clone())
        .unwrap_or_else(|| user.name.clone());
    let options = w::registration_options(&rp, &handle, &label, &user.name, &ch, &exclude);
    let payload = json!({ "user": user.id, "tenant": user.tenant_id, "handle": w::b64(&handle) });
    challenges::put(REGISTER, &w::b64(&ch), &payload, w::CHALLENGE_TTL_SECS).await?;
    Ok(options)
}

/// A `PublicKeyCredential` as the browser serializes it (`toJSON()`).
#[derive(Deserialize)]
pub struct CredentialJson {
    pub id: String,
    pub response: ResponseJson,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseJson {
    // The browser spells it `clientDataJSON`, which camelCase does not produce.
    #[serde(rename = "clientDataJSON")]
    pub client_data_json: String,
    #[serde(default)]
    pub attestation_object: Option<String>,
    #[serde(default)]
    pub authenticator_data: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub user_handle: Option<String>,
}

fn decode(s: &str) -> laravel::Result<Vec<u8>> {
    w::unb64(s).map_err(crate::http::error::core)
}

/// Saves a new passkey for the signed-in user.
pub async fn register(user: &User, cred: &CredentialJson) -> laravel::Result<Value> {
    let rp = rp()?;
    let client_data = decode(&cred.response.client_data_json)?;
    let key = w::challenge_of(&client_data).map_err(crate::http::error::core)?;
    let saved = challenges::take(REGISTER, &key)
        .await?
        .ok_or_else(|| laravel::abort_with(401, "the registration expired; start again"))?;
    // The challenge was issued to this user in this tenant.
    if saved.get("user").and_then(Value::as_i64) != Some(user.id)
        || saved.get("tenant").and_then(Value::as_i64) != user.tenant_id
    {
        return Err(rejected());
    }
    let att = decode(cred.response.attestation_object.as_deref().unwrap_or_default())?;
    let claimed = decode(&cred.id)?;
    below_cap(user).await?;
    let new =
        w::verify_registration(&rp, &decode(&key)?, &client_data, &att, &claimed).map_err(crate::http::error::core)?;
    let handle = decode(saved.get("handle").and_then(Value::as_str).unwrap_or_default())?;
    let name = cred
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| n.chars().take(100).collect::<String>());
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO majan_passkeys (user_id, tenant_id, credential_id, user_handle, public_key, alg, sign_count, backup_eligible, backed_up, name)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
    )
    .bind(user.id)
    .bind(user.tenant_id)
    .bind(&new.id)
    .bind(&handle)
    .bind(&new.public_key)
    .bind(new.alg as i32)
    .bind(new.sign_count as i64)
    .bind(new.backup_eligible)
    .bind(new.backed_up)
    .bind(&name)
    .fetch_one(shared()?.pool())
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => laravel::abort_with(422, "this passkey is already registered"),
        _ => db(e),
    })?;
    Ok(json!({ "id": id, "name": name, "backed_up": new.backed_up }))
}

/// Options for `navigator.credentials.get()` (no username needed).
pub async fn login_options(tenant: Option<i64>) -> laravel::Result<Value> {
    let rp = rp()?;
    let ch = challenge();
    challenges::put(LOGIN, &w::b64(&ch), &json!({ "tenant": tenant }), w::CHALLENGE_TTL_SECS).await?;
    Ok(w::authentication_options(&rp, &ch))
}

/// Signs in with a passkey; every failure looks the same to the caller.
pub async fn login(cred: &CredentialJson, tenant: Option<i64>) -> laravel::Result<User> {
    let rp = rp()?;
    let r = &cred.response;
    let client_data = decode(&r.client_data_json).map_err(|_| rejected())?;
    let key = w::challenge_of(&client_data).map_err(|_| rejected())?;
    let saved = challenges::take(LOGIN, &key).await?.ok_or_else(rejected)?;
    if saved.get("tenant").and_then(Value::as_i64) != tenant {
        return Err(rejected());
    }
    let cred_id = decode(&cred.id).map_err(|_| rejected())?;
    let row: Option<StoredPasskey> = sqlx::query_as(
        "SELECT id, user_id, user_handle, public_key, sign_count FROM majan_passkeys
         WHERE credential_id = $1 AND coalesce(tenant_id, 0) = coalesce($2, 0)",
    )
    .bind(&cred_id)
    .bind(tenant)
    .fetch_optional(shared()?.pool())
    .await
    .map_err(db)?;
    let Some((passkey_id, user_id, handle, public_key, count)) = row else {
        return Err(rejected());
    };
    if let Some(h) = r.user_handle.as_deref().filter(|h| !h.is_empty())
        && decode(h).map_err(|_| rejected())? != handle
    {
        return Err(rejected());
    }
    let auth_data = decode(r.authenticator_data.as_deref().unwrap_or_default()).map_err(|_| rejected())?;
    let signature = decode(r.signature.as_deref().unwrap_or_default()).map_err(|_| rejected())?;
    let check = w::verify_authentication(
        &rp,
        &decode(&key)?,
        &public_key,
        count.clamp(0, u32::MAX as i64) as u32,
        &client_data,
        &auth_data,
        &signature,
    )
    .map_err(|e| {
        tracing::warn!(error = %e, "passkey assertion rejected");
        rejected()
    })?;
    if !signature_valid(&check) {
        return Err(rejected());
    }
    // Only one sign-in may move the counter from the value that was checked.
    let moved = sqlx::query(
        "UPDATE majan_passkeys SET sign_count = $3, backed_up = $4, last_used_at = now(), updated_at = now()
         WHERE id = $1 AND sign_count = $2",
    )
    .bind(passkey_id)
    .bind(count)
    .bind(check.new_sign_count as i64)
    .bind(check.backed_up)
    .execute(shared()?.pool())
    .await
    .map_err(db)?
    .rows_affected();
    if moved == 0 {
        return Err(rejected());
    }
    let user = User::find(user_id).await?.ok_or_else(rejected)?;
    if !user.active {
        return Err(laravel::abort_with(403, "this account is disabled"));
    }
    Ok(user)
}

pub async fn list(user: &User) -> laravel::Result<Value> {
    let rows: Vec<PasskeyRow> = sqlx::query_as(
        "SELECT id, name, backed_up, to_char(last_used_at, 'YYYY-MM-DD\"T\"HH24:MI:SSTZH:TZM'), to_char(created_at, 'YYYY-MM-DD\"T\"HH24:MI:SSTZH:TZM')
         FROM majan_passkeys WHERE user_id = $1 ORDER BY id",
    )
    .bind(user.id)
    .fetch_all(shared()?.pool())
    .await
    .map_err(db)?;
    let data: Vec<Value> = rows
        .into_iter()
        .map(|(id, name, backed_up, last_used_at, created_at)| json!({ "id": id, "name": name, "backed_up": backed_up, "last_used_at": last_used_at, "created_at": created_at }))
        .collect();
    Ok(json!({ "data": data }))
}

pub async fn delete(user: &User, id: i64) -> laravel::Result<()> {
    let n = sqlx::query("DELETE FROM majan_passkeys WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user.id)
        .execute(shared()?.pool())
        .await
        .map_err(db)?
        .rows_affected();
    if n == 0 {
        return Err(laravel::abort_with(404, "not found"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Generated by a software authenticator on Node's crypto (an implementation
    // independent of this code): COSE key, authenticatorData, signature.
    const VECTORS: [(&str, &str, &str, &str); 3] = [
        (
            "ES256",
            "a50102032620012158204b7c08929caa7134cc6059069270453c8d80a3f248d04f3a9c8877cf6c4ecec32258207385f6981ca75989eb183681eabcec83af287bc07c08feb06e5ee6cba78bbb3e",
            "a379a6f6eeafb9a55e378c118034e2751e682fab9f2d30ab13d2125586ce19471d00000001",
            "304502206a2755a772a1bf5d90772ada8aad5bd3f147fd49fc36c01c047938d674189f64022100868f23316db1e6ae52ca6d045ec576de2c7dc514e97ad7eb846a254b268ba958",
        ),
        (
            "EdDSA",
            "a40101032720062158202c1ef967eddcd551503c013ed84ce7642b0eac961496d8473644e82b5a9c93cf",
            "a379a6f6eeafb9a55e378c118034e2751e682fab9f2d30ab13d2125586ce19471d00000001",
            "8a31cda0d82bd68bc80dc4bfd4e8065f6e15ff26afd1606f0492e83e93c3f77536c1aca703ab406f455301820d20ed5080613a6d34237c12084d326aa5e5e106",
        ),
        (
            "RS256",
            "a401030339010020590100b3acf77d068701261f9b3b2fef919ef82abc69bf0b18424f796f1484f00145cebfd9c3d647e0d82899189a6a08d97d879017f385a7f81fb6895e3938b296deb6523563d9968f2241477ce503fb4c83737b6048c395c24169bf576466bdc6b25cecc35f203d3fdf72587106b39a811f3610352db3a54a4fd24dcc9f44d941e04dba73dd0ebf62f37093c3dfd87dcb3d05bffd846cd3200f2d712a78271b345a4cfdcb50ab1766c650ddb913bbb5bc0b28e687a77a08e41bda72c07e1d28e8878ec44c982e5d19d823cf44236ad8c9b625c9dd64a5a97150f729543a0e3c556cd3a55785f17f2191678ca616d19f1fa7313222baa325e2217eac803ef36d1d873f2143010001",
            "a379a6f6eeafb9a55e378c118034e2751e682fab9f2d30ab13d2125586ce19471d00000001",
            "2eaa889a701a56f539eb597158d0071d88b58db1cf5885a677152c1a81722d032e5eb5f3455784d15f28ab60600a839eb86d2026f0877f26f8edf7d25045074d1ef36381920a9b8bbbaea1125080dfba0b6eb831ca6623af1a5bc20cd0fa82c94c42a0926bdd6e8be7967a408e2f755893dedf1190e1876e9bd4a7a2de788f72f53db8f92c5c661c46c159743b50656a0890c9719815d88937c8d44158e5558a9f29327be6807445703017dee2ccec024ac634edaa86e3ff4b207acf31881d03cc0419475a53cc1e82c3dd9386283f2564b5a0a63c0fc1e21b14de438bad5e48b815fc7ec7b76169831af043212708b70bae6e3ee801785e4bae3e1d03a43329",
        ),
    ];
    const CLIENT_DATA: &str = "7b2274797065223a22776562617574686e2e676574222c226368616c6c656e6765223a226247396e61573474593268686247786c626d646c222c226f726967696e223a2268747470733a2f2f6170702e6578616d706c652e636f6d222c2263726f73734f726967696e223a66616c73657d";

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn rp() -> RelyingParty {
        RelyingParty {
            rp_id: "example.com".into(),
            rp_name: "Example".into(),
            origins: vec!["https://app.example.com".into()],
        }
    }

    #[test]
    fn verifies_signatures_from_an_independent_authenticator() {
        for (alg, cose, auth, sig) in VECTORS {
            let check = w::verify_authentication(
                &rp(),
                b"login-challenge",
                &hex(cose),
                0,
                &hex(CLIENT_DATA),
                &hex(auth),
                &hex(sig),
            )
            .unwrap_or_else(|e| panic!("{alg}: {e}"));
            assert_eq!(check.new_sign_count, 1, "{alg}");
            assert!(signature_valid(&check), "{alg} signature should verify");

            let mut forged = check.clone();
            forged.message[40] ^= 1;
            assert!(!signature_valid(&forged), "{alg} altered message must fail");
            let mut forged = check.clone();
            let last = forged.signature.len() - 1;
            forged.signature[last] ^= 1;
            assert!(!signature_valid(&forged), "{alg} altered signature must fail");
        }
    }

    #[test]
    fn a_key_of_another_type_does_not_verify() {
        let (_, es, auth, sig) = VECTORS[0];
        let (_, ed, _, _) = VECTORS[1];
        let mut check = w::verify_authentication(
            &rp(),
            b"login-challenge",
            &hex(es),
            0,
            &hex(CLIENT_DATA),
            &hex(auth),
            &hex(sig),
        )
        .unwrap();
        check.key = w::cose_key(&hex(ed)).unwrap();
        assert!(!signature_valid(&check));
    }

    #[test]
    fn reads_the_browser_json_shape() {
        let raw = serde_json::json!({
            "id": "abc", "rawId": "abc", "type": "public-key", "authenticatorAttachment": "platform",
            "response": { "clientDataJSON": "cd", "authenticatorData": "ad", "signature": "sig", "userHandle": "uh" },
            "clientExtensionResults": {}
        });
        let cred: CredentialJson = serde_json::from_value(raw).unwrap();
        assert_eq!(cred.response.client_data_json, "cd");
        assert_eq!(cred.response.authenticator_data.as_deref(), Some("ad"));
        assert_eq!(cred.response.user_handle.as_deref(), Some("uh"));
    }
}
