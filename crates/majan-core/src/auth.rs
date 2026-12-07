//! Authentication methods for application users, and the pure rules behind them.
//!
//! Every method is a strategy behind the same [`AuthMethod`] contract, so the
//! install wizard simply enables a set of them. Adding a method (e.g. a new
//! national ID provider) never touches the others (Open/Closed).
//!
//! The OTP logic (phone / email codes) lives here because it is security
//! critical and framework-free: generation is injected, verification uses a
//! constant-time comparison, attempts and resends are bounded.

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthMethod {
    /// Email + password (bcrypt/argon2 via the framework).
    EmailPassword,
    /// Username + password (no email required).
    UsernamePassword,
    /// One-time code sent by SMS or WhatsApp to a phone number.
    PhoneOtp { channel: OtpChannel },
    /// One-time code or magic link by email (passwordless).
    EmailOtp,
    /// OAuth2/OIDC social login: google, apple, github, microsoft, …
    Social { provider: String },
    /// Generic OpenID Connect (Keycloak, Azure AD, Nafath gateways, …).
    Oidc { issuer: String },
    /// WebAuthn passkeys.
    Passkey,
    /// Server-to-server API keys bound to a policy.
    ApiKey,
    /// Your own existing auth (e.g. a Laravel PHP app) via signed JWT/JWKS.
    ExternalJwt { jwks_url: String, issuer: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtpChannel {
    Sms,
    Whatsapp,
}

/// Normalizes a phone number to E.164 (`+9665XXXXXXXX`).
/// `default_country` is the calling code used for local numbers, e.g. "966".
pub fn normalize_phone(input: &str, default_country: &str) -> CoreResult<String> {
    let digits: String = input
        .chars()
        .map(|c| match c {
            // Arabic-Indic and Eastern Arabic-Indic digits → ASCII
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            c => c,
        })
        .filter(|c| c.is_ascii_digit() || *c == '+')
        .collect();

    let e164 = if let Some(rest) = digits.strip_prefix('+') {
        format!("+{rest}")
    } else if let Some(rest) = digits.strip_prefix("00") {
        format!("+{rest}")
    } else if let Some(rest) = digits.strip_prefix('0') {
        format!("+{default_country}{rest}")
    } else if digits.starts_with(default_country) {
        format!("+{digits}")
    } else {
        format!("+{default_country}{digits}")
    };

    let n = e164.len() - 1;
    if !(8..=15).contains(&n) || e164[1..].contains('+') {
        return Err(CoreError::InvalidValue {
            field: "phone".into(),
            reason: "invalid phone number".into(),
        });
    }
    Ok(e164)
}

/// Limits that make OTP brute-force impractical.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OtpPolicy {
    pub digits: u8,
    pub ttl_seconds: i64,
    pub max_attempts: u8,
    pub resend_cooldown_seconds: i64,
    pub max_sends_per_hour: u8,
}

impl Default for OtpPolicy {
    fn default() -> Self {
        Self {
            digits: 6,
            ttl_seconds: 300,
            max_attempts: 5,
            resend_cooldown_seconds: 60,
            max_sends_per_hour: 5,
        }
    }
}

/// Stored state of one OTP challenge (the code itself is stored hashed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OtpChallenge {
    pub code_hash: String,
    pub created_at: i64,
    pub attempts: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtpOutcome {
    Valid,
    Wrong { remaining: u8 },
    Expired,
    Locked,
}

impl OtpPolicy {
    /// Turns random bytes into a numeric code without modulo bias.
    pub fn code_from(&self, random: &mut impl FnMut() -> u32) -> String {
        let modulus = 10u32.pow(self.digits as u32);
        let limit = u32::MAX - (u32::MAX % modulus);
        loop {
            let r = random();
            if r < limit {
                return format!("{:0width$}", r % modulus, width = self.digits as usize);
            }
        }
    }

    pub fn can_send(&self, now: i64, recent_sends: &[i64]) -> CoreResult<()> {
        if let Some(last) = recent_sends.iter().max() {
            if now - last < self.resend_cooldown_seconds {
                return Err(CoreError::LimitExceeded(
                    "wait before requesting a new code".into(),
                ));
            }
        }
        let last_hour = recent_sends.iter().filter(|t| now - **t < 3600).count();
        if last_hour >= self.max_sends_per_hour as usize {
            return Err(CoreError::LimitExceeded("too many codes requested".into()));
        }
        Ok(())
    }

    /// Verifies `submitted_hash` (hash of the code the user typed) and bumps attempts.
    pub fn verify(&self, ch: &mut OtpChallenge, submitted_hash: &str, now: i64) -> OtpOutcome {
        if ch.attempts >= self.max_attempts {
            return OtpOutcome::Locked;
        }
        if now - ch.created_at > self.ttl_seconds {
            return OtpOutcome::Expired;
        }
        ch.attempts += 1;
        if constant_time_eq(ch.code_hash.as_bytes(), submitted_hash.as_bytes()) {
            OtpOutcome::Valid
        } else if ch.attempts >= self.max_attempts {
            OtpOutcome::Locked
        } else {
            OtpOutcome::Wrong {
                remaining: self.max_attempts - ch.attempts,
            }
        }
    }
}

// ---- email identity ----------------------------------------------------------

/// The most characters a password may have (hashing cost stays bounded).
pub const MAX_PASSWORD_CHARS: usize = 128;

/// Trims and lower-cases an email address, and checks its shape.
pub fn normalize_email(input: &str) -> CoreResult<String> {
    let e = input.trim().to_lowercase();
    if !crate::settings::valid_email(&e) {
        return Err(CoreError::InvalidValue {
            field: "email".into(),
            reason: "invalid email address".into(),
        });
    }
    Ok(e)
}

/// Whether the address may sign up: any domain when the list is empty.
pub fn signup_domain_allowed(email: &str, domains: &[String]) -> bool {
    domains.is_empty()
        || email
            .rsplit_once('@')
            .is_some_and(|(_, host)| domains.iter().any(|d| d == host))
}

/// Length rules for a new password.
pub fn check_password(password: &str, min: usize) -> CoreResult<()> {
    let n = password.chars().count();
    if n < min || n > MAX_PASSWORD_CHARS {
        return Err(CoreError::InvalidValue {
            field: "password".into(),
            reason: format!("the password needs {min} to {MAX_PASSWORD_CHARS} characters"),
        });
    }
    Ok(())
}

/// What a sign-in email carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailPurpose {
    /// Confirms a new account's address.
    Verify,
    /// Sets a new password.
    Reset,
    /// Signs in without a password (code and, with a redirect, a link).
    Login,
    /// Tells the owner that someone tried to sign up with their address.
    Exists,
}

impl EmailPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verify => "verify",
            Self::Reset => "reset",
            Self::Login => "login",
            Self::Exists => "exists",
        }
    }
}

/// The link in an email: the allowed redirect with the token in the
/// fragment, so it never reaches a server log or a `Referer` header.
pub fn email_link(redirect: &str, purpose: EmailPurpose, token: &str) -> CoreResult<String> {
    let mut u = url::Url::parse(redirect)
        .map_err(|_| CoreError::InvalidConfig("redirect is not a URL".into()))?;
    let fragment = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("majan_type", purpose.as_str())
        .append_pair("majan_token", token)
        .finish();
    u.set_fragment(Some(&fragment));
    Ok(u.to_string())
}

/// Subject and plain-text body (Arabic, then English) of a sign-in email.
/// `link` is the email link, or the bare token when no redirect is set.
pub fn email_message(
    purpose: EmailPurpose,
    project: &str,
    code: Option<&str>,
    link: Option<&str>,
    minutes: i64,
) -> (String, String) {
    let mut body = String::new();
    let (subject, ar, en) = match purpose {
        EmailPurpose::Verify => (
            "تأكيد البريد / Confirm your email",
            "لتأكيد بريدك وتفعيل حسابك افتح الرابط التالي:",
            "Open this link to confirm your email and activate your account:",
        ),
        EmailPurpose::Reset => (
            "استعادة كلمة المرور / Reset your password",
            "لتعيين كلمة مرور جديدة افتح الرابط التالي:",
            "Open this link to set a new password:",
        ),
        EmailPurpose::Login => (
            "رمز الدخول / Your sign-in code",
            "رمز الدخول الخاص بك:",
            "Your sign-in code:",
        ),
        EmailPurpose::Exists => (
            "لديك حساب مسبقاً / You already have an account",
            "طلب أحدهم إنشاء حساب بهذا البريد، ولديك حساب مسبقاً. سجّل الدخول، أو استعد كلمة المرور إن نسيتها.",
            "Someone asked to sign up with this email, which already has an account. Sign in, or reset your password if you forgot it.",
        ),
    };
    for (intro, lang_ar) in [(ar, true), (en, false)] {
        body.push_str(intro);
        body.push('\n');
        if let Some(c) = code {
            body.push_str(c);
            body.push('\n');
        }
        if let Some(l) = link {
            body.push_str(l);
            body.push('\n');
        }
        if purpose != EmailPurpose::Exists {
            body.push_str(&if lang_ar {
                format!("الصلاحية {minutes} دقيقة. إن لم تطلب ذلك فتجاهل هذه الرسالة.")
            } else {
                format!("Valid for {minutes} minutes. If you did not ask for this, ignore this email.")
            });
            body.push('\n');
        }
        body.push('\n');
    }
    (format!("{project}: {subject}"), body.trim_end().to_owned())
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_saudi_and_arabic_digit_numbers() {
        assert_eq!(
            normalize_phone("0551234567", "966").unwrap(),
            "+966551234567"
        );
        assert_eq!(
            normalize_phone("+966 55 123 4567", "966").unwrap(),
            "+966551234567"
        );
        assert_eq!(
            normalize_phone("00966551234567", "966").unwrap(),
            "+966551234567"
        );
        assert_eq!(
            normalize_phone("٠٥٥١٢٣٤٥٦٧", "966").unwrap(),
            "+966551234567"
        );
        assert!(normalize_phone("12", "966").is_err());
    }

    #[test]
    fn otp_locks_after_max_attempts() {
        let p = OtpPolicy::default();
        let mut ch = OtpChallenge {
            code_hash: "good".into(),
            created_at: 0,
            attempts: 0,
        };
        for _ in 0..4 {
            assert!(matches!(
                p.verify(&mut ch, "bad", 10),
                OtpOutcome::Wrong { .. }
            ));
        }
        assert_eq!(p.verify(&mut ch, "bad", 10), OtpOutcome::Locked);
        assert_eq!(
            p.verify(&mut ch, "good", 10),
            OtpOutcome::Locked,
            "locked even with the right code"
        );
    }

    #[test]
    fn otp_expires_and_rate_limits() {
        let p = OtpPolicy::default();
        let mut ch = OtpChallenge {
            code_hash: "good".into(),
            created_at: 0,
            attempts: 0,
        };
        assert_eq!(p.verify(&mut ch, "good", 301), OtpOutcome::Expired);
        assert!(p.can_send(30, &[0]).is_err());
        assert!(p.can_send(100, &[0]).is_ok());
        assert!(p.can_send(4000, &[3000, 3100, 3200, 3300, 3400]).is_err());
    }

    #[test]
    fn email_identity_rules() {
        assert_eq!(normalize_email("  Ali@Example.COM ").unwrap(), "ali@example.com");
        assert!(normalize_email("nope").is_err());
        assert!(normalize_email("a@b.c\r\nBcc: x@y.z").is_err());
        let d = vec!["example.com".to_string()];
        assert!(signup_domain_allowed("a@example.com", &d));
        assert!(!signup_domain_allowed("a@evil-example.com", &d));
        assert!(!signup_domain_allowed("a@example.com.evil.io", &d));
        assert!(signup_domain_allowed("a@any.io", &[]));
        assert!(check_password("short", 8).is_err());
        assert!(check_password("كلمةمرورطويلة", 8).is_ok());
        assert!(check_password(&"x".repeat(129), 8).is_err());
        let l = email_link("https://app.example.com/auth?x=1", EmailPurpose::Reset, "ab12").unwrap();
        assert_eq!(l, "https://app.example.com/auth?x=1#majan_type=reset&majan_token=ab12");
        let l = email_link("myapp://auth", EmailPurpose::Verify, "t").unwrap();
        assert!(l.starts_with("myapp://auth#majan_type=verify"));
        let (subject, body) = email_message(EmailPurpose::Login, "متجر", Some("123456"), None, 5);
        assert!(subject.starts_with("متجر: "));
        assert_eq!(body.matches("123456").count(), 2);
        assert!(body.contains("5 minutes"));
    }

    #[test]
    fn codes_have_fixed_width() {
        let p = OtpPolicy::default();
        let mut n = 0u32;
        let code = p.code_from(&mut || {
            n += 7;
            n
        });
        assert_eq!(code, "000007");
    }
}
