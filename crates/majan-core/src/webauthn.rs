//! Passkeys (WebAuthn Level 3) for app users: the relying-party checks.
//!
//! Only what passkey sign-in needs is accepted: attestation `none` (Majan
//! makes no claim about the authenticator's make), user verification required
//! (the passkey is the only factor), discoverable credentials, and ES256,
//! EdDSA or RS256 keys. This module parses and checks; the signature itself
//! is verified by the server with the key and message returned here.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::error::{CoreError, CoreResult};

/// How long the browser has to answer a challenge.
pub const CHALLENGE_TTL_SECS: i64 = 300;
/// Timeout hint given to the browser.
pub const TIMEOUT_MS: u64 = 120_000;
/// COSE algorithm ids, in preference order.
pub const ES256: i64 = -7;
pub const EDDSA: i64 = -8;
pub const RS256: i64 = -257;
/// Largest credential id accepted (the spec caps it at 1023 bytes).
pub const MAX_CREDENTIAL_ID: usize = 1023;
/// Passkeys one user may keep (keeps `excludeCredentials` bounded).
pub const MAX_PER_USER: i64 = 20;

const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;
const FLAG_BE: u8 = 0x08;
const FLAG_BS: u8 = 0x10;
const FLAG_AT: u8 = 0x40;
const FLAG_ED: u8 = 0x80;

fn fail<T>(m: impl Into<String>) -> CoreResult<T> {
    Err(CoreError::Unauthorized(format!("passkey rejected: {}", m.into())))
}

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(s: &str) -> CoreResult<Vec<u8>> {
    // Browsers send base64url without padding; tolerate padding.
    URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .or_else(|_| fail("bad base64url"))
}

/// The relying party, from `[passkeys]` in `majan.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelyingParty {
    /// A registrable domain the app's origins are on, e.g. `example.com`.
    pub rp_id: String,
    pub rp_name: String,
    /// Exact origins allowed to use passkeys, e.g. `https://app.example.com`.
    pub origins: Vec<String>,
}

impl RelyingParty {
    pub fn validate(&self) -> CoreResult<()> {
        let bad = |m: String| Err(CoreError::InvalidConfig(format!("passkeys: {m}")));
        let id = &self.rp_id;
        let label_ok = |l: &str| {
            !l.is_empty()
                && l.len() <= 63
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if id.len() > 253 || !id.split('.').all(label_ok) {
            return bad("rp_id must be a lowercase domain name, without scheme or port".into());
        }
        if self.rp_name.trim().is_empty() {
            return bad("rp_name is required".into());
        }
        if self.origins.is_empty() {
            return bad("list the app origins allowed to use passkeys".into());
        }
        for o in &self.origins {
            let Ok(u) = url::Url::parse(o) else {
                return bad(format!("origin `{o}` is not a URL"));
            };
            let host = u.host_str().unwrap_or_default();
            let secure = u.scheme() == "https" || (u.scheme() == "http" && host == "localhost");
            if !secure || u.path() != "/" || u.query().is_some() || o.ends_with('/') {
                return bad(format!("origin `{o}` must look like https://app.example.com (no path)"));
            }
            if host != id && !host.ends_with(&format!(".{id}")) {
                return bad(format!("origin `{o}` is not on rp_id `{id}`"));
            }
        }
        Ok(())
    }
}

// ---- CBOR (RFC 8949), the subset WebAuthn uses --------------------------------

/// A decoded CBOR item. Tags, floats and indefinite lengths are refused.
#[derive(Debug, Clone, PartialEq)]
pub enum Cbor {
    Int(i128),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    Bool(bool),
    Null,
}

impl Cbor {
    fn get(&self, key: &Cbor) -> Option<&Cbor> {
        match self {
            Cbor::Map(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn get_int(&self, k: i128) -> Option<&Cbor> {
        self.get(&Cbor::Int(k))
    }
    fn get_text(&self, k: &str) -> Option<&Cbor> {
        self.get(&Cbor::Text(k.to_owned()))
    }
    fn as_int(&self) -> Option<i128> {
        match self {
            Cbor::Int(n) => Some(*n),
            _ => None,
        }
    }
    fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Cbor::Bytes(b) => Some(b),
            _ => None,
        }
    }
}

/// Decodes one item and returns it with the number of bytes it used.
pub fn cbor_decode(input: &[u8]) -> CoreResult<(Cbor, usize)> {
    let mut pos = 0;
    let item = cbor_item(input, &mut pos, 0)?;
    Ok((item, pos))
}

fn cbor_item(b: &[u8], pos: &mut usize, depth: u8) -> CoreResult<Cbor> {
    if depth > 8 {
        return fail("CBOR nested too deep");
    }
    let head = *b
        .get(*pos)
        .ok_or_else(|| CoreError::Unauthorized("passkey rejected: truncated CBOR".into()))?;
    *pos += 1;
    let major = head >> 5;
    let info = head & 0x1f;
    let arg = |pos: &mut usize| -> CoreResult<u64> {
        let n = match info {
            0..=23 => return Ok(info as u64),
            24 => 1,
            25 => 2,
            26 => 4,
            27 => 8,
            _ => return fail("unsupported CBOR length"),
        };
        let bytes = b
            .get(*pos..*pos + n)
            .ok_or_else(|| CoreError::Unauthorized("passkey rejected: truncated CBOR".into()))?;
        *pos += n;
        Ok(bytes.iter().fold(0u64, |acc, x| (acc << 8) | *x as u64))
    };
    let take = |pos: &mut usize, len: u64| -> CoreResult<Vec<u8>> {
        let len =
            usize::try_from(len).map_err(|_| CoreError::Unauthorized("passkey rejected: CBOR too long".into()))?;
        let end = pos
            .checked_add(len)
            .filter(|e| *e <= b.len())
            .ok_or_else(|| CoreError::Unauthorized("passkey rejected: truncated CBOR".into()))?;
        let out = b[*pos..end].to_vec();
        *pos = end;
        Ok(out)
    };
    match major {
        0 => Ok(Cbor::Int(arg(pos)? as i128)),
        1 => Ok(Cbor::Int(-1 - arg(pos)? as i128)),
        2 => {
            let n = arg(pos)?;
            Ok(Cbor::Bytes(take(pos, n)?))
        }
        3 => {
            let n = arg(pos)?;
            String::from_utf8(take(pos, n)?)
                .map(Cbor::Text)
                .or_else(|_| fail("CBOR text is not UTF-8"))
        }
        4 => {
            let n = arg(pos)?;
            if n > 64 {
                return fail("CBOR array too long");
            }
            (0..n)
                .map(|_| cbor_item(b, pos, depth + 1))
                .collect::<CoreResult<_>>()
                .map(Cbor::Array)
        }
        5 => {
            let n = arg(pos)?;
            if n > 64 {
                return fail("CBOR map too long");
            }
            let mut entries = Vec::new();
            for _ in 0..n {
                let k = cbor_item(b, pos, depth + 1)?;
                let v = cbor_item(b, pos, depth + 1)?;
                if entries.iter().any(|(e, _)| e == &k) {
                    return fail("duplicate CBOR map key");
                }
                entries.push((k, v));
            }
            Ok(Cbor::Map(entries))
        }
        7 => match info {
            20 => Ok(Cbor::Bool(false)),
            21 => Ok(Cbor::Bool(true)),
            22 => Ok(Cbor::Null),
            _ => fail("unsupported CBOR simple value"),
        },
        _ => fail("unsupported CBOR item"),
    }
}

// ---- keys ----------------------------------------------------------------------

/// A credential public key, from its COSE form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicKey {
    /// P-256 point coordinates.
    Es256 {
        x: Vec<u8>,
        y: Vec<u8>,
    },
    Ed25519 {
        x: Vec<u8>,
    },
    Rs256 {
        n: Vec<u8>,
        e: Vec<u8>,
    },
}

impl PublicKey {
    pub fn alg(&self) -> i64 {
        match self {
            PublicKey::Es256 { .. } => ES256,
            PublicKey::Ed25519 { .. } => EDDSA,
            PublicKey::Rs256 { .. } => RS256,
        }
    }
}

/// Parses a COSE_Key; the algorithm must match the key type and curve.
pub fn cose_key(bytes: &[u8]) -> CoreResult<PublicKey> {
    let (key, used) = cbor_decode(bytes)?;
    if used != bytes.len() {
        return fail("trailing bytes after the key");
    }
    let int = |k: i128| key.get_int(k).and_then(Cbor::as_int);
    let bytes_of = |k: i128| key.get_int(k).and_then(Cbor::as_bytes).map(<[u8]>::to_vec);
    match (int(1), int(3)) {
        // kty EC2, alg ES256, crv P-256
        (Some(2), Some(-7)) => match (int(-1), bytes_of(-2), bytes_of(-3)) {
            (Some(1), Some(x), Some(y)) if x.len() == 32 && y.len() == 32 => Ok(PublicKey::Es256 { x, y }),
            _ => fail("ES256 key must be a P-256 point"),
        },
        // kty OKP, alg EdDSA, crv Ed25519
        (Some(1), Some(-8)) => match (int(-1), bytes_of(-2)) {
            (Some(6), Some(x)) if x.len() == 32 => Ok(PublicKey::Ed25519 { x }),
            _ => fail("EdDSA key must be Ed25519"),
        },
        // kty RSA, alg RS256
        (Some(3), Some(-257)) => match (bytes_of(-1), bytes_of(-2)) {
            (Some(n), Some(e)) if n.len() >= 256 && !e.is_empty() && e.len() <= 4 => Ok(PublicKey::Rs256 { n, e }),
            _ => fail("RS256 key must have a modulus of 2048 bits or more"),
        },
        _ => fail("unsupported key type or algorithm"),
    }
}

/// An ECDSA signature from DER to the fixed `r‖s` form (32 bytes each).
pub fn der_to_raw_p256(der: &[u8]) -> CoreResult<Vec<u8>> {
    let bad = || fail::<Vec<u8>>("malformed ECDSA signature");
    let malformed = || CoreError::Unauthorized("passkey rejected: malformed ECDSA signature".into());
    // SEQUENCE { INTEGER r, INTEGER s }, short-form lengths only (P-256 fits).
    if der.len() < 8 || der[0] != 0x30 || der[1] as usize != der.len() - 2 {
        return bad();
    }
    let mut pos = 2;
    let mut out = Vec::with_capacity(64);
    for _ in 0..2 {
        if der.get(pos) != Some(&0x02) {
            return bad();
        }
        let len = *der.get(pos + 1).ok_or_else(malformed)? as usize;
        let int = der.get(pos + 2..pos + 2 + len).ok_or_else(malformed)?;
        pos += 2 + len;
        // A set high bit without a leading zero would be a negative integer.
        if int.first().is_none_or(|b| b & 0x80 != 0) {
            return bad();
        }
        let start = int.iter().position(|b| *b != 0).unwrap_or(int.len());
        let trimmed = &int[start..];
        if trimmed.len() > 32 {
            return bad();
        }
        out.extend(std::iter::repeat_n(0u8, 32 - trimmed.len()));
        out.extend_from_slice(trimmed);
    }
    if pos != der.len() {
        return bad();
    }
    Ok(out)
}

// ---- ceremonies ----------------------------------------------------------------

/// Options for `navigator.credentials.create()` (as JSON with base64url fields).
pub fn registration_options(
    rp: &RelyingParty,
    user_handle: &[u8],
    user_name: &str,
    display_name: &str,
    challenge: &[u8],
    exclude: &[Vec<u8>],
) -> Value {
    let params: Vec<Value> = [ES256, EDDSA, RS256]
        .iter()
        .map(|a| json!({ "type": "public-key", "alg": a }))
        .collect();
    let exclude: Vec<Value> = exclude
        .iter()
        .map(|id| json!({ "type": "public-key", "id": b64(id) }))
        .collect();
    json!({
        "rp": { "id": rp.rp_id, "name": rp.rp_name },
        "user": { "id": b64(user_handle), "name": user_name, "displayName": display_name },
        "challenge": b64(challenge),
        "pubKeyCredParams": params,
        "timeout": TIMEOUT_MS,
        "attestation": "none",
        "authenticatorSelection": { "residentKey": "required", "requireResidentKey": true, "userVerification": "required" },
        "excludeCredentials": exclude,
    })
}

/// Options for `navigator.credentials.get()`: discoverable, so no allow list.
pub fn authentication_options(rp: &RelyingParty, challenge: &[u8]) -> Value {
    json!({ "rpId": rp.rp_id, "challenge": b64(challenge), "timeout": TIMEOUT_MS, "userVerification": "required", "allowCredentials": [] })
}

/// The challenge a `clientDataJSON` answers, to look up the saved ceremony.
pub fn challenge_of(client_data_json: &[u8]) -> CoreResult<String> {
    let v: Value = serde_json::from_slice(client_data_json).or_else(|_| fail("clientDataJSON is not JSON"))?;
    v.get("challenge")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| CoreError::Unauthorized("passkey rejected: no challenge".into()))
}

fn check_client_data(rp: &RelyingParty, raw: &[u8], kind: &str, challenge: &[u8]) -> CoreResult<()> {
    let v: Value = serde_json::from_slice(raw).or_else(|_| fail("clientDataJSON is not JSON"))?;
    if v.get("type").and_then(Value::as_str) != Some(kind) {
        return fail("wrong ceremony type");
    }
    let sent = v.get("challenge").and_then(Value::as_str).unwrap_or_default();
    if !crate::auth::constant_time_eq(sent.as_bytes(), b64(challenge).as_bytes()) {
        return fail("challenge does not match");
    }
    let origin = v.get("origin").and_then(Value::as_str).unwrap_or_default();
    if !rp.origins.iter().any(|o| o == origin) {
        return fail("origin is not allowed");
    }
    if v.get("crossOrigin") == Some(&Value::Bool(true)) {
        return fail("cross-origin use is not allowed");
    }
    Ok(())
}

/// The fixed part of authenticator data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthData {
    pub flags: u8,
    pub sign_count: u32,
    /// `(credential id, COSE key bytes)` when attested credential data is present.
    pub credential: Option<(Vec<u8>, Vec<u8>)>,
}

impl AuthData {
    pub fn backup_eligible(&self) -> bool {
        self.flags & FLAG_BE != 0
    }
    pub fn backed_up(&self) -> bool {
        self.flags & FLAG_BS != 0
    }
}

fn parse_auth_data(rp: &RelyingParty, data: &[u8]) -> CoreResult<AuthData> {
    if data.len() < 37 {
        return fail("authenticator data too short");
    }
    let rp_hash = Sha256::digest(rp.rp_id.as_bytes());
    if !crate::auth::constant_time_eq(&data[..32], &rp_hash) {
        return fail("credential is for another site");
    }
    let flags = data[32];
    if flags & FLAG_UP == 0 {
        return fail("user presence missing");
    }
    if flags & FLAG_UV == 0 {
        return fail("user verification missing");
    }
    // Backup state cannot be set on a credential that is not backup eligible.
    if flags & FLAG_BS != 0 && flags & FLAG_BE == 0 {
        return fail("invalid backup flags");
    }
    let sign_count = u32::from_be_bytes([data[33], data[34], data[35], data[36]]);
    let mut credential = None;
    let mut end = 37;
    if flags & FLAG_AT != 0 {
        let rest = &data[37..];
        if rest.len() < 18 {
            return fail("attested credential data too short");
        }
        let id_len = u16::from_be_bytes([rest[16], rest[17]]) as usize;
        if id_len == 0 || id_len > MAX_CREDENTIAL_ID || rest.len() < 18 + id_len {
            return fail("bad credential id length");
        }
        let id = rest[18..18 + id_len].to_vec();
        let key_bytes = &rest[18 + id_len..];
        // Extensions may follow the key: measure the key by decoding it.
        let (_, used) = cbor_decode(key_bytes)?;
        credential = Some((id, key_bytes[..used].to_vec()));
        end = 37 + 18 + id_len + used;
    }
    // Extensions come last, as one CBOR map, and only when the ED flag says so.
    let rest = &data[end..];
    if flags & FLAG_ED != 0 {
        match cbor_decode(rest)? {
            (Cbor::Map(_), used) if used == rest.len() => {}
            _ => return fail("bad extension data"),
        }
    } else if !rest.is_empty() {
        return fail("unexpected bytes after authenticator data");
    }
    Ok(AuthData {
        flags,
        sign_count,
        credential,
    })
}

/// A credential ready to store after a valid registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCredential {
    pub id: Vec<u8>,
    /// The COSE key as sent; parse it with [`cose_key`] to verify.
    pub public_key: Vec<u8>,
    pub alg: i64,
    pub sign_count: u32,
    pub backup_eligible: bool,
    pub backed_up: bool,
}

/// Checks a `navigator.credentials.create()` response (WebAuthn §7.1).
pub fn verify_registration(
    rp: &RelyingParty,
    challenge: &[u8],
    client_data_json: &[u8],
    attestation_object: &[u8],
    claimed_id: &[u8],
) -> CoreResult<NewCredential> {
    check_client_data(rp, client_data_json, "webauthn.create", challenge)?;
    let (att, used) = cbor_decode(attestation_object)?;
    if used != attestation_object.len() {
        return fail("trailing bytes after the attestation object");
    }
    // Majan asks for no attestation; other formats would make claims it does not check.
    if att.get_text("fmt") != Some(&Cbor::Text("none".into()))
        || att.get_text("attStmt") != Some(&Cbor::Map(Vec::new()))
    {
        return fail("only attestation \"none\" is accepted");
    }
    let auth_data = att
        .get_text("authData")
        .and_then(Cbor::as_bytes)
        .ok_or_else(|| CoreError::Unauthorized("passkey rejected: no authenticator data".into()))?;
    let parsed = parse_auth_data(rp, auth_data)?;
    let Some((id, key)) = parsed.credential.clone() else {
        return fail("no credential in the response");
    };
    if id != claimed_id {
        return fail("credential id does not match");
    }
    let public = cose_key(&key)?;
    Ok(NewCredential {
        id,
        public_key: key,
        alg: public.alg(),
        sign_count: parsed.sign_count,
        backup_eligible: parsed.backup_eligible(),
        backed_up: parsed.backed_up(),
    })
}

/// What the server must verify: `signature` over `message` with `key`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureCheck {
    pub key: PublicKey,
    pub message: Vec<u8>,
    /// For ES256 already converted from DER to `r‖s`.
    pub signature: Vec<u8>,
    pub new_sign_count: u32,
    pub backed_up: bool,
}

/// Checks a `navigator.credentials.get()` response (WebAuthn §7.2) against a
/// stored credential. Returns what is left: the signature check.
pub fn verify_authentication(
    rp: &RelyingParty,
    challenge: &[u8],
    stored_key: &[u8],
    stored_count: u32,
    client_data_json: &[u8],
    authenticator_data: &[u8],
    signature: &[u8],
) -> CoreResult<SignatureCheck> {
    check_client_data(rp, client_data_json, "webauthn.get", challenge)?;
    let parsed = parse_auth_data(rp, authenticator_data)?;
    // A counter that does not move forward means a cloned authenticator.
    // Authenticators that do not count send 0 every time.
    if (parsed.sign_count != 0 || stored_count != 0) && parsed.sign_count <= stored_count {
        return fail("signature counter went backwards (possible cloned key)");
    }
    let key = cose_key(stored_key)?;
    let mut message = authenticator_data.to_vec();
    message.extend_from_slice(&Sha256::digest(client_data_json));
    let signature = match key {
        PublicKey::Es256 { .. } => der_to_raw_p256(signature)?,
        _ => signature.to_vec(),
    };
    Ok(SignatureCheck {
        key,
        message,
        signature,
        new_sign_count: parsed.sign_count,
        backed_up: parsed.backed_up(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn rp() -> RelyingParty {
        RelyingParty {
            rp_id: "example.com".into(),
            rp_name: "Example".into(),
            origins: vec!["https://app.example.com".into()],
        }
    }

    /// Minimal CBOR encoder for building test inputs.
    fn enc_head(major: u8, n: u64, out: &mut Vec<u8>) {
        match n {
            0..=23 => out.push(major << 5 | n as u8),
            24..=0xff => out.extend([major << 5 | 24, n as u8]),
            _ => {
                out.push(major << 5 | 25);
                out.extend((n as u16).to_be_bytes());
            }
        }
    }
    pub fn enc(v: &Cbor, out: &mut Vec<u8>) {
        match v {
            Cbor::Int(n) if *n >= 0 => enc_head(0, *n as u64, out),
            Cbor::Int(n) => enc_head(1, (-1 - n) as u64, out),
            Cbor::Bytes(b) => {
                enc_head(2, b.len() as u64, out);
                out.extend(b);
            }
            Cbor::Text(t) => {
                enc_head(3, t.len() as u64, out);
                out.extend(t.as_bytes());
            }
            Cbor::Array(a) => {
                enc_head(4, a.len() as u64, out);
                a.iter().for_each(|x| enc(x, out));
            }
            Cbor::Map(m) => {
                enc_head(5, m.len() as u64, out);
                for (k, v) in m {
                    enc(k, out);
                    enc(v, out);
                }
            }
            Cbor::Bool(b) => out.push(if *b { 0xf5 } else { 0xf4 }),
            Cbor::Null => out.push(0xf6),
        }
    }
    fn cbor(v: &Cbor) -> Vec<u8> {
        let mut o = Vec::new();
        enc(v, &mut o);
        o
    }

    fn es256_key() -> Vec<u8> {
        cbor(&Cbor::Map(vec![
            (Cbor::Int(1), Cbor::Int(2)),
            (Cbor::Int(3), Cbor::Int(-7)),
            (Cbor::Int(-1), Cbor::Int(1)),
            (Cbor::Int(-2), Cbor::Bytes(vec![1; 32])),
            (Cbor::Int(-3), Cbor::Bytes(vec![2; 32])),
        ]))
    }

    fn auth_data(rp_id: &str, flags: u8, count: u32, cred: Option<(&[u8], &[u8])>) -> Vec<u8> {
        let mut d = Sha256::digest(rp_id.as_bytes()).to_vec();
        d.push(flags);
        d.extend(count.to_be_bytes());
        if let Some((id, key)) = cred {
            d.extend([0u8; 16]);
            d.extend((id.len() as u16).to_be_bytes());
            d.extend(id);
            d.extend(key);
        }
        d
    }

    fn client(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"type": kind, "challenge": b64(challenge), "origin": origin, "crossOrigin": false}))
            .unwrap()
    }

    fn att(fmt: &str, ad: Vec<u8>) -> Vec<u8> {
        cbor(&Cbor::Map(vec![
            (Cbor::Text("fmt".into()), Cbor::Text(fmt.into())),
            (Cbor::Text("attStmt".into()), Cbor::Map(vec![])),
            (Cbor::Text("authData".into()), Cbor::Bytes(ad)),
        ]))
    }

    const UP_UV_AT: u8 = FLAG_UP | FLAG_UV | FLAG_AT;

    #[test]
    fn cbor_decodes_and_measures() {
        let key = es256_key();
        let mut with_ext = key.clone();
        with_ext.extend(cbor(&Cbor::Map(vec![(Cbor::Text("credProtect".into()), Cbor::Int(2))])));
        let (item, used) = cbor_decode(&with_ext).unwrap();
        assert_eq!(used, key.len(), "stops after the first item");
        assert_eq!(item.get_int(3), Some(&Cbor::Int(-7)));
        assert_eq!(cbor_decode(&[0x19, 0x01, 0x00]).unwrap().0, Cbor::Int(256));
        assert_eq!(cbor_decode(&[0x38, 0x18]).unwrap().0, Cbor::Int(-25));
        for bad in [
            &[0x5f][..],
            &[0x9f],
            &[0xc0, 0x01],
            &[0xfb, 0, 0, 0, 0, 0, 0, 0, 0],
            &[0x42, 0x01],
            &[0xa2, 0x01, 0x01, 0x01, 0x02],
        ] {
            assert!(cbor_decode(bad).is_err(), "{bad:?}");
        }
        // Deep nesting is refused, not overflowed.
        assert!(cbor_decode(&[0x81; 40]).is_err());
    }

    #[test]
    fn cose_keys_must_match_their_algorithm() {
        assert!(matches!(cose_key(&es256_key()).unwrap(), PublicKey::Es256 { .. }));
        let wrong_curve = cbor(&Cbor::Map(vec![
            (Cbor::Int(1), Cbor::Int(2)),
            (Cbor::Int(3), Cbor::Int(-7)),
            (Cbor::Int(-1), Cbor::Int(2)),
            (Cbor::Int(-2), Cbor::Bytes(vec![1; 48])),
            (Cbor::Int(-3), Cbor::Bytes(vec![2; 48])),
        ]));
        assert!(cose_key(&wrong_curve).is_err());
        let okp_as_es256 = cbor(&Cbor::Map(vec![
            (Cbor::Int(1), Cbor::Int(1)),
            (Cbor::Int(3), Cbor::Int(-7)),
            (Cbor::Int(-1), Cbor::Int(6)),
            (Cbor::Int(-2), Cbor::Bytes(vec![1; 32])),
        ]));
        assert!(cose_key(&okp_as_es256).is_err());
        let ed = cbor(&Cbor::Map(vec![
            (Cbor::Int(1), Cbor::Int(1)),
            (Cbor::Int(3), Cbor::Int(-8)),
            (Cbor::Int(-1), Cbor::Int(6)),
            (Cbor::Int(-2), Cbor::Bytes(vec![1; 32])),
        ]));
        assert_eq!(cose_key(&ed).unwrap().alg(), EDDSA);
        let small_rsa = cbor(&Cbor::Map(vec![
            (Cbor::Int(1), Cbor::Int(3)),
            (Cbor::Int(3), Cbor::Int(-257)),
            (Cbor::Int(-1), Cbor::Bytes(vec![1; 128])),
            (Cbor::Int(-2), Cbor::Bytes(vec![1, 0, 1])),
        ]));
        assert!(cose_key(&small_rsa).is_err(), "1024-bit RSA");
    }

    #[test]
    fn der_signatures_become_raw() {
        // r has a leading 0x00 (high bit set), s is short (31 bytes).
        let mut r = vec![0x00, 0x80];
        r.extend([0x11; 31]);
        let s = vec![0x22; 31];
        let mut der = vec![0x30, (2 + r.len() + 2 + s.len()) as u8, 0x02, r.len() as u8];
        der.extend(&r);
        der.extend([0x02, s.len() as u8]);
        der.extend(&s);
        let raw = der_to_raw_p256(&der).unwrap();
        assert_eq!(raw.len(), 64);
        assert_eq!(&raw[..32], &r[1..]);
        assert_eq!(raw[32], 0);
        assert_eq!(&raw[33..], &s[..]);
        assert!(der_to_raw_p256(&der[..der.len() - 1]).is_err());
        let mut long = der.clone();
        long.push(0);
        assert!(der_to_raw_p256(&long).is_err());
    }

    #[test]
    fn registration_checks() {
        let ch = b"challenge-0123456789abcdef";
        let id = b"cred-1".to_vec();
        let key = es256_key();
        let good = att(
            "none",
            auth_data("example.com", UP_UV_AT | FLAG_BE | FLAG_BS, 0, Some((&id, &key))),
        );
        let cd = client("webauthn.create", ch, "https://app.example.com");
        let c = verify_registration(&rp(), ch, &cd, &good, &id).unwrap();
        assert_eq!(
            (c.alg, c.backup_eligible, c.backed_up, c.public_key.clone()),
            (ES256, true, true, key.clone())
        );
        let reject = |cd: &[u8], att: &[u8], claimed: &[u8]| verify_registration(&rp(), ch, cd, att, claimed).is_err();
        assert!(
            reject(&client("webauthn.get", ch, "https://app.example.com"), &good, &id),
            "type"
        );
        assert!(
            reject(
                &client("webauthn.create", b"other", "https://app.example.com"),
                &good,
                &id
            ),
            "challenge"
        );
        assert!(
            reject(&client("webauthn.create", ch, "https://evil.example.com"), &good, &id),
            "origin"
        );
        assert!(
            reject(
                &cd,
                &att("packed", auth_data("example.com", UP_UV_AT, 0, Some((&id, &key)))),
                &id
            ),
            "fmt"
        );
        assert!(
            reject(
                &cd,
                &att("none", auth_data("evil.com", UP_UV_AT, 0, Some((&id, &key)))),
                &id
            ),
            "rp id hash"
        );
        assert!(
            reject(
                &cd,
                &att(
                    "none",
                    auth_data("example.com", FLAG_UP | FLAG_AT, 0, Some((&id, &key)))
                ),
                &id
            ),
            "no UV"
        );
        assert!(
            reject(
                &cd,
                &att("none", auth_data("example.com", FLAG_UP | FLAG_UV, 0, None)),
                &id
            ),
            "no credential"
        );
        assert!(
            reject(
                &cd,
                &att(
                    "none",
                    auth_data("example.com", UP_UV_AT | FLAG_BS, 0, Some((&id, &key)))
                ),
                &id
            ),
            "BS without BE"
        );
        assert!(reject(&cd, &good, b"other-id"), "claimed id");
        let mut cross = serde_json::from_slice::<Value>(&cd).unwrap();
        cross["crossOrigin"] = json!(true);
        assert!(reject(&serde_json::to_vec(&cross).unwrap(), &good, &id), "crossOrigin");
        assert_eq!(challenge_of(&cd).unwrap(), b64(ch));
    }

    #[test]
    fn authentication_checks_before_signature() {
        let ch = b"login-challenge-0123456789";
        let key = es256_key();
        let ad = auth_data("example.com", FLAG_UP | FLAG_UV, 5, None);
        let cd = client("webauthn.get", ch, "https://app.example.com");
        let sig = {
            let mut d = vec![0x30, 0x44, 0x02, 0x20];
            d.extend([0x11; 32]);
            d.extend([0x02, 0x20]);
            d.extend([0x22; 32]);
            d
        };
        let check = verify_authentication(&rp(), ch, &key, 4, &cd, &ad, &sig).unwrap();
        assert_eq!(check.new_sign_count, 5);
        assert_eq!(check.signature.len(), 64);
        let mut expected = ad.clone();
        expected.extend(Sha256::digest(&cd));
        assert_eq!(check.message, expected);
        assert!(
            verify_authentication(&rp(), ch, &key, 5, &cd, &ad, &sig).is_err(),
            "counter did not move"
        );
        let zero = auth_data("example.com", FLAG_UP | FLAG_UV, 0, None);
        assert!(
            verify_authentication(&rp(), ch, &key, 0, &cd, &zero, &sig).is_ok(),
            "non-counting authenticator"
        );
        assert!(
            verify_authentication(&rp(), ch, &key, 3, &cd, &zero, &sig).is_err(),
            "count reset to 0"
        );
        assert!(
            verify_authentication(
                &rp(),
                ch,
                &key,
                0,
                &client("webauthn.create", ch, "https://app.example.com"),
                &ad,
                &sig
            )
            .is_err()
        );
        assert!(
            verify_authentication(
                &rp(),
                ch,
                &key,
                0,
                &cd,
                &auth_data("example.com", FLAG_UP, 9, None),
                &sig
            )
            .is_err(),
            "no UV"
        );
    }

    #[test]
    fn relying_party_config() {
        assert!(rp().validate().is_ok());
        let with = |origins: &[&str], id: &str| RelyingParty {
            rp_id: id.into(),
            rp_name: "x".into(),
            origins: origins.iter().map(|s| s.to_string()).collect(),
        };
        assert!(with(&["https://example.com"], "example.com").validate().is_ok());
        assert!(with(&["http://localhost:5173"], "localhost").validate().is_ok());
        assert!(
            with(&["http://app.example.com"], "example.com").validate().is_err(),
            "http"
        );
        assert!(
            with(&["https://app.other.com"], "example.com").validate().is_err(),
            "other domain"
        );
        assert!(
            with(&["https://notexample.com"], "example.com").validate().is_err(),
            "suffix trick"
        );
        assert!(
            with(&["https://app.example.com/"], "example.com").validate().is_err(),
            "trailing slash"
        );
        assert!(
            with(&["https://app.example.com"], "https://example.com")
                .validate()
                .is_err(),
            "scheme in rp_id"
        );
        let opts = registration_options(&rp(), b"handle", "sara", "Sara", b"ch", &[b"old".to_vec()]);
        assert_eq!(opts["authenticatorSelection"]["userVerification"], "required");
        assert_eq!(opts["excludeCredentials"][0]["id"], b64(b"old"));
    }

    fn ext() -> Vec<u8> {
        cbor(&Cbor::Map(vec![(Cbor::Text("credProtect".into()), Cbor::Int(2))]))
    }

    #[test]
    fn client_data_without_cross_origin_and_with_extra_fields() {
        let rp = rp();
        let ok = serde_json::to_vec(&json!({"type": "webauthn.get", "challenge": b64(b"c"), "origin": "https://app.example.com", "other_keys_can_be_added_here": "x"})).unwrap();
        assert!(check_client_data(&rp, &ok, "webauthn.get", b"c").is_ok());
        let cross = serde_json::to_vec(&json!({"type": "webauthn.get", "challenge": b64(b"c"), "origin": "https://app.example.com", "crossOrigin": true})).unwrap();
        assert!(check_client_data(&rp, &cross, "webauthn.get", b"c").is_err());
    }

    #[test]
    fn extension_data_needs_the_ed_flag_and_one_map() {
        let rp = rp();
        let base = FLAG_UP | FLAG_UV;
        // Assertion: extensions after the counter.
        let mut ad = auth_data("example.com", base | FLAG_ED, 1, None);
        ad.extend(ext());
        assert_eq!(parse_auth_data(&rp, &ad).unwrap().sign_count, 1);
        let mut ad = auth_data("example.com", base, 1, None);
        ad.extend(ext());
        assert!(parse_auth_data(&rp, &ad).is_err(), "trailing bytes without ED");
        assert!(
            parse_auth_data(&rp, &auth_data("example.com", base | FLAG_ED, 1, None)).is_err(),
            "ED without data"
        );
        let mut ad = auth_data("example.com", base | FLAG_ED, 1, None);
        ad.extend(ext());
        ad.push(0);
        assert!(parse_auth_data(&rp, &ad).is_err(), "bytes after the extension map");
        let mut ad = auth_data("example.com", base | FLAG_ED, 1, None);
        ad.extend(cbor(&Cbor::Int(5)));
        assert!(parse_auth_data(&rp, &ad).is_err(), "extensions must be a map");

        // Registration: extensions after the COSE key.
        let key = es256_key();
        let mut ad = auth_data("example.com", base | FLAG_AT | FLAG_ED, 0, Some((b"id-1", &key)));
        ad.extend(ext());
        let parsed = parse_auth_data(&rp, &ad).unwrap();
        assert_eq!(parsed.credential, Some((b"id-1".to_vec(), key.clone())));
        let mut ad = auth_data("example.com", base | FLAG_AT, 0, Some((b"id-1", &key)));
        ad.extend(ext());
        assert!(
            parse_auth_data(&rp, &ad).is_err(),
            "extensions after the key without ED"
        );
    }
}
